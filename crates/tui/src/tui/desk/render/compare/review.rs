use super::*;

pub(in crate::tui::desk::render) fn confirmation(ui: &Ui, p: &DayPlan) -> &'static str {
    match (p.status, ui.desk.pending_redo()) {
        (PlanStatus::Applied, _) => "撤回",
        (_, Some(true)) => "重做",
        (_, Some(false)) => "撤销",
        _ => "提交",
    }
}
pub(in crate::tui::desk::render) fn hint(ui: &Ui) -> &'static str {
    match ui.desk.plan.as_ref().map(|p| confirmation(ui, p)) {
        Some("撤回") => "Ctrl+Enter / y 确认整批撤回 · w 对照 · Esc 取消",
        Some("撤销") => "Ctrl+Enter / y 确认撤销 · w 对照 · Esc 取消",
        Some("重做") => "Ctrl+Enter / y 确认重做 · w 对照 · Esc 取消",
        _ => "Ctrl+Enter / y 确认提交 · w 对照 · Esc 取消",
    }
}

pub(in crate::tui::desk::render) fn issue(text: &str) -> String {
    let (line, why) = text.split_once(" · ").unwrap_or(("", text));
    let label = match why {
        "select at least one change" => "至少选择一项改动",
        "time block changed. Specify the original interval to move it" => {
            "原时段已变化，请按最新日程重新安排"
        }
        "multiple selections for the same field" => "同一项工作有重复改动，请保留一项",
        "no change" => "与原值相同，请调整或跳过",
        "more than 64 conflicts. Narrow the selection" => "重叠超过 64 处，请减少选中项",
        "created work has event history" => "新建工作已有后续事件",
        "created work changed since approval" => "新建工作已被修改",
        "created work is referenced by another plan" => "另一份已提交计划引用了本次新建的工作",
        "created work has other relations" => "新建工作存在本批次以外的关系",
        "created work or dependency is collected" => "新建工作或依赖已加入集合",
        _ => return escaped(text),
    };
    if line.is_empty() {
        label.into()
    } else {
        format!("第 {} 项 · {label}", escaped(line))
    }
}

fn action(edit: &Edit, reverse: bool) -> &'static str {
    match edit {
        Edit::Create { .. } if reverse => "移除工作",
        Edit::Create { .. } => "新建工作",
        Edit::Due { .. } => "截止日",
        Edit::Rename { .. } => "改名",
        Edit::Schedule { replace: None, .. } if reverse => "取消时段",
        Edit::Schedule { .. } => "排期",
        Edit::Unschedule { .. } if reverse => "恢复时段",
        Edit::Unschedule { .. } => "取消时段",
        Edit::Dependency { add, .. } if *add != reverse => "添加前置",
        Edit::Dependency { .. } => "解除前置",
        _ => "变更",
    }
}

/// Show only labels available in this board. Unavailable dependencies
/// remain counts rather than exposed identifiers.
fn context(ui: &Ui, row: &PlanRow) -> Vec<String> {
    let d = &ui.desk;
    let mut lines = vec![];
    let Some(entry) = d
        .view
        .rows
        .iter()
        .find(|r| r.item.id == row.id && !r.item.inbox)
    else {
        lines.push(if matches!(row.edit, Edit::Create { .. }) {
            "尚未创建".into()
        } else {
            "本范围未显示原工作".into()
        });
        return lines;
    };
    let home = d
        .scopes
        .iter()
        .find(|s| s.id == entry.item.home)
        .map_or_else(|| "本范围或关联范围".to_string(), |s| escaped(&s.name));
    lines.push(format!("归属  {home}"));
    if let Some(block) = entry.item.block {
        lines.push(format!("当前日程  {}", time(d.zone, block)));
    }
    if let Some(due) = entry.item.due {
        lines.push(format!("当前截止日  {due}"));
    }
    for (label, ids) in [("前置", &entry.requires), ("后续", &entry.dependents)] {
        if ids.is_empty() {
            continue;
        }
        let mut names = ids
            .iter()
            .filter_map(|id| {
                d.view
                    .rows
                    .iter()
                    .find(|r| r.item.id == *id && !r.item.inbox)
            })
            .map(|r| format!("{} {}", items::code(r.item.id), escaped(&r.item.title)))
            .collect::<Vec<_>>();
        if names.len() < ids.len() {
            names.push(format!("另有 {} 项不可见", ids.len() - names.len()));
        }
        lines.push(format!("{label} {}  {}", ids.len(), names.join("、")));
    }
    if let Some(count) = entry.outside_blockers
        && count > 0
    {
        lines.push(format!("范围外未完成前置 {count} 项"));
    }
    lines
}

pub(in crate::tui::desk::render) fn details(
    frame: &mut Frame<'_>,
    area: Rect,
    ui: &Ui,
    p: &DayPlan,
    theme: Theme,
) {
    let reverse = ui.desk.confirm && p.status == PlanStatus::Applied;
    let label = if ui.detail {
        "已选"
    } else {
        confirmation(ui, p)
    };
    let count = p.summary().selected;
    let mut rows = vec![format!(
        "{label} {count} 项 · 跳过 {} 项 · {} · {}",
        p.rows.len().saturating_sub(count),
        escaped(&p.source),
        p.id
    )];
    rows.extend(p.issues.iter().map(|s| format!("! {}", issue(s))));
    rows.extend(
        mcbtodo_client::creation_graph(p)
            .into_iter()
            .map(|s| format!("本批前置  {}", escaped(&s))),
    );
    for (i, r) in p
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| ui.detail || r.selected)
    {
        let (before, after) = changes(r, ui.desk.zone, reverse);
        rows.push(format!(
            "\n{}. {}{} · {} · {}\n  − {before}\n  + {after}",
            i + 1,
            if r.selected { "" } else { "[跳过] " },
            escaped(&r.title),
            action(&r.edit, reverse),
            r.id
        ));
        if ui.detail && !ui.desk.confirm {
            rows.extend(context(ui, r));
        }
    }
    rows.extend(
        p.conflicts
            .iter()
            .map(|s| format!("同时段  {}", escaped(s))),
    );
    let title = if ui.detail {
        " 完整计划 · ↑↓ 滚动 "
    } else {
        " 复核选中项 · ↑↓ 滚动 "
    };
    ui.viewport
        .draw(frame, area, title, &rows.join("\n"), theme);
}

pub(in crate::tui::desk::render) fn sidebar(
    frame: &mut Frame<'_>,
    area: Rect,
    ui: &Ui,
    p: &DayPlan,
    theme: Theme,
) -> Rect {
    if ui.lane != PLAN || area.width < 82 || area.height < 10 {
        return area;
    }
    let Some(row) = p.rows.get(ui.selected[PLAN]) else {
        return area;
    };
    let [list, panel] =
        Layout::horizontal([Min(1), Length((area.width / 5 * 2).clamp(34, 52))]).areas(area);
    let area = pane(frame, panel, " 工作与依赖 · o 定位 ", false, theme);
    let (before, after) = changes(row, ui.desk.zone, false);
    let mut lines = vec![];
    let mut add = |msg: String, style| {
        lines.extend(
            wrapped_lines(&msg, usize::from(area.width.max(1)))
                .map(|part| Line::styled(part, style)),
        )
    };
    add(
        format!(
            "{}  {} {}",
            action(&row.edit, false),
            items::code(row.id),
            escaped(&row.title)
        ),
        theme.title(),
    );
    add(format!("原  {before}"), theme.secondary());
    add(format!("新  {after}"), theme.accent());
    for note in context(ui, row) {
        add(note, theme.secondary());
    }
    add(format!("编号  {}", row.id), theme.muted());
    add("v 查看全部变更与依赖".into(), theme.muted());
    frame.render_widget(Paragraph::new(lines), area);
    list
}
