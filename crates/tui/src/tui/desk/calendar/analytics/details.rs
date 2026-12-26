//! Detail lists use only the authorized projection. An actual-only run is
//! reachable without adding a synthetic appointment to the calendar.
use super::*;

pub(super) fn day_extras(ui: &Ui, day: &Day<'_>, now: DateTime<Utc>, rows: &mut Rows) {
    let desk = &ui.desk;
    let selected = ui
        .mouse
        .analytics
        .selected
        .as_ref()
        .filter(|_| ui.page == Page::Week);
    let on_schedule: HashSet<_> = day.entries.iter().map(|entry| entry.row.item.id).collect();
    for row in desk
        .view
        .rows
        .iter()
        .filter(|row| visible(row) && !on_schedule.contains(&row.item.id))
    {
        let actual = row
            .item
            .execution
            .runs
            .iter()
            .filter(|run| {
                selected.is_none_or(|who| {
                    *who == Actor::new(Some(&run.executor), Some(run.assigned_by), desk.user_id())
                })
            })
            .filter_map(|run| {
                day.clip(TimeBlock {
                    start: run.started,
                    end: run.ended.unwrap_or(now),
                })
            })
            .fold(TimeDelta::zero(), |total, block| {
                total + (block.end - block.start)
            });
        if actual > TimeDelta::zero() {
            rows.push((
                Choice::Item(row.item.id),
                format!("实际 {}  {}", duration(actual), escaped(&row.item.title)),
            ));
        }
    }
    for (scope, project) in projects(desk).filter(|(_, p)| p.on(day.date)) {
        let due = if project.due == Some(day.date) {
            " · 当日截止"
        } else {
            ""
        };
        rows.push((
            Choice::Project(scope.id),
            format!("◇ 项目  {}{due}", escaped(&scope.name)),
        ));
    }
}

pub(super) fn project(ui: &Ui, id: Id) -> (Vec<String>, Rows) {
    let desk = &ui.desk;
    let Some((_, project)) = projects(desk).find(|(s, _)| s.id == id) else {
        return (vec!["项目已变化，请重新打开".into()], vec![]);
    };
    let mut lines = vec![escaped(&desk.scope_path(id))];
    if let Some(span) = project.active {
        lines.push(format!("活动期 {} 至 {}", span.start(), span.through()));
    }
    if let Some(due) = project.due {
        lines.push(format!("截止日 {due}"));
    }
    let mut work = desk
        .view
        .rows
        .iter()
        .filter(|r| visible(r) && r.item.home == id && matches(ui, r))
        .map(|r| &r.item)
        .collect::<Vec<_>>();
    work.sort_by_key(|item| {
        (
            item.block.is_none(),
            item.blocks().map(|b| b.start).min(),
            item.due,
            item.id,
        )
    });
    lines.push(format!("当前范围相关工作 {} 项", work.len()));
    let rows = work
        .into_iter()
        .map(|item| {
            let when = if let Some(slot) = item.blocks().min_by_key(|b| b.start) {
                format!(
                    "{}",
                    slot.start.with_timezone(&desk.zone).format("%m-%d %R")
                )
            } else if let Some(due) = item.due {
                format!("{} 截止", due.format("%m-%d"))
            } else {
                "未排期".into()
            };
            let when = if item.extra_blocks.is_empty() {
                when
            } else {
                format!("{when} 起 · 共{}段", 1 + item.extra_blocks.len())
            };
            let done = if item.status.is_active() {
                "○"
            } else {
                "✓"
            };
            (
                Choice::Item(item.id),
                format!("{when}   {done} {}", escaped(&item.title)),
            )
        })
        .collect();
    (lines, rows)
}

pub(super) fn week(ui: &Ui, selection: Option<&Actor>) -> (Vec<String>, Rows) {
    let desk = &ui.desk;
    let now = Utc::now();
    let date = desk.view.date;
    let first = date
        .checked_sub_days(Days::new(date.weekday().num_days_from_monday().into()))
        .unwrap_or(date);
    let label = selection.map_or_else(|| "全部执行者".into(), |actor| actor.label(desk.user_id()));
    let rows = (0..7)
        .filter_map(|i| first.checked_add_days(Days::new(i)))
        .map(|day| {
            let mut summary = totals(desk, day, day, now);
            let t = if let Some(a) = selection {
                summary.actors.remove(a).unwrap_or_default()
            } else {
                summary.all
            };
            let name = WEEKDAYS[day.weekday().num_days_from_monday() as usize];
            let text = format!(
                "{} {name}  计划 {} · 实际 {} · 已排 {} · 并行 {}",
                day.format("%m/%d"),
                duration(t.plan),
                duration(t.actual),
                duration(t.covered),
                duration(t.parallel)
            );
            (Choice::Day(day, selection.cloned()), text)
        })
        .collect();
    (vec![label], rows)
}
