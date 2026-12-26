//! Collect hit regions while painting, including the actual winner of each
//! folded cell. Never infer a work ID from a coordinate on a later frame.
use super::{placement::Observation, *};
use crate::tui::{
    desk::{Action, Field, Filter, Submission, Update, batch, navigation::Sort},
    review::wrapped_lines,
};
use chrono::Timelike;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{layout::Position, style::Modifier, widgets::Clear};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    People,
    Date(NaiveDate),
    Project(NaiveDate, Id),
    Card(NaiveDate, Id, Option<TimeBlock>),
    Slot(NaiveDate, DateTime<Utc>, Option<(Id, TimeBlock)>),
    End(NaiveDate, DateTime<Utc>, Id, TimeBlock),
    List(Id),
}

impl Target {
    pub(super) fn id(self) -> Option<Id> {
        match self {
            Self::Date(_) | Self::People | Self::Project(..) => None,
            Self::Card(_, id, _) | Self::End(_, _, id, _) | Self::List(id) => Some(id),
            Self::Slot(_, _, slot) => slot.map(|(id, _)| id),
        }
    }

    pub(super) fn block(self) -> Option<TimeBlock> {
        match self {
            Self::Card(_, _, b) => b,
            Self::Slot(_, _, Some((_, b))) | Self::End(_, _, _, b) => Some(b),
            _ => None,
        }
    }

    pub(super) fn date(self) -> Option<NaiveDate> {
        match self {
            Self::Date(d)
            | Self::Project(d, _)
            | Self::Card(d, ..)
            | Self::Slot(d, ..)
            | Self::End(d, ..) => Some(d),
            Self::List(_) | Self::People => None,
        }
    }

    pub(super) fn instant(self) -> Option<DateTime<Utc>> {
        match self {
            Self::Slot(_, at, _) | Self::End(_, at, ..) => Some(at),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    board: Observation,
    version: u64,
    page: Page,
    focus: Option<Id>,
    screen: Rect,
    grid: Rect,
}

impl Stamp {
    fn current(&self, ui: &Ui) -> bool {
        self.board.current(&ui.desk)
            && self.version == ui.version
            && self.page == ui.page
            && self.focus == ui.focus()
    }
}

#[derive(Default)]
struct Map {
    stamp: Option<Stamp>,
    cells: Vec<(Rect, Target)>,
}

impl Map {
    fn at(&self, pos: Position) -> Option<(Rect, Target)> {
        self.cells
            .iter()
            .rev()
            .copied()
            .find(|(area, _)| area.contains(pos))
    }
}

struct Gesture {
    stamp: Stamp,
    origin: Option<Position>,
    source: Target,
    shift: bool,
    moved: bool,
    hover: Option<(Rect, Target)>,
    proposal: Option<Placement>,
    shown: Cell<bool>,
}

impl Gesture {
    fn same_layout(&self, map: &Map) -> bool {
        (!self.moved && self.origin.is_none()) || map.stamp.as_ref() == Some(&self.stamp)
    }

    fn current(&self, ui: &Ui) -> bool {
        let map = ui.mouse.map.borrow();
        self.stamp.current(ui)
            && self.same_layout(&map)
            && self
                .origin
                .is_none_or(|pos| map.at(pos).is_some_and(|(_, hit)| hit == self.source))
    }
}

#[derive(Default)]
pub(in crate::tui::desk) struct Mouse {
    pub(super) settings: settings::Settings,
    pub(super) timeline: Cell<Option<week::Timeline>>,
    pub(super) free: Option<free::Suggestions>,
    pub(super) analytics: analytics::Analytics,
    map: RefCell<Map>,
    gesture: Option<Gesture>,
    follow: Option<Target>,
}

impl Mouse {
    pub(in crate::tui::desk) fn active(&self) -> bool {
        self.gesture.is_some() || self.analytics.active()
    }

    pub(in crate::tui::desk) fn reset(&mut self) {
        self.gesture = None;
        self.analytics.close();
        self.map.get_mut().stamp = None;
        self.map.get_mut().cells.clear();
    }

    pub(super) fn begin(&self, ui: &Ui, screen: Rect, grid: Rect) {
        let mut map = self.map.borrow_mut();
        map.cells.clear();
        map.stamp = Some(Stamp {
            board: Observation::capture(&ui.desk),
            version: ui.version,
            page: ui.page,
            focus: ui.focus(),
            screen,
            grid,
        });
        if let Some(gesture) = &self.gesture {
            gesture.shown.set(false);
        }
    }

    pub(super) fn register(&self, area: Rect, target: Target) {
        if !area.is_empty() {
            self.map.borrow_mut().cells.push((area, target));
        }
    }

    pub(super) fn overlay(&self, frame: &mut Frame<'_>, ui: &Ui, area: Rect, theme: Theme) {
        let Some(gesture) = &self.gesture else { return };
        // The list is registered after the calendar. Compare the full
        // origin at input time, when both parts have been rendered.
        if !gesture.stamp.current(ui) || !gesture.same_layout(&self.map.borrow()) {
            return;
        }
        if let Some(request) = &gesture.proposal {
            gesture.shown.set(review(frame, area, ui, request, theme));
        } else if let Some((line, _)) = gesture.hover {
            frame
                .buffer_mut()
                .set_style(line, Style::new().add_modifier(Modifier::UNDERLINED));
        }
    }
}

pub(in crate::tui::desk) fn list(ui: &Ui, area: Rect) -> usize {
    let shown = usize::from(area.height);
    let start = ui
        .item_index
        .saturating_sub(shown / 2)
        .min(ui.items.len().saturating_sub(shown));
    for (line, &index) in area.rows().zip(ui.items.iter().skip(start)) {
        ui.mouse
            .register(line, Target::List(ui.desk.view.rows[index].item.id));
    }
    start
}

pub(super) fn select(ui: &mut Ui, id: Id) {
    if let Some(index) = ui
        .items
        .iter()
        .position(|&i| ui.desk.view.rows[i].item.id == id)
    {
        ui.item_index = index;
        ui.desk.focus = Some(id);
        ui.feedback = None;
    } else {
        ui.error = Some("工作已变化，请重新选择".into());
    }
}

pub(in crate::tui::desk) fn day_reply(ui: &mut Ui, ok: bool) {
    if let Some(target) = ui.mouse.follow.take()
        && ok
        && ui.page.calendar()
        && target.date() == Some(ui.desk.view.date)
    {
        if let Target::Project(_, id) = target {
            analytics::project(ui, id);
        } else if let Some(id) = target.id() {
            select(ui, id);
            segments::remember(ui, id, target.block());
            ui.inspect = ui.focus() == Some(id) && (!ui.wide.get() || ui.hide_details);
        } else {
            analytics::open(ui, false);
        }
    }
}

pub(super) fn show_day(ui: &mut Ui, date: NaiveDate) -> Action {
    if date == ui.desk.view.date && ui.page.calendar() {
        analytics::open(ui, false);
        return Action::Draw;
    }
    let action = ui.request_day(
        Some(date),
        if ui.page.calendar() {
            ui.page
        } else {
            Page::Week
        },
    );
    if matches!(action, Action::Send(_)) {
        ui.mouse.follow = Some(Target::Date(date));
    }
    action
}

// Creation and placement have distinct receipts. Never infer creation
// from a matching title or a later workspace refresh.
pub(in crate::tui::desk) fn created_slot(ui: &Ui, update: &Update) -> Option<(Id, TimeBlock)> {
    use mcbtodo_client::desk::{DeskAction, WriteStatus};
    let Field::AddAt(slot) = ui.composer.as_ref()?.field? else {
        return None;
    };
    let before = &ui.desk;
    let next = &update.desk;
    let id = next.focus?;
    if !matches!(update.reply, Some(Submission::Control(DeskAction::Add(_))))
        || update.error.is_some()
        || !ui.page.calendar()
        || before.scope != next.scope
        || before.zone != next.zone
        || before.user_id() != next.user_id()
        || before.session_id() != next.session_id()
        || before.view.cursor.root != next.view.cursor.root
        || before.view.cursor.epoch != next.view.cursor.epoch
        || next.write_status() != WriteStatus::Ready
        || before.last_acknowledged_write() == next.last_acknowledged_write()
        || next.last_acknowledged_write().is_none()
        || before.view.rows.iter().any(|r| r.item.id == id)
        || !next.view.rows.iter().any(|r| {
            r.item.id == id
                && r.item.home == next.scope
                && !r.item.inbox
                && r.item.status.is_active()
                && r.item.block.is_none()
        })
    {
        return None;
    }
    Some((id, slot))
}

pub(in crate::tui::desk) fn offer_created(ui: &mut Ui, (id, slot): (Id, TimeBlock)) {
    if ui.chat || !ui.page.calendar() {
        return;
    }
    let source = Target::List(id);
    let target = Target::Slot(
        slot.start.with_timezone(&ui.desk.zone).date_naive(),
        slot.start,
        None,
    );
    let Ok(mut p) = Placement::propose(ui, source, target, false) else {
        return;
    };
    p.block = slot;
    ui.mouse.gesture = Some(Gesture {
        stamp: Stamp {
            board: Observation::capture(&ui.desk),
            version: ui.version,
            page: ui.page,
            focus: ui.focus(),
            screen: Rect::default(),
            grid: Rect::default(),
        },
        origin: None,
        source,
        shift: false,
        moved: false,
        hover: None,
        proposal: Some(p),
        shown: Cell::new(false),
    });
}

fn click(ui: &mut Ui, target: Target) -> Action {
    if target == Target::People {
        return analytics::show_people(ui);
    }
    if let Target::Slot(_, at, None) = target
        && ui.desk.can_write_work()
        && ui.offline.is_none()
        && ui.desk.write_status() == mcbtodo_client::desk::WriteStatus::Ready
        && let Some(block) = mcbtodo_client::desk::place_block(at.naive_utc(), None, chrono_tz::UTC)
    {
        let action = ui.edit(Field::AddAt(block));
        if let Some(input) = &mut ui.composer {
            input.target = Some(interval(block, ui.desk.zone));
        }
        return action;
    }
    if let Some(date) = target.date()
        && date != ui.desk.view.date
    {
        let action = ui.request_day(Some(date), ui.page);
        if matches!(action, Action::Send(_)) {
            ui.mouse.follow = Some(target);
        }
        return action;
    }
    if let Target::Project(_, id) = target {
        analytics::project(ui, id);
    } else if let Some(id) = target.id() {
        select(ui, id);
        segments::remember(ui, id, target.block());
        if !matches!(target, Target::List(_))
            && ui.focus() == Some(id)
            && (!ui.wide.get() || ui.hide_details)
        {
            ui.inspect = true;
        }
    } else {
        analytics::open(ui, false);
    }
    Action::Draw
}

fn immediate(ui: &Ui, g: &Gesture, target: Target, p: &Placement) -> bool {
    // Only a normal drop onto the same time we previewed can write.
    // Resizing, new work on a day without a clock, and timing risks
    // all get the review form. Parallel work and hours are advisory.
    g.moved
        && !g.shift
        && g.hover.is_some_and(|(_, t)| t == target)
        && (p.old.is_some() || target.instant().is_some())
        && p.row(&ui.desk)
            .is_ok_and(|row| p.risks(free::Occupancy::of(ui), row).is_empty())
}
const STALE: &str = "日程或窗口已变化，请重新拖动";

pub(in crate::tui::desk) fn mouse(ui: &mut Ui, event: MouseEvent) -> Action {
    use MouseButton::{Left, Right};
    if ui.mouse.analytics.active() {
        return analytics::mouse(ui, event);
    }
    use MouseEventKind::*;
    if matches!(event.kind, Down(Right)) {
        ui.mouse.gesture = None;
        ui.error = None;
        return Action::Draw;
    }
    if let Some(gesture) = &ui.mouse.gesture {
        if !gesture.current(ui) {
            ui.mouse.gesture = None;
            ui.error = Some(STALE.into());
            return Action::Draw;
        }
        if gesture.proposal.is_some() {
            return Action::Draw;
        }
    }
    let pos = Position::new(event.column, event.row);
    let hit = ui.mouse.map.borrow().at(pos);
    match event.kind {
        Down(Left) => {
            ui.mouse.gesture = None;
            let Some((_, source)) = hit else {
                return Action::Draw;
            };
            let Some(stamp) = ui
                .mouse
                .map
                .borrow()
                .stamp
                .clone()
                .filter(|s| s.current(ui))
            else {
                return Action::Draw;
            };
            if let Target::List(id) = source
                && matches!(event.modifiers, KeyModifiers::SHIFT | KeyModifiers::CONTROL)
                && let Some(index) = ui
                    .items
                    .iter()
                    .position(|&i| ui.desk.view.rows[i].item.id == id)
            {
                if event.modifiers == KeyModifiers::SHIFT {
                    return batch::extend(ui, index);
                }
                select(ui, id);
                return batch::key(ui, KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE))
                    .unwrap_or(Action::Draw);
            }
            if !event.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
                return Action::Draw;
            }
            ui.prefix = false;
            ui.error = None;
            ui.mouse.gesture = Some(Gesture {
                stamp,
                origin: Some(pos),
                source,
                shift: event.modifiers.contains(KeyModifiers::SHIFT)
                    || matches!(source, Target::End(..)),
                moved: false,
                hover: None,
                proposal: None,
                shown: Cell::new(false),
            });
        }
        Drag(Left) => {
            if let Some(g) = &mut ui.mouse.gesture {
                g.moved |= g.origin != Some(pos);
                g.hover = hit;
            }
            if ui.page == Page::Week && hit.is_some_and(|(_, t)| t.instant().is_some()) {
                let edge = {
                    let map = ui.mouse.map.borrow();
                    let rows = map
                        .cells
                        .iter()
                        .filter(|(_, t)| t.instant().is_some())
                        .map(|(cell, _)| cell.y);
                    if rows.clone().min() == Some(pos.y) {
                        Some(false)
                    } else if rows.max() == Some(pos.y) {
                        Some(true)
                    } else {
                        None
                    }
                };
                if let Some(later) = edge {
                    scroll_drag(ui, later);
                }
            }
        }
        Up(Left) => {
            let Some(mut g) = ui.mouse.gesture.take() else {
                return Action::Draw;
            };
            let Some((_, target)) = hit else {
                return Action::Draw;
            };
            if !ui.batch.ids.is_empty()
                && (g.moved || g.shift || matches!(target, Target::Slot(_, _, None)))
            {
                ui.error = Some("多选中请按 m 整体改期或 Enter 连续排期，Esc 取消多选".into());
                return Action::Draw;
            }
            let source = if !g.moved {
                if target != g.source {
                    return Action::Draw;
                }
                if !g.shift || target.id().is_some() {
                    return click(ui, target);
                }
                let Some(id) = ui.focus() else {
                    ui.error = Some("先在底部选中待安排的工作".into());
                    return Action::Draw;
                };
                Target::List(id)
            } else {
                g.source
            };
            match Placement::propose(ui, source, target, g.shift && g.moved) {
                Ok(p) if p.old == Some(p.block) => {}
                Ok(p) if immediate(ui, &g, target, &p) => {
                    return Action::Send(Submission::Placement(Box::new(p)));
                }
                Ok(p) => {
                    g.proposal = Some(p);
                    ui.mouse.gesture = Some(g);
                }
                Err(e) => ui.error = Some(e.to_string()),
            }
        }
        ScrollDown | ScrollUp if ui.page == Page::Week && ui.mouse.gesture.is_some() => {
            scroll_drag(ui, event.kind == ScrollDown);
        }
        ScrollDown | ScrollUp
            if !ui.mouse.active()
                && ui.page == Page::Week
                && event.modifiers.is_empty()
                && ui
                    .mouse
                    .map
                    .borrow()
                    .stamp
                    .as_ref()
                    .is_some_and(|stamp| stamp.current(ui) && stamp.grid.contains(pos))
                && !matches!(
                    hit,
                    Some((
                        _,
                        Target::Date(_) | Target::Card(..) | Target::Project(..) | Target::People
                    ))
                ) =>
        {
            ui.mouse.scroll(event.kind == ScrollDown);
        }
        ScrollDown | ScrollUp if hit.is_some() && !ui.mouse.active() => {
            let down = event.kind == ScrollDown;
            let code = match (hit, down) {
                (Some((_, Target::List(_))), true) => KeyCode::Down,
                (Some((_, Target::List(_))), false) => KeyCode::Up,
                (_, true) => KeyCode::PageDown,
                (_, false) => KeyCode::PageUp,
            };
            ui.prefix = false;
            return ui.route(KeyEvent::new(code, KeyModifiers::NONE));
        }
        _ => {}
    }
    Action::Draw
}

fn scroll_drag(ui: &mut Ui, later: bool) {
    if !ui
        .mouse
        .gesture
        .as_ref()
        .is_some_and(|g| g.moved && g.source.id().is_some())
    {
        return;
    }
    let before = ui.mouse.timeline.get();
    ui.mouse.scroll(later);
    if before.map(|v| v.minute(0)) != ui.mouse.timeline.get().map(|v| v.minute(0))
        && let Some(g) = &mut ui.mouse.gesture
    {
        // The old coordinate no longer describes the picked appointment.
        // Keep its original UUID and instant. Require a new preview before
        // allowing another immediate drop on the freshly painted grid.
        g.origin = None;
        g.hover = None;
    }
}

pub(in crate::tui::desk) fn key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    let Some(mut g) = ui.mouse.gesture.take() else {
        if !ui.inspect
            && !ui.mouse.analytics.active()
            && !ui.prefix
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            if key.code == Char('P') && key.kind == KeyEventKind::Press {
                ui.open(Page::Items);
                ui.item_filter = Filter::Unscheduled;
                ui.sort = Sort::Due;
                ui.query.clear();
                ui.item_index = 0;
                ui.rebuild(ui.focus());
                return Some(Action::Draw);
            }
            if ui.page == Page::Today && key.code == Char('w') && key.kind == KeyEventKind::Press {
                return Some(show_day(ui, ui.desk.view.date));
            }
            if ui.page.calendar()
                && let Some(action) = batch::key(ui, key)
            {
                return Some(action);
            }
        }
        if ui.page == Page::Week
            && !ui.inspect
            && !ui.mouse.analytics.active()
            && key.modifiers.is_empty()
            && matches!(key.code, Char('[' | ']'))
        {
            ui.mouse.scroll(key.code == Char(']'));
            return Some(Action::Draw);
        }
        return analytics::key(ui, key);
    };
    if key.code == Esc {
        ui.error = None;
        return Some(Action::Draw);
    }
    if !g.current(ui) || ui.offline.is_some() {
        ui.error = Some(STALE.into());
        return Some(Action::Draw);
    }
    if let Some(p) = &mut g.proposal {
        let change = match key.code {
            Enter
                if key.kind == KeyEventKind::Press && key.modifiers.is_empty() && g.shown.get() =>
            {
                if let Err(e) = p.row(&ui.desk) {
                    ui.error = Some(e.to_string());
                    return Some(Action::Draw);
                }
                if Some(p.block) == p.old {
                    return Some(Action::Draw);
                }
                return Some(Action::Send(Submission::Placement(Box::new(
                    g.proposal.take().unwrap(),
                ))));
            }
            Up => Some((-15, false)),
            Down => Some((15, false)),
            Left | Char('-') => Some((-15, true)),
            Right | Char('+') => Some((15, true)),
            _ => None,
        };
        if let Some((minutes, duration)) = change {
            g.shown.set(false);
            ui.error = p.adjust(minutes, duration).err().map(|e| e.to_string());
        }
    }
    ui.mouse.gesture = Some(g);
    Some(Action::Draw)
}

pub(super) fn interval(block: TimeBlock, zone: Tz) -> String {
    let label = |at: DateTime<Utc>| {
        let t = at.with_timezone(&zone);
        if t.second() != 0 || t.nanosecond() != 0 {
            t.to_rfc3339()
        } else {
            format!("{} {}", t.format("%F"), clock(at, zone))
        }
    };
    format!("{} → {}", label(block.start), label(block.end))
}

pub(in crate::tui::desk) fn hint(ui: &Ui) -> Option<String> {
    if !ui.batch.ids.is_empty() && !ui.mouse.analytics.active() {
        return Some(format!(
            "多选 {} 项 · 空格增减 · m 整体改期 · Enter 连续排期 · Esc 取消",
            ui.batch.ids.len()
        ));
    }
    let Some(g) = ui.mouse.gesture.as_ref() else {
        return analytics::hint(ui);
    };
    if !g.current(ui) {
        return Some(STALE.into());
    }
    if g.proposal.is_some() {
        return Some("Enter 确认 · Esc 取消 · ↑↓ 移动 15 分 · ←→ 调整时长".into());
    }
    if let Some((_, target)) = g.hover {
        return Some(match Placement::propose(ui, g.source, target, g.shift) {
            Ok(p) => {
                let mut notes = p.row(&ui.desk).map(|r| p.notes(ui, r)).unwrap_or_default();
                if !ui.mouse.settings.hours().contains(p.block, ui.desk.zone) {
                    notes.push("超出偏好时段");
                }
                notes.push(if immediate(ui, g, target, &p) {
                    "松开保存"
                } else {
                    "松开复核"
                });
                format!(
                    "{} · {} · Esc 取消",
                    interval(p.block, ui.desk.zone),
                    notes.join(" · ")
                )
            }
            Err(e) => e.to_string(),
        });
    }
    Some("单击选中 · 拖动安排 · 拖 ↕ 或 Shift+拖动调整时长 · Esc 取消".into())
}

fn review(frame: &mut Frame<'_>, area: Rect, ui: &Ui, request: &Placement, theme: Theme) -> bool {
    let Ok(row) = request.row(&ui.desk) else {
        return false;
    };
    let width = area.width.min(68);
    let text_width = usize::from(width.saturating_sub(4)).max(1);
    let mut lines = vec![];
    let mut add = |text: &str, style| {
        lines.extend(wrapped_lines(text, text_width).map(|line| Line::styled(line, style)));
    };
    let action = match request.old {
        Some(old) if old.start == request.block.start => "调整时长",
        Some(_) => "移动时段",
        None => "安排时间",
    };
    add(
        &format!("{action} · {}", escaped(&row.item.title)),
        theme.title(),
    );
    if let Some(old) = request.old {
        add(
            &format!("原 {}", interval(old, ui.desk.zone)),
            theme.muted(),
        );
    }
    add(
        &format!("新 {}", interval(request.block, ui.desk.zone)),
        theme.accent(),
    );
    let mut notes = request.notes(ui, row);
    if !ui
        .mouse
        .settings
        .hours()
        .contains(request.block, ui.desk.zone)
    {
        notes.push("偏好时段外");
    }
    if !notes.is_empty() {
        add(&notes.join(" · "), theme.warning());
    }
    add("Enter 确认 · Esc 取消", theme.secondary());
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    if width < 24 || height > area.height {
        frame.render_widget(
            Span::styled(" 复核内容放不下 · Esc 取消后放大窗口", theme.warning()),
            area,
        );
        return false;
    }
    let popup = area.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, popup);
    let border = theme
        .focused_panel(" 日程复核 ")
        .style(Style::new().bg(theme.surface));
    let mut body = border.inner(popup);
    frame.render_widget(border, popup);
    body.x += 1;
    body.width -= 2;
    for (area, line) in body.rows().zip(lines) {
        frame.render_widget(line, area);
    }
    true
}

#[cfg(test)]
mod tests;
