//! Planned work follows the current assignee. Recorded runs retain their
//! original performer when a work item is reassigned.
use super::*;
use crate::tui::{
    desk::{Action, Submission},
    review::wrapped_lines,
};
use chrono::TimeDelta;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use mcbtodo_client::desk::Performer;
use ratatui::{layout::Position, widgets::Clear};
use std::{cell::RefCell, collections::HashMap};
mod details;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui::desk) struct Members {
    seen: placement::Observation,
    names: HashMap<Id, String>,
}
impl Members {
    pub(in crate::tui::desk) fn run(&mut self, desk: &mut Desk) -> anyhow::Result<()> {
        anyhow::ensure!(self.seen.current(desk), "日程已更新，请重新查看执行者");
        self.names = desk
            .scope_members()?
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect();
        Ok(())
    }
}

pub(in crate::tui::desk) fn receive(ui: &mut Ui, reply: Members) {
    let analytics = &mut ui.mouse.analytics;
    if !reply.seen.current(&ui.desk) || ui.page != Page::Week {
        analytics.close();
        return;
    }
    if let Some(panel) = &mut analytics.panel
        && panel.people
    {
        panel.version = ui.version;
        if ui.error.is_none() {
            panel.names = reply.names;
        }
    }
}

pub(super) fn show_people(ui: &mut Ui) -> Action {
    open(ui, true);
    let user = ui.desk.user_id();
    let other = |actor: Actor| matches!(actor.0,Some(Performer::Member(id)) if id!=user);
    if ui.offline.is_some()
        || !ui.desk.view.rows.iter().filter(|r| visible(r)).any(|r| {
            other(Actor::current(r, user))
                || r.item
                    .execution
                    .runs
                    .iter()
                    .any(|run| other(Actor::new(Some(&run.executor), Some(run.assigned_by), user)))
        })
    {
        return Action::Draw;
    }
    Action::Send(Submission::Calendar(Box::new(Members {
        seen: placement::Observation::capture(&ui.desk),
        names: HashMap::new(),
    })))
}

#[derive(Default)]
pub(super) struct Analytics {
    selected: Option<Actor>,
    panel: Option<Panel>,
    shown: RefCell<Vec<(Rect, Choice)>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Actor(Option<Performer>);

impl Actor {
    fn new(who: Option<&Performer>, by: Option<Id>, user: Id) -> Self {
        Self(match who {
            Some(Performer::Me) => Some(Performer::Member(by.unwrap_or(user))),
            other => other.cloned(),
        })
    }

    fn current(row: &Row, user: Id) -> Self {
        let jobs = &row.item.execution;
        Self::new(jobs.assignment.executor.as_ref(), jobs.assigned_by, user)
    }

    fn label(&self, user: Id) -> String {
        match &self.0 {
            None => "未指派".into(),
            Some(Performer::Member(id)) if *id != user => {
                format!("账号 #{:06x}", id.as_u128() & 0xffffff)
            }
            Some(Performer::Member(_) | Performer::Me) => "我".into(),
            Some(Performer::Person(name)) => format!("标签 {}", escaped(name)),
            Some(Performer::Agent(name)) => format!("Agent {}", escaped(name)),
        }
    }
}

fn matches(ui: &Ui, row: &Row) -> bool {
    ui.page != Page::Week
        || ui
            .mouse
            .analytics
            .selected
            .as_ref()
            .is_none_or(|a| *a == Actor::current(row, ui.desk.user_id()))
}

pub(super) fn filter_days(ui: &Ui, days: &mut [Day<'_>]) {
    if ui.page == Page::Week && ui.mouse.analytics.selected.is_some() {
        for day in days {
            day.entries.retain(|entry| matches(ui, entry.row));
        }
    }
}

pub(in crate::tui::desk) fn filter_items(ui: &mut Ui) {
    if ui.page != Page::Week {
        return;
    }
    let Some(selected) = &ui.mouse.analytics.selected else {
        return;
    };
    let mut kept = 0;
    let mut index = 0;
    ui.items.retain(|&i| {
        let show = Actor::current(&ui.desk.view.rows[i], ui.desk.user_id()) == *selected;
        kept += usize::from(show && index < ui.day_count);
        index += 1;
        show
    });
    ui.day_count = kept;
}

#[derive(Default)]
struct Totals {
    events: Vec<(DateTime<Utc>, i32)>,
    plan: TimeDelta,
    done: TimeDelta,
    actual: TimeDelta,
    covered: TimeDelta,
    parallel: TimeDelta,
}

impl Totals {
    fn add(&mut self, slot: TimeBlock, complete: bool) {
        self.events.extend([(slot.start, 1), (slot.end, -1)]);
        self.plan += slot.end - slot.start;
        if complete {
            self.done += slot.end - slot.start;
        }
    }

    // Integrate the two predicates "at least one" and "at least two".
    // Triple overlaps count once, adjacent half-open blocks never overlap.
    fn finish(&mut self) {
        self.events.sort_unstable();
        let mut n = 0;
        for pair in self.events.windows(2) {
            let [(left, delta), (right, _)] = pair else {
                continue;
            };
            n += delta;
            if n > 0 {
                self.covered += *right - *left;
            }
            if n > 1 {
                self.parallel += *right - *left;
            }
        }
    }
}

#[derive(Default)]
struct Summary {
    all: Totals,
    actors: HashMap<Actor, Totals>,
}

fn totals(desk: &Desk, first: NaiveDate, last: NaiveDate, now: DateTime<Utc>) -> Summary {
    let mut summary = Summary::default();
    let Some((start, end)) = DateSpan::new(first, last)
        .ok()
        .and_then(|span| date_window(span, desk.zone))
    else {
        return summary;
    };
    let clip = |block: TimeBlock| {
        let start = block.start.max(start);
        let end = block.end.min(end);
        (start < end).then_some(TimeBlock { start, end })
    };
    let user = desk.user_id();
    for row in desk.view.rows.iter().filter(|r| visible(r)) {
        let item = &row.item;
        let mut slots = item.blocks().filter_map(clip).peekable();
        if slots.peek().is_some()
            || (item.status.is_active() && item.block.is_none())
            || item.due.is_some_and(|d| first <= d && d <= last)
        {
            let person = summary.actors.entry(Actor::current(row, user)).or_default();
            for block in slots {
                let done = item.status == WorkItemStatus::Completed;
                person.add(block, done);
                summary.all.add(block, done);
            }
        }
        for run in &item.execution.runs {
            let Some(slot) = clip(TimeBlock {
                start: run.started,
                end: run.ended.unwrap_or(now),
            }) else {
                continue;
            };
            let actor = Actor::new(Some(&run.executor), Some(run.assigned_by), user);
            let elapsed = slot.end - slot.start;
            summary.actors.entry(actor).or_default().actual += elapsed;
            summary.all.actual += elapsed;
        }
    }
    summary.all.finish();
    for t in summary.actors.values_mut() {
        t.finish();
    }
    summary
}

fn duration(value: TimeDelta) -> String {
    if value > TimeDelta::zero() && value < TimeDelta::minutes(1) {
        return "<1分".into();
    }
    let m = value.num_minutes();
    if m >= 60 {
        format!("{}时{:02}分", m / 60, m % 60)
    } else {
        format!("{m}分")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    All,
    Person(Actor),
    Item(Id),
    Appointment(Id, TimeBlock),
    Project(Id),
    Day(NaiveDate, Option<Actor>),
}

enum Details {
    Project(Id),
    Days(Option<Actor>),
}

struct Panel {
    people: bool,
    details: Option<Details>,
    names: HashMap<Id, String>,
    query: String,
    overlap: bool,
    index: usize,
    version: u64,
    down: Option<Choice>,
}

impl Analytics {
    pub(super) fn active(&self) -> bool {
        self.panel.is_some()
    }
    pub(super) fn close(&mut self) {
        self.panel = None;
        self.shown.get_mut().clear();
    }
}

pub(super) fn open(ui: &mut Ui, people: bool) {
    ui.mouse.analytics.close();
    ui.mouse.analytics.panel = Some(Panel {
        people,
        details: None,
        names: HashMap::new(),
        query: String::new(),
        overlap: false,
        index: 0,
        version: ui.version,
        down: None,
    });
    ui.error = None;
    ui.prefix = false;
}

pub(super) fn project(ui: &mut Ui, id: Id) {
    open(ui, false);
    if let Some(panel) = &mut ui.mouse.analytics.panel {
        panel.details = Some(Details::Project(id));
    }
}

pub(super) fn hint(ui: &Ui) -> Option<String> {
    let analytics = &ui.mouse.analytics;
    if let Some(panel) = &analytics.panel {
        return Some(
            if panel.details.is_some() {
                "↑↓ 选择 · Enter 查看 · ← 或 Esc 返回"
            } else if panel.people {
                "输入姓名或账号搜索 · ↑↓ 选择 · Enter 筛选 · → 逐日明细 · Esc 返回"
            } else {
                "↑↓ 选工作 · Enter 查看 · p 并行 · F6 周历 · Esc 返回"
            }
            .into(),
        );
    }
    if ui.page == Page::Week
        && let Some(actor) = &analytics.selected
    {
        return Some(format!(
            "W 执行者 · {} · w 当日安排 · Tab 待安排",
            actor.label(ui.desk.user_id())
        ));
    }
    None
}

fn choose(ui: &mut Ui, choice: Choice) -> Action {
    if let Choice::Project(id) = choice {
        project(ui, id);
        return Action::Draw;
    }
    ui.mouse.analytics.close();
    if let Choice::Item(id) | Choice::Appointment(id, _) = choice {
        if ui
            .items
            .iter()
            .any(|&index| ui.desk.view.rows[index].item.id == id)
        {
            mouse::select(ui, id);
        } else {
            // A project may include work on other dates. A recorded run
            // may belong to an earlier assignee. Keep both reachable.
            ui.open(Page::Items);
            ui.reveal_item(Some(id));
            ui.rebuild(Some(id));
        }
        if let Choice::Appointment(_, original) = choice {
            segments::remember(ui, id, Some(original));
        }
        if ui.focus() == Some(id) {
            ui.inspect = true;
        }
        return Action::Draw;
    }
    let old = ui.focus();
    let mut target = None;
    ui.mouse.analytics.selected = match choice {
        Choice::Person(actor) => Some(actor),
        Choice::Day(day, actor) => {
            target = Some(day);
            actor
        }
        _ => None,
    };
    ui.item_index = 0;
    ui.rebuild(old);
    target.map_or(Action::Draw, |date| mouse::show_day(ui, date))
}

pub(super) fn key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    let analytics = &mut ui.mouse.analytics;
    let Some(panel) = &mut analytics.panel else {
        if !ui.page.calendar()
            || ui.inspect
            || key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || key.kind != KeyEventKind::Press
        {
            return None;
        }
        match key.code {
            Char('w') => open(ui, false),
            Char('W') if ui.page == Page::Week => return Some(show_people(ui)),
            _ => return None,
        }
        return Some(Action::Draw);
    };
    if matches!(key.code, Esc | Left) && panel.details.take().is_some() {
        panel.index = 0;
        panel.down = None;
        analytics.shown.get_mut().clear();
        return Some(Action::Draw);
    }
    if panel.version != ui.version || key.code == Esc {
        analytics.close();
        return Some(Action::Draw);
    }
    let mut query_changed = false;
    let shown = analytics.shown.get_mut();
    match key.code {
        Enter if key.kind == KeyEventKind::Press => {
            if let Some((rect, choice)) = shown.get(panel.index).cloned()
                && !rect.is_empty()
            {
                return Some(choose(ui, choice));
            }
            return Some(Action::Draw);
        }
        Right if panel.people && panel.details.is_none() => {
            if let Some((rect, choice)) = shown.get(panel.index)
                && !rect.is_empty()
            {
                let actor = match choice {
                    Choice::Person(actor) => Some(actor.clone()),
                    Choice::All => None,
                    _ => return Some(Action::Draw),
                };
                panel.details = Some(Details::Days(actor));
                panel.index = ui.desk.view.date.weekday().num_days_from_monday() as usize;
                panel.down = None;
                shown.clear();
            }
        }
        F(6) if !panel.people => {
            analytics.close();
            return Some(ui.open(Page::Week));
        }
        Char('p') if !panel.people && panel.details.is_none() => {
            panel.overlap = !panel.overlap;
            query_changed = true;
        }
        Char('w') if !panel.people => {
            analytics.close();
            return Some(Action::Draw);
        }
        Char(c)
            if panel.people
                && panel.details.is_none()
                && !c.is_control()
                && panel.query.len() < 200 =>
        {
            panel.query.push(c);
            query_changed = true;
        }
        Backspace if panel.people && panel.details.is_none() => {
            panel.query.pop();
            query_changed = true;
        }
        code => crate::tui::workbench::move_cursor(&mut panel.index, shown.len(), code),
    }
    if query_changed {
        panel.index = 0;
        panel.down = None;
        shown.clear();
    }
    Some(Action::Draw)
}

pub(super) fn mouse(ui: &mut Ui, event: MouseEvent) -> Action {
    use MouseButton::{Left, Right};
    use MouseEventKind::*;
    let analytics = &mut ui.mouse.analytics;
    let Some(panel) = &mut analytics.panel else {
        return Action::Draw;
    };
    if panel.version != ui.version || event.kind == Down(Right) {
        analytics.close();
        return Action::Draw;
    }
    let pos = Position::new(event.column, event.row);
    let shown = analytics.shown.get_mut();
    let hit = shown
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .map(|(_, choice)| choice.clone());
    match event.kind {
        Down(Left) => {
            if hit.is_none() {
                analytics.close();
            } else {
                panel.down = hit;
            }
        }
        Up(Left) => {
            if let Some(choice) = panel.down.take()
                && Some(&choice) == hit.as_ref()
            {
                return choose(ui, choice);
            }
        }
        ScrollUp => panel.index = panel.index.saturating_sub(1),
        ScrollDown => panel.index = (panel.index + 1).min(shown.len().saturating_sub(1)),
        _ => {}
    }
    Action::Draw
}

type Rows = Vec<(Choice, String)>;

fn people(ui: &Ui, panel: &Panel) -> (Vec<String>, Rows) {
    let date = ui.desk.view.date;
    let first = date
        .checked_sub_days(Days::new(date.weekday().num_days_from_monday().into()))
        .unwrap_or(date);
    let last = first.checked_add_days(Days::new(6)).unwrap_or(date);
    let summary = totals(&ui.desk, first, last, Utc::now());
    let mut actors: Vec<_> = summary.actors.into_iter().collect();
    let user = ui.desk.user_id();
    actors.sort_by_cached_key(|(actor, _)| actor.label(user));
    let label = |name: String, t: &Totals| {
        format!(
            "{name}   已排 {} · 计划 {} · 实际 {}",
            duration(t.covered),
            duration(t.plan),
            duration(t.actual)
        )
    };
    let query = panel.query.to_lowercase();
    let mut items = vec![];
    if query.is_empty() {
        items.push((Choice::All, label("显示全部".into(), &summary.all)));
    }
    for (actor, t) in actors {
        let mut name = actor.label(user);
        if let Some(Performer::Member(id)) = &actor.0 {
            if let Some(label) = panel.names.get(id) {
                name = format!("{} · {name}", escaped(label));
            } else if *id == user {
                name = format!("{} · {name}", escaped(ui.desk.user_name()));
            }
        }
        if name.to_lowercase().contains(&query)
            || matches!(&actor.0,Some(Performer::Member(id)) if id.to_string().contains(&query))
        {
            items.push((Choice::Person(actor), label(name, &t)));
        }
    }
    let head = vec![format!(
        "{} – {} · 搜索 {}",
        first.format("%m/%d"),
        last.format("%m/%d"),
        escaped(&panel.query)
    )];
    (head, items)
}

fn details(ui: &Ui, panel: &Panel) -> (Vec<String>, Rows) {
    let date = ui.desk.view.date;
    let now = Utc::now();
    let mut stats = totals(&ui.desk, date, date, now);
    let t = if ui.page == Page::Week
        && let Some(actor) = &ui.mouse.analytics.selected
    {
        stats.actors.remove(actor).unwrap_or_default()
    } else {
        stats.all
    };
    let head = vec![
        format!(
            "已排 {} · 计划累计 {} · 并行 {}",
            duration(t.covered),
            duration(t.plan),
            duration(t.parallel)
        ),
        format!(
            "剩余 {} · 已完成 {} · 实际累计 {}",
            duration(t.plan - t.done),
            duration(t.done),
            duration(t.actual)
        ),
    ];
    let mut days = days(&ui.desk, date, 1);
    filter_days(ui, &mut days);
    let entries = &days[0].entries;
    let mut end = None;
    let mut items = vec![];
    for (i, e) in entries.iter().enumerate() {
        let label = if let Some(slot) = e.slot {
            let overlaps = end.is_some_and(|t| slot.start < t)
                || entries
                    .get(i + 1)
                    .and_then(|n| n.slot)
                    .is_some_and(|next| next.start < slot.end);
            end = Some(end.unwrap_or(slot.end).max(slot.end));
            if panel.overlap && !overlaps {
                continue;
            }
            let start = clock(slot.start, ui.desk.zone);
            let until = if slot.end.with_timezone(&ui.desk.zone).date_naive() != date {
                "24:00".into()
            } else {
                clock(slot.end, ui.desk.zone)
            };
            format!(
                "{start}–{until} {}{}",
                if overlaps { "并行" } else { "" },
                if e.due { " 今日截止" } else { "" }
            )
        } else if !panel.overlap {
            "今日截止".into()
        } else {
            continue;
        };
        let item = &e.row.item;
        let mark = if item.status.is_active() {
            "○"
        } else {
            "✓"
        };
        items.push((
            e.original.map_or(Choice::Item(item.id), |slot| {
                Choice::Appointment(item.id, slot)
            }),
            format!("{label} {mark}{}", escaped(&item.title)),
        ));
    }
    if !panel.overlap {
        details::day_extras(ui, &days[0], now, &mut items);
    }
    (head, items)
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let analytics = &ui.mouse.analytics;
    let Some(panel) = &analytics.panel else {
        return;
    };
    let mut shown = analytics.shown.borrow_mut();
    shown.clear();
    if panel.version != ui.version {
        frame.render_widget(
            Span::styled("日程已更新，请重新打开", theme.warning()),
            area,
        );
        return;
    }
    let (name, (heading, rows)) = match &panel.details {
        Some(Details::Project(id)) => ("项目明细", details::project(ui, *id)),
        Some(Details::Days(actor)) => ("逐日计划与实际", details::week(ui, actor.as_ref())),
        None if panel.people => ("执行者 · W", people(ui, panel)),
        None if panel.overlap => ("并行安排 · p", details(ui, panel)),
        None => ("当日安排 · w", details(ui, panel)),
    };
    let border = theme
        .focused_panel(format!(" {name}   {} ", ui.desk.view.date))
        .style(Style::new().bg(theme.surface));
    let popup = area.centered(
        Constraint::Length(area.width.min(86)),
        Constraint::Length(area.height.min(20)),
    );
    frame.render_widget(Clear, popup);
    let body = border.inner(popup);
    frame.render_widget(border, popup);
    if body.is_empty() {
        return;
    }
    let mut lines = body.rows().peekable();
    for text in heading {
        for part in wrapped_lines(&text, body.width.into()) {
            let Some(line) = lines.next() else { return };
            frame.render_widget(Span::styled(part, theme.accent()), line);
        }
    }
    let Some(first) = lines.peek() else { return };
    let space = usize::from(body.bottom() - first.y);
    let start = panel
        .index
        .saturating_sub(space / 2)
        .min(rows.len().saturating_sub(space));
    if rows.is_empty()
        && let Some(line) = lines.next()
    {
        frame.render_widget(Span::styled(" 没有符合条件的记录", theme.muted()), line);
    }
    for (i, (choice, label)) in rows.into_iter().enumerate() {
        let mut hit = Rect::default();
        if i >= start
            && let Some(line) = lines.next()
        {
            hit = line;
            let style = if panel.index == i {
                theme.selected()
            } else {
                theme.secondary()
            };
            frame.render_widget(
                Span::styled(
                    format!(" {} {label}", if panel.index == i { "›" } else { " " }),
                    style,
                ),
                line,
            );
        }
        shown.push((hit, choice));
    }
}

#[cfg(test)]
mod tests;
