//! The date list and the grids share the same projection. A deadline is
//! civil, while an appointment occupies a half-open interval of instants.
use super::{Desk, Id, Page, Row, Theme, Ui};
use crate::tui::daily::escaped;
use chrono::{DateTime, Datelike, Days, LocalResult, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    WorkItemStatus,
    time::{DateSpan, date_window},
    workspace::{Project, Scope, TimeBlock},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders},
};
use std::collections::HashSet;

mod analytics;
mod free;
mod mouse;
mod placement;
pub(super) mod segments;
mod settings;
mod week;

pub(super) use analytics::{Members, filter_items, receive};
pub(super) use free::{free_hint, free_key, schedule, schedule_trial, shift_input};
use mouse::Target;
pub(super) use mouse::{Mouse, created_slot, day_reply, hint, key, list, mouse, offer_created};
pub(super) use placement::Placement;
pub(super) use settings::{reload, setting_draw, setting_input, setting_open, settings};

const WEEKDAYS: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

pub(super) fn visible(row: &Row) -> bool {
    !row.item.inbox && (row.item.status.is_active() || row.item.status == WorkItemStatus::Completed)
}

struct Entry<'a> {
    date: NaiveDate,
    index: usize,
    row: &'a Row,
    due: bool,
    // Bind the painted card to its full interval, including carry-over days.
    original: Option<TimeBlock>,
    // UTC endpoints clipped to this local day, even on a repeated hour.
    slot: Option<TimeBlock>,
}

struct Day<'a> {
    date: NaiveDate,
    bounds: Option<(DateTime<Utc>, DateTime<Utc>)>,
    entries: Vec<Entry<'a>>,
    projects: Vec<(Id, &'a str, bool)>,
}

impl<'a> Day<'a> {
    fn new(date: NaiveDate, zone: Tz) -> Self {
        Self {
            date,
            bounds: DateSpan::new(date, date)
                .ok()
                .and_then(|span| date_window(span, zone)),
            entries: Vec::new(),
            projects: Vec::new(),
        }
    }

    fn clip(&self, block: TimeBlock) -> Option<TimeBlock> {
        let (from, to) = self.bounds?;
        let start = block.start.max(from);
        let end = block.end.min(to);
        (start < end).then_some(TimeBlock { start, end })
    }
}

// Project dates provide context only. They neither consume a time slot nor
// change the item indices that receive edits in the selected-day list.
fn projects(desk: &Desk) -> impl Iterator<Item = (&Scope, Project)> {
    let homes: HashSet<_> = desk
        .view
        .rows
        .iter()
        .filter(|row| visible(row))
        .map(|row| row.item.home)
        .collect();
    desk.scopes
        .iter()
        .filter(move |s| s.id == desk.scope || s.home == Some(desk.scope) || homes.contains(&s.id))
        .filter_map(|s| Some((s, s.project?)))
}

fn annotate_projects<'a>(desk: &'a Desk, days: &mut [Day<'a>]) {
    if desk.scopes.iter().all(|scope| scope.project.is_none()) {
        return;
    }
    for (scope, project) in projects(desk) {
        for day in days.iter_mut().filter(|d| project.on(d.date)) {
            day.projects
                .push((scope.id, &scope.name, project.due == Some(day.date)));
        }
    }
}

fn days(desk: &Desk, first: NaiveDate, count: u64) -> Vec<Day<'_>> {
    let mut days: Vec<_> = (0..count)
        .filter_map(|i| first.checked_add_days(Days::new(i)))
        .map(|date| Day::new(date, desk.zone))
        .collect();
    for (index, row) in desk
        .view
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| visible(r))
    {
        // Keep one card per interval, but only one deadline per work item.
        // A block ending exactly at midnight never belongs to the next day.
        let offset = |date: NaiveDate| (date - first).num_days();
        let mut due = row.item.due;
        for original in row.item.blocks() {
            let start = offset(original.start.with_timezone(&desk.zone).date_naive()).max(0);
            let last = (original.end - chrono::TimeDelta::nanoseconds(1))
                .with_timezone(&desk.zone)
                .date_naive();
            for i in start..=offset(last).min(count as i64 - 1) {
                let Some(day) = days.get_mut(i as usize) else {
                    continue;
                };
                let Some(slot) = day.clip(original) else {
                    continue;
                };
                day.entries.push(Entry {
                    date: day.date,
                    index,
                    row,
                    due: due.take_if(|d| *d == day.date).is_some(),
                    original: Some(original),
                    slot: Some(slot),
                });
            }
        }
        if let Some(day) = due.and_then(|d| days.get_mut(offset(d) as usize)) {
            day.entries.push(Entry {
                date: day.date,
                index,
                row,
                due: true,
                original: None,
                slot: None,
            });
        }
    }
    for day in &mut days {
        day.entries.sort_by_key(|e| {
            (
                e.slot.is_none(),
                e.slot.map(|s| (s.start, s.end)),
                e.row.item.id,
            )
        });
    }
    days
}

pub(super) fn day_indices(desk: &Desk) -> Vec<usize> {
    let mut seen = HashSet::new();
    days(desk, desk.view.date, 1)
        .into_iter()
        .flat_map(|day| day.entries)
        .map(|e| e.index)
        .filter(|index| seen.insert(*index))
        .collect()
}

pub(super) fn scheduled_today(desk: &Desk, row: &Row) -> bool {
    row.item
        .blocks_on(desk.view.date, desk.zone)
        .next()
        .is_some()
}

struct Grid<'a> {
    mouse: &'a Mouse,
    desk: &'a Desk,
    selected_ids: &'a [Id],
    editable: bool,
    selected: NaiveDate,
    focus: Option<Id>,
    selected_block: Option<TimeBlock>,
    zone: Tz,
    theme: Theme,
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    ui.mouse.begin(ui, frame.area(), area);
    if ui.page != Page::Week || area.width < 62 || area.height < 6 {
        ui.mouse.timeline.set(None);
    }
    if area.is_empty() {
        return;
    }
    let selected = ui.desk.view.date;
    let month = ui.page == Page::Month;
    let anchor = if month {
        selected.with_day(1).unwrap()
    } else {
        selected
    };
    let first = anchor
        .checked_sub_days(Days::new(anchor.weekday().num_days_from_monday().into()))
        .unwrap_or(anchor);
    let mut days = days(&ui.desk, first, if month { 42 } else { 7 });
    analytics::filter_days(ui, &mut days);
    annotate_projects(&ui.desk, &mut days);
    let grid = Grid {
        mouse: &ui.mouse,
        desk: &ui.desk,
        selected_ids: &ui.batch.ids,
        editable: ui.offline.is_none() && segments::can_schedule(&ui.desk) && !ui.desk.confirm,
        selected,
        focus: ui.focus(),
        selected_block: ui.row().and_then(|row| segments::selected(ui, row)),
        zone: ui.desk.zone,
        theme,
    };
    if month && area.width >= 35 && area.height >= 7 {
        grid.month(frame, area, &days);
    } else if !month && area.width >= 62 && area.height >= 6 {
        grid.week(frame, area, &days);
    } else {
        grid.compact(frame, area, &days);
    }
    ui.mouse.overlay(frame, ui, area, theme);
    analytics::draw(frame, area, ui, theme);
}

fn columns(area: Rect) -> [Rect; 7] {
    Layout::horizontal([Constraint::Ratio(1, 7); 7]).areas(area)
}

impl Grid<'_> {
    fn project(&self, frame: &mut Frame<'_>, area: Rect, day: &Day<'_>) {
        let Some(&(id, name, due)) = day.projects.iter().max_by_key(|(_, _, due)| *due) else {
            return;
        };
        self.mouse.register(area, Target::Project(day.date, id));
        let marker = if due { "◇截止 " } else { "◇ " };
        let count = if day.projects.len() > 1 {
            format!("+{} ", day.projects.len() - 1)
        } else {
            String::new()
        };
        let style = if due {
            self.theme.warning()
        } else {
            self.theme.accent()
        };
        frame.render_widget(
            Span::styled(format!("{marker}{count}{}", escaped(name)), style),
            area,
        );
    }

    fn date_style(&self, date: NaiveDate) -> Style {
        if date == self.selected {
            self.theme.selected()
        } else if date.month() != self.selected.month() {
            self.theme.muted()
        } else {
            self.theme.title()
        }
    }

    fn compact(&self, frame: &mut Frame<'_>, area: Rect, days: &[Day<'_>]) {
        let count = usize::from(area.height);
        let center = days
            .iter()
            .position(|d| d.date == self.selected)
            .unwrap_or(0);
        let start = center
            .saturating_sub(count / 2)
            .min(days.len().saturating_sub(count));
        for (line, day) in area.rows().zip(&days[start..]) {
            self.mouse.register(line, Target::Date(day.date));
            let marker = if self.selected == day.date {
                "›"
            } else {
                " "
            };
            let label = format!(
                "{marker}{} {} ",
                day.date.format("%m/%d"),
                WEEKDAYS[day.date.weekday().num_days_from_monday() as usize]
            );
            let width = Span::raw(&label).width() as u16;
            frame.render_widget(Span::styled(label, self.date_style(day.date)), line);
            if width < line.width {
                let rest = Rect::new(line.x + width, line.y, line.width - width, 1);
                if day.entries.is_empty() {
                    self.project(frame, rest, day);
                } else {
                    self.preview(frame, rest, day.entries.iter());
                }
            }
        }
    }

    // The folded preview never hides a selected title behind a count.
    fn preview<'a>(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        entries: impl Iterator<Item = &'a Entry<'a>>,
    ) {
        let mut shown = None;
        let mut count = 0;
        for entry in entries {
            count += 1;
            if shown.is_none()
                || Some(entry.row.item.id) == self.focus
                    && shown.is_none_or(|old: &Entry<'_>| {
                        Some(old.row.item.id) != self.focus || entry.original == self.selected_block
                    })
            {
                shown = Some(entry);
            }
        }
        if let Some(entry) = shown {
            self.card(frame, area, entry, count - 1);
        }
    }

    // Desktop uses a narrow, stable ownership mark. Keep focus, due and
    // completion styles independent, and preserve the user's ANSI palette.
    fn owner_mark(&self, frame: &mut Frame<'_>, cell: Rect, entry: &Entry<'_>) {
        use ratatui::style::Color;
        let item = &entry.row.item;
        let Color::Rgb(r, _, _) = self.theme.background else {
            return;
        };
        if cell.is_empty()
            || Some(item.id) == self.focus
            || self.selected_ids.contains(&item.id)
            || entry.due
            || !item.status.is_active()
        {
            return;
        }
        let tone = match self.desk.scopes.iter().find(|s| s.id == item.home) {
            Some(s) if s.home.is_none() => 0,
            Some(_) => {
                1 + item
                    .home
                    .as_bytes()
                    .iter()
                    .fold(0usize, |n, &b| (n * 31 + usize::from(b)) % 4)
            }
            None if item.home == self.desk.view.cursor.root => 0,
            None => 4,
        };
        let colors = if r > 128 {
            [0x7180aa, 0x385c85, 0x6a4da0, 0x21605d, 0x758098]
        } else {
            [0x8191ba, 0xa2caff, 0xcdb9ff, 0x86d6cb, 0x8795b3]
        };
        let [_, r, g, b] = u32::to_be_bytes(colors[tone]);
        frame.buffer_mut().set_style(
            Rect { width: 1, ..cell },
            Style::new().fg(Color::Rgb(r, g, b)),
        );
    }

    fn card_label(&self, entry: &Entry<'_>) -> (&'static str, Style) {
        let item = &entry.row.item;
        if self.selected_ids.contains(&item.id) {
            (
                "▣",
                if Some(item.id) == self.focus {
                    self.theme.selected()
                } else {
                    self.theme.accent()
                },
            )
        } else if Some(item.id) == self.focus {
            ("›", self.theme.selected())
        } else if item.status == WorkItemStatus::Completed {
            ("✓", self.theme.muted())
        } else if entry.due {
            ("!", self.theme.warning())
        } else {
            ("▏", self.theme.secondary())
        }
    }

    fn card(&self, frame: &mut Frame<'_>, area: Rect, entry: &Entry<'_>, folded: usize) {
        let item = &entry.row.item;
        let (marker, style) = self.card_label(entry);
        // Keep one column of air between adjacent dates when columns are wide.
        let mut title = area;
        title.width -= u16::from(area.width >= 10);
        if folded > 0 {
            let more = format!("+{folded}");
            let width = more.len() as u16;
            if width + 3 <= title.width {
                title.width -= width;
                frame.render_widget(
                    Span::styled(more, self.theme.accent()),
                    Rect::new(title.right(), area.y, width, 1),
                );
            }
        }
        let style = if Some(item.id) == self.focus {
            style
        } else {
            style.bg(self.theme.surface)
        };
        self.mouse
            .register(title, Target::Card(entry.date, item.id, entry.original));
        frame.buffer_mut().set_style(title, style);
        frame.render_widget(
            Span::raw(format!("{marker}{}", escaped(&item.title))),
            title,
        );
        self.owner_mark(frame, title, entry);
    }

    fn month(&self, frame: &mut Frame<'_>, area: Rect, days: &[Day<'_>]) {
        let [head, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
        for (cell, name) in columns(head).into_iter().zip(WEEKDAYS) {
            frame.render_widget(Line::styled(name, self.theme.secondary()).centered(), cell);
        }
        let weeks: [Rect; 6] = Layout::vertical([Constraint::Ratio(1, 6); 6]).areas(body);
        for (week, days) in weeks.into_iter().zip(days.chunks(7)) {
            for (cell, day) in columns(week).into_iter().zip(days) {
                let cell = if cell.width >= 9 {
                    let border = Block::new()
                        .borders(Borders::LEFT)
                        .border_style(Style::new().fg(self.theme.border));
                    let inner = border.inner(cell);
                    frame.render_widget(border, cell);
                    inner
                } else {
                    cell
                };
                self.mouse.register(cell, Target::Date(day.date));
                let mut lines = cell.rows();
                let Some(date) = lines.next() else { continue };
                let count = day.entries.len();
                let due = day.entries.iter().any(|e| e.due);
                let marker = if self.selected == day.date {
                    "›"
                } else {
                    " "
                };
                let flag = if due {
                    "!"
                } else if count > 0 {
                    "·"
                } else {
                    " "
                };
                let mut label = format!("{marker}{:02}{flag}", day.date.day());
                if count > 0 && cell.width >= 7 {
                    label.push_str(&format!(" {count}"));
                }
                if !day.projects.is_empty() {
                    label.push('◇');
                }
                frame.render_widget(Span::styled(label, self.date_style(day.date)), date);
                let mut slots = usize::from(cell.height - 1);
                if !day.projects.is_empty()
                    && slots > usize::from(count > 0)
                    && let Some(line) = lines.next()
                {
                    self.project(frame, line, day);
                    slots -= 1;
                }
                let mut entries = day.entries.iter();
                for (i, line) in lines.enumerate() {
                    if i + 1 == slots {
                        self.preview(frame, line, entries);
                        break;
                    }
                    let Some(entry) = entries.next() else { break };
                    self.card(frame, line, entry, 0);
                }
            }
        }
    }
}

// Project from elapsed minutes so a repeated 01:30 occupies two different
// positions. On a short or long day the column shows its local clock.
fn minutes(origin: DateTime<Utc>, slot: TimeBlock) -> (u16, u16) {
    let start = (slot.start - origin).num_minutes() as u16;
    let end = (slot.end - origin - chrono::TimeDelta::nanoseconds(1)).num_minutes() as u16;
    (start, end)
}

fn clock(instant: DateTime<Utc>, zone: Tz) -> String {
    let local = instant.with_timezone(&zone);
    let suffix = match zone.from_local_datetime(&local.naive_local()) {
        LocalResult::Ambiguous(first, _) if local == first => "¹",
        LocalResult::Ambiguous(..) => "²",
        _ => "",
    };
    format!("{}{suffix}", local.format("%R"))
}

// Prefer a full working day, widening the scale only when an appointment
// falls outside the window. The last occupied minute is inclusive.
fn scale(days: &[Day<'_>], height: u16) -> (u16, u16) {
    let mut first = 8 * 60;
    let mut last = 19 * 60 - 1;
    let mut length = 1440u16;
    for day in days {
        let Some((origin, end)) = day.bounds else {
            continue;
        };
        length = length.max((end - origin).num_minutes() as u16);
        for slot in day.entries.iter().filter_map(|entry| entry.slot) {
            let (start, end) = minutes(origin, slot);
            first = first.min(start);
            last = last.max(end);
        }
    }
    let step = [15, 30, 60, 120, 180, 240, 360, 480, 720, 1440]
        .into_iter()
        .find(|&size| last / size - first / size < height)
        .unwrap_or(length);
    let spare = height - (last / step - first / step + 1);
    let start = (first / step)
        .saturating_sub(spare / 2)
        .min(length.div_ceil(step).saturating_sub(height));
    (start * step, step)
}

impl Grid<'_> {
    fn week(&self, frame: &mut Frame<'_>, area: Rect, days: &[Day<'_>]) {
        let due = days.iter().any(|day| day.entries.iter().any(|e| e.due));
        let projects = days.iter().any(|d| !d.projects.is_empty());
        let [axis, grid] =
            Layout::horizontal([Constraint::Length(6), Constraint::Min(1)]).areas(area);
        let rows = 1 + u16::from(due) + u16::from(projects);
        let timeline = self.timeline(days, area.height - rows);
        let heading = Rect::new(axis.x, axis.y, axis.width, 1);
        self.mouse.register(heading, Target::People);
        frame.render_widget(Span::styled("时间 ▾", self.theme.accent()), heading);
        if due {
            frame.render_widget(
                Span::styled(" 截止", self.theme.warning()),
                Rect::new(axis.x, axis.y + 1, axis.width, 1),
            );
        }
        if projects {
            frame.render_widget(
                Span::styled(" 项目", self.theme.accent()),
                Rect::new(axis.x, axis.y + rows - 1, axis.width, 1),
            );
        }
        for (i, line) in axis
            .rows()
            .skip(rows.into())
            .take(usize::from(timeline.height))
            .enumerate()
        {
            let minute = timeline.minute(i);
            if minute >= 1440 {
                break;
            }
            let label = format!("{:02}:{:02}", minute / 60, minute % 60);
            frame.render_widget(Span::styled(label, self.theme.muted()), line);
        }
        for (i, (col, day)) in columns(grid).into_iter().zip(days).enumerate() {
            let mut lines = col.rows();
            let header = lines.next().unwrap();
            self.mouse.register(header, Target::Date(day.date));
            let label = format!("{} {:02}", WEEKDAYS[i], day.date.day());
            frame.render_widget(
                Line::styled(label, self.date_style(day.date)).centered(),
                header,
            );
            if due {
                self.preview(
                    frame,
                    lines.next().unwrap(),
                    day.entries.iter().filter(|e| e.due),
                );
            }
            if projects {
                self.project(frame, lines.next().unwrap(), day);
            }
            self.appointments(frame, day, lines, timeline);
        }
    }
}

#[cfg(test)]
mod tests;
