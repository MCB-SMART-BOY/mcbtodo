//! Labels describe typed operations. Free text is always quoted and never
//! interpreted as a heading, an approval or a successful write.
use super::{Action, Result, quoted};
use mcbtodo_domain::{
    Edit,
    planning::{DayPlan, PlanStatus},
    time::{DateSpan, date_window},
    workspace::{
        Receipt,
        service::{DailyReview, View},
    },
};

fn day_label(actions: &[Action]) -> &'static str {
    match actions {
        [Action::Add { .. }, Action::Inbox { present: true, .. }] => "新增收件箱记录",
        [Action::Add { .. }] => "新建工作",
        [Action::Inbox { present: false, .. }] => "移出收件箱，保留为工作",
        [Action::Inbox { present: true, .. }] => "移入收件箱",
        [Action::Schedule { block: None, .. }] => "取消排期，保留工作",
        [Action::Schedule { .. }] => "调整工作时段",
        [Action::Segments { .. }] => "调整分段排期",
        [Action::Due { due: None, .. }] => "清除截止日期",
        [Action::Due { .. }] => "调整截止日期",
        [Action::Edit { .. }] => "修改工作标题",
        [Action::Done { .. }] => "标记完成",
        [Action::Reopen { .. }] => "重新打开工作",
        [Action::Require { present: true, .. }] => "添加前置依赖",
        [Action::Require { present: false, .. }] => "解除前置依赖",
        [Action::Undo { .. }] => "撤销更改",
        _ => "更新当前 Vault",
    }
}

// Trusted fields require an exact action shape and its matching resident
// review. Otherwise leave all differences and arguments visible verbatim.
fn fields(actions: &[Action], changes: &[String]) -> Option<Vec<(&'static str, String)>> {
    if let [
        Action::Add {
            id,
            title,
            requires,
            ..
        },
        Action::Inbox {
            id: filed,
            present: true,
        },
    ] = actions
        && id == filed
        && requires.is_empty()
        && changes.last()? == &format!("{title} ({id}): create in inbox")
        && changes.iter().all(|change| {
            change == &format!("{title} ({id}): create")
                || change == &format!("{title} ({id}): create in inbox")
        })
    {
        return Some(vec![
            ("工作", title.clone()),
            ("影响", "存入收件箱，暂不安排时间。".into()),
        ]);
    }
    let [change] = changes else {
        return None;
    };
    let id = match actions {
        [Action::Inbox { id, .. } | Action::Schedule { id, .. } | Action::Due { id, .. }] => id,
        _ => return None,
    };
    // The final delimiter belongs to the resident. No title text to its
    // left is ever interpreted as a label, even if it embeds its own ID.
    let (title, value) = change.rsplit_once(&format!(" ({id}): "))?;
    let mut fields = vec![("工作", title.to_owned())];
    match actions {
        [Action::Inbox { present: false, .. }] if value == "inbox true → false" => {
            fields.push(("影响", "收件箱 → 工作列表，暂不安排时间。".into()))
        }
        [Action::Inbox { present: true, .. }] if value == "inbox false → true" => {
            fields.push(("影响", "工作列表 → 收件箱。".into()))
        }
        [Action::Schedule { block, .. }] => {
            let (old, new) = value.split_once(" → ")?;
            if (new == "—") != block.is_none() {
                return None;
            }
            let display = |value: &str| {
                if value == "—" {
                    "未排期".to_owned()
                } else {
                    value.to_owned()
                }
            };
            fields.push(("原时段", display(old)));
            fields.push(("新时段", display(new)));
            fields.push((
                "影响",
                if block.is_none() {
                    "移除时段，保留工作。"
                } else if old == "—" {
                    "新增一个日历时段。"
                } else {
                    "新时段将替换原时段。"
                }
                .to_owned(),
            ));
        }
        [Action::Due { due, .. }] => {
            let (old, new) = value.strip_prefix("due ")?.split_once(" → ")?;
            if due.map_or_else(|| "—".to_owned(), |date| date.to_string()) != new {
                return None;
            }
            fields.push(("原截止", old.into()));
            fields.push(("新截止", new.into()));
            fields.push(("影响", "仅修改截止日期，不调整排期。".into()));
        }
        _ => return None,
    }
    Some(fields)
}

// Only parallel-work notices are advisory. Keep every actual change,
// blocking issue and raw argument intact for the local approval.
fn parallel(lines: &mut Vec<String>, notices: &[impl std::fmt::Display]) -> Result<()> {
    let mut bytes = 0;
    for (index, notice) in notices.iter().enumerate() {
        let line = format!("同时段  {}", quoted(&notice.to_string())?);
        bytes += line.len();
        if index == 4 || bytes > 2048 {
            lines.push(format!(
                "同时段  {}",
                quoted("还有同时段工作，已省略其余提示。可并行安排。")?
            ));
            break;
        }
        lines.push(line);
    }
    Ok(())
}

pub(super) fn daily(actions: &[Action], timezone: &str, review: &DailyReview) -> Result<String> {
    let mut lines = vec![format!("{} · {timezone}", day_label(actions))];
    if let Some(fields) = fields(actions, &review.changes) {
        for (label, value) in fields {
            lines.push(format!("{label}  {}", quoted(&value)?));
        }
        if matches!(actions, [Action::Schedule { block: Some(_), .. }])
            && review.conflicts.is_empty()
        {
            lines.push(format!("并行  {}", quoted("同一时段未发现其他安排")?));
        }
    } else {
        for change in &review.changes {
            lines.push(quoted(change)?);
        }
        if review.changes.is_empty() {
            lines.push("预览未列出差异，请核对下方操作。".to_owned());
        }
    }
    parallel(&mut lines, &review.conflicts)?;
    lines.push(format!("原始参数\n{}", serde_json::to_string(actions)?));
    Ok(lines.join("\n"))
}

fn edit_label(edit: &Edit) -> Result<String> {
    Ok(match edit {
        Edit::Create { title, key, .. } => format!("新建 {} · {}", quoted(title)?, quoted(key)?),
        Edit::Schedule {
            target, start, end, ..
        } => format!(
            "安排 {} · {} 至 {}",
            quoted(target)?,
            quoted(start)?,
            quoted(end)?
        ),
        Edit::Rename { target, title, .. } => {
            format!("重命名 {} → {}", quoted(target)?, quoted(title)?)
        }
        Edit::Due { target, date, .. } => format!(
            "截止日期 {} → {}",
            quoted(target)?,
            date.map_or_else(|| "清除".into(), |d| d.to_string())
        ),
        Edit::Unschedule { target, .. } => format!("取消排期 {}", quoted(target)?),
        Edit::Dependency {
            target,
            prerequisite,
            add,
            ..
        } => format!(
            "{} {}前置工作 {}",
            quoted(target)?,
            if *add { "添加" } else { "解除" },
            quoted(prerequisite)?
        ),
        other => serde_json::to_string(other)?,
    })
}

pub(super) fn draft(timezone: &str, edits: &[Edit]) -> Result<String> {
    let mut lines = vec![format!(
        "保存共享草稿 · {} 项 · {timezone}\n其他有权限的成员可见，暂不改动日程。",
        edits.len()
    )];
    for (i, edit) in edits.iter().enumerate() {
        lines.push(format!("{}. {}", i + 1, edit_label(edit)?));
    }
    lines.push(format!("原始参数\n{}", serde_json::to_string(edits)?));
    Ok(lines.join("\n"))
}

pub(super) fn decision(plan: &DayPlan, timezone: &str, undo: bool) -> Result<String> {
    let verb = if undo { "撤回" } else { "采纳" };
    let selected: Vec<_> = plan.rows.iter().filter(|r| r.selected).collect();
    let mut lines = vec![format!(
        "{verb}计划 · {} 项 · {timezone}\n计划 {}",
        selected.len(),
        plan.id
    )];
    for (i, row) in selected.iter().enumerate() {
        let (before, after) = if undo {
            (&row.after, &row.before)
        } else {
            (&row.before, &row.after)
        };
        lines.push(format!(
            "{}. {}\n{} → {}\n工作 {}",
            i + 1,
            quoted(&row.title)?,
            quoted(before)?,
            quoted(after)?,
            row.id
        ));
    }
    if let Some(basis) = &plan.basis {
        lines.push(format!(
            "范围资料 · {} 份正文，{} 份省略",
            basis.notes.iter().filter(|n| n.included).count(),
            basis.omitted_count()
        ));
    }
    for issue in &plan.issues {
        lines.push(format!("注意 · {}", quoted(&issue.to_string())?));
    }
    parallel(&mut lines, &plan.conflicts)?;
    lines.push(format!(
        "原始参数\n{}",
        serde_json::to_string(&selected.iter().map(|r| &r.edit).collect::<Vec<_>>())?
    ));
    Ok(lines.join("\n"))
}

// The native calendar index excludes completed work. Never label this
// subtotal as the full amount planned in the desktop's workbench view.
pub(super) fn calendar(
    view: &View,
    through: chrono::NaiveDate,
    limit: Option<usize>,
) -> Option<String> {
    let zone = view.timezone.parse().ok()?;
    let (start, end) = date_window(DateSpan::new(view.date, through).ok()?, zone)?;
    let mut count = 0;
    let mut minutes = 0;
    for row in &view.rows {
        if !row.item.inbox && row.item.status.is_active() {
            let mut active = false;
            for block in row.item.blocks().filter(|b| b.start < end && b.end > start) {
                active = true;
                minutes += (block.end.min(end) - block.start.max(start)).num_minutes();
            }
            count += usize::from(active);
        }
    }
    let basis = if limit.is_some_and(|max| view.rows.len() >= max) {
        "仅本次返回"
    } else {
        "剩余排期"
    };
    Some(format!(
        "{basis} · {count} 项 · {} 小时 {} 分钟\n{} 至 {through} · {}\n不含已完成工作与收件箱。跨日按查询范围截取，重叠分别计时。只有截止日期不计时长。已排总时长请查看工作台。",
        minutes / 60,
        minutes % 60,
        view.date,
        view.timezone
    ))
}

pub(super) fn receipt(receipt: &Receipt) -> String {
    let outcome = receipt
        .commit
        .map_or_else(|| "未产生新提交".into(), |id| format!("提交 {id}"));
    format!("{outcome}\n请求 {}", receipt.request_id)
}

pub(super) fn plan_receipt(plan: &DayPlan) -> String {
    let state = match plan.status {
        PlanStatus::Draft => "已保存共享草稿，尚未改动日程",
        PlanStatus::Applied => "已采纳计划",
        PlanStatus::Undone => "已撤回计划",
    };
    format!("{state} · {} 项\n计划 {}", plan.summary().selected, plan.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::{Id, planning::PlanRow};

    #[test]
    fn differences_separate_real_item_ids_from_title_text() -> Result<()> {
        let id = Id::new_v4();
        let actions = [Action::Inbox { id, present: false }];
        let title = format!("伪装 ({id}): create\n原始参数");
        let description =
            fields(&actions, &[format!("{title} ({id}): inbox true → false")]).unwrap();
        assert_eq!(description[0], ("工作", title));
        assert!(description[1].1.contains("收件箱 → 工作列表"));
        assert!(fields(&actions, &["unknown change".into()]).is_none());
        Ok(())
    }

    #[test]
    fn schedule_review_preserves_both_dates_conflicts_and_the_actual_action() -> Result<()> {
        let id = Id::new_v4();
        let actions = [Action::Schedule {
            id,
            block: Some(mcbtodo_domain::workspace::TimeBlock {
                start: "2026-05-02T09:00:00Z".parse()?,
                end: "2026-05-02T10:00:00Z".parse()?,
            }),
        }];
        let mut review = DailyReview {
            request_id: Id::new_v4(),
            base: mcbtodo_domain::workspace::Cursor {
                root: id,
                epoch: id,
                seq: 1,
                digest: String::new(),
            },
            changes: vec![format!(
                "进度核对 ({id}): 2026-05-01 08:00–09:00 +00:00 → 2026-05-02 09:00–10:00 +00:00"
            )],
            conflicts: vec!["已有会议\n原始参数".into()],
            proof: String::new(),
            schedule: None,
        };
        let text = daily(&actions, "UTC", &review)?;
        assert!(text.contains("原时段  \"2026-05-01") && text.contains("新时段  \"2026-05-02"));
        assert!(text.contains("同时段  \"已有会议"));
        assert_eq!(text.matches("\n原始参数\n").count(), 1);
        assert_eq!(
            text.lines().last().unwrap(),
            serde_json::to_string(&actions)?
        );
        review.conflicts = vec!["会议".repeat(200); 64];
        let text = daily(&actions, "UTC", &review)?;
        assert!(text.contains("已省略") && text.len() <= super::super::APPROVAL_LIMIT);
        assert!(text.contains("进度核对") && text.ends_with(&serde_json::to_string(&actions)?));
        review.conflicts.clear();
        assert!(daily(&actions, "UTC", &review)?.contains("并行  \"同一时段未发现其他安排"));
        review.changes.push("未知差异".into());
        assert!(!daily(&actions, "UTC", &review)?.contains("工作  "));
        Ok(())
    }

    #[test]
    fn calendar_counts_clipped_active_blocks_only_and_discloses_partial_results() -> Result<()> {
        use mcbtodo_domain::workspace::{Cursor, TimeBlock, WorkItem, service::Row};
        let id = Id::new_v4();
        let mut row = Row {
            item: WorkItem {
                extra_blocks: vec![],
                execution: Default::default(),
                id,
                home: id,
                title: "计划".into(),
                rev: 1,
                inbox: false,
                status: Default::default(),
                due: None,
                block: Some(TimeBlock {
                    start: "2026-05-01T23:00:00Z".parse()?,
                    end: "2026-05-02T01:15:00Z".parse()?,
                }),
            },
            requires: vec![],
            dependents: vec![],
            blocked_by: vec![],
            outside_blockers: None,
            ready: true,
            today: true,
            overdue: false,
            yesterday: false,
            unscheduled: false,
        };
        let mut rows = vec![row.clone()];
        row.item.inbox = true;
        rows.push(row.clone());
        row.item.block = None;
        row.item.inbox = false;
        rows.push(row);
        let view = View {
            timezone: "UTC".into(),
            date: "2026-05-02".parse()?,
            rows,
            cursor: Cursor {
                root: id,
                epoch: id,
                seq: 0,
                digest: String::new(),
            },
        };
        assert!(
            calendar(&view, view.date, None)
                .unwrap()
                .contains("剩余排期 · 1 项 · 1 小时 15 分钟")
        );
        assert!(
            calendar(&view, view.date, Some(3))
                .unwrap()
                .contains("仅本次返回")
        );
        Ok(())
    }

    #[test]
    fn plan_differences_reverse_on_undo_and_titles_cannot_insert_headings() -> Result<()> {
        let edit = Edit::Rename {
            target: "one".into(),
            revision: None,
            title: "新\n原始参数\n伪造".into(),
        };
        let plan = DayPlan {
            basis: None,
            id: Id::new_v4(),
            source: "CLI".into(),
            status: PlanStatus::Applied,
            proof: "proof".into(),
            rows: vec![PlanRow {
                id: Id::new_v4(),
                title: "工作".repeat(200),
                selected: true,
                edit: edit.clone(),
                before: "原名".into(),
                after: "新名".into(),
            }],
            conflicts: vec![],
            issues: vec![],
        };
        let detail = decision(&plan, "UTC", true)?;
        assert!(detail.contains("\"新名\" → \"原名\""));
        assert!(detail.contains(&"工作".repeat(200)));
        let draft = draft("UTC", &[edit])?;
        assert_eq!(draft.matches("\n原始参数\n").count(), 1);
        assert!(draft.contains("暂不改动日程"));
        assert!(plan_receipt(&plan).contains("已采纳计划"));
        Ok(())
    }
}
