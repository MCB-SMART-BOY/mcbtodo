//! Compare authorized schedule changes with this window's board. Snapshot
//! values remain separate from today's work, even after a later edit.
use super::*;
use chrono::{Days, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Edit,
    planning::PlanRow,
    time::{DateSpan, DateTimeSpan, date_window},
    workspace::TimeBlock,
};
use std::collections::HashSet;

mod review;
use review::confirmation;
pub(super) use review::{details, hint, issue, sidebar};
#[cfg(test)]
mod tests;

fn interval(span: DateTimeSpan) -> TimeBlock {
    TimeBlock {
        start: span.start_utc(),
        end: span.end_utc(),
    }
}

fn bounds(edit: &Edit, zone: Tz) -> (Option<TimeBlock>, Option<TimeBlock>) {
    match edit {
        Edit::Schedule {
            start,
            end,
            replace,
            ..
        } => (
            replace.map(interval),
            mcbtodo_domain::edit::parse_block(start, end, zone)
                .ok()
                .map(interval),
        ),
        Edit::Unschedule { remove, .. } => (Some(interval(*remove)), None),
        _ => (None, None),
    }
}

fn time(zone: Tz, block: TimeBlock) -> String {
    let a = block.start.with_timezone(&zone);
    let b = block.end.with_timezone(&zone);
    let same = a.date_naive() == b.date_naive();
    format!(
        "{} – {}",
        a.format("%F %R %:z"),
        b.format(if same { "%R %:z" } else { "%F %R %:z" })
    )
}

fn changes(row: &PlanRow, zone: Tz, reverse: bool) -> (String, String) {
    let (old, new) = bounds(&row.edit, zone);
    let field = |block: Option<TimeBlock>, value: &str| {
        if let Some(block) = block {
            return time(zone, block);
        }
        if value == "—" {
            match row.edit {
                Edit::Schedule { .. } | Edit::Unschedule { .. } => return "未安排".into(),
                Edit::Due { .. } => return "无截止日".into(),
                Edit::Dependency { .. } => return "无此依赖".into(),
                Edit::Create { .. } => return "尚未创建".into(),
                _ => {}
            }
        }
        escaped(value)
    };
    let before = field(old, &row.before);
    let after = field(new, &row.after);
    if reverse {
        (
            after,
            if matches!(row.edit, Edit::Create { .. }) {
                "移除本批新建的工作".into()
            } else {
                before
            },
        )
    } else {
        (before, after)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Current,
    Old,
    Proposed,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Current => "当前日程",
            Self::Old => "原时段",
            Self::Proposed => "预计时段",
        }
    }
}

struct Slot<'a> {
    block: TimeBlock,
    kind: Kind,
    name: &'a str,
    id: Id,
}

/// The day scale starts at the first actual instant of the civil day. A
/// repeated hour receives its own cells and is distinguished by UTC offset.
fn day(rows: &mut Vec<String>, slots: &[Slot<'_>], date: NaiveDate, zone: Tz, width: usize) {
    let Some((start, end)) = DateSpan::new(date, date)
        .ok()
        .and_then(|s| date_window(s, zone))
    else {
        return;
    };
    let minutes = (end - start).num_minutes().max(1);
    rows.push(format!(
        "\n{date}  ·  {} 小时 {} 分",
        minutes / 60,
        minutes % 60
    ));
    let mut clipped = slots
        .iter()
        .filter_map(|s| {
            let a = s.block.start.max(start);
            let b = s.block.end.min(end);
            (a < b).then_some((a, b, s))
        })
        .collect::<Vec<_>>();
    clipped.sort_by_key(|(a, b, s)| (*a, s.kind, *b, s.id));
    if clipped.is_empty() {
        rows.push("  当天没有安排".into());
        return;
    }
    let mut until = start;
    for (a, b, s) in clipped {
        let mark = if s.kind != Kind::Old && a < until {
            " · 并行"
        } else {
            ""
        };
        if s.kind != Kind::Old {
            until = until.max(b);
        }
        let scale = if width >= 80 {
            let cols = (width - 56).min(48) as i64;
            let from = (a - start).num_minutes() * cols / minutes;
            let to = (((b - start).num_minutes() * cols + minutes - 1) / minutes)
                .max(from + 1)
                .min(cols);
            let fill = match s.kind {
                Kind::Old => "░",
                Kind::Current => "─",
                Kind::Proposed => "━",
            };
            format!(
                "│{}{}{}│ ",
                " ".repeat(from as usize),
                fill.repeat((to - from) as usize),
                " ".repeat((cols - to) as usize)
            )
        } else {
            String::new()
        };
        let continued = if s.block.start < start { "↤" } else { " " };
        let carry = if s.block.end > end { "↦" } else { " " };
        let shifted =
            minutes != 1440 || a.with_timezone(&zone).offset() != b.with_timezone(&zone).offset();
        let pattern = if shifted { "%R %:z" } else { "%R" };
        let until = if b == end {
            "24:00".into()
        } else {
            b.with_timezone(&zone).format(pattern).to_string()
        };
        rows.push(format!(
            "{scale}{continued}{}–{until}{carry} {}  {} {}{mark}",
            a.with_timezone(&zone).format(pattern),
            s.kind.label(),
            items::code(s.id),
            escaped(s.name)
        ));
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, p: &DayPlan, theme: Theme) {
    let reverse = ui.desk.confirm && p.status == PlanStatus::Applied;
    let preview = p.status == PlanStatus::Draft || reverse;
    let zone = ui.desk.zone;
    let mut lines = vec![format!(
        "{}  ·  {}  ·  已选 {}/{}  ·  {}",
        escaped(&p.source),
        if ui.desk.confirm {
            confirmation(ui, p)
        } else {
            plan_status(p.status)
        },
        p.summary().selected,
        p.rows.len(),
        zone
    )];
    let mut changed = HashSet::new();
    let mut slots = Vec::new();
    let mut anchor = None;
    let mut pairs = vec![];
    for (i, r) in p.rows.iter().enumerate().filter(|(_, r)| r.selected) {
        let (old, new) = bounds(&r.edit, zone);
        let next = if reverse { old } else { new };
        if let Some(span) = next.or(old).or(new) {
            anchor.get_or_insert(span.start.with_timezone(&zone).date_naive());
            if preview {
                if let Some(previous) = if reverse { new } else { old } {
                    changed.insert((r.id, previous.start, previous.end));
                }
                if let Some(block) = next {
                    slots.push(Slot {
                        block,
                        kind: Kind::Proposed,
                        name: &r.title,
                        id: r.id,
                    });
                }
            }
        }
        let (from, to) = changes(r, zone, reverse);
        pairs.push(format!(
            "{}. {}  {}\n  原  {from}\n  新  {to}",
            i + 1,
            escaped(&r.title),
            items::code(r.id)
        ));
    }
    if let Some(anchor) = anchor {
        for row in &ui.desk.view.rows {
            if row.item.inbox {
                continue;
            }
            for block in row.item.blocks() {
                let kind = if changed.contains(&(row.item.id, block.start, block.end)) {
                    Kind::Old
                } else {
                    Kind::Current
                };
                slots.push(Slot {
                    block,
                    kind,
                    name: &row.item.title,
                    id: row.item.id,
                });
            }
        }
        lines.push(if preview {
            "前后各一天 · 原时段将被替换 · 并行仅供参考".into()
        } else {
            "前后各一天 · 显示当前日程，历史变更见下方".into()
        });
        for date in [
            anchor.checked_sub_days(Days::new(1)),
            Some(anchor),
            anchor.checked_add_days(Days::new(1)),
        ]
        .into_iter()
        .flatten()
        {
            day(
                &mut lines,
                &slots,
                date,
                zone,
                usize::from(area.width.saturating_sub(4)),
            );
        }
    }
    lines.push("\n已选变更 · 完整日期与时区偏移".into());
    lines.extend(pairs);
    lines.extend(
        p.conflicts
            .iter()
            .map(|s| format!("同时段  {}", escaped(s))),
    );
    lines.extend(p.issues.iter().map(|s| format!("! {}", review::issue(s))));
    ui.viewport.draw(
        frame,
        area,
        " 日程对照 · 已选变更与当前日程 · Esc 返回 ",
        &lines.join("\n"),
        theme,
    );
}
