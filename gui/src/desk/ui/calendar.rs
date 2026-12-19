//! One calendar projection over the selected Scope. The grid uses civil
//! hours, but duration and day membership are computed on absolute instants.
use super::*;
use chrome::{control, minutes};
use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use gpui_kit::{AppContext as _, ParentElement as _, Styled as _, point, relative};
use mcbtodo_domain::{
    time::{DateSpan, date_window},
    workspace::{Cursor, Scope},
};
use navigation::{CalendarDetails, scheduled};

const CHOSEN: u32 = 0x252e46;
const HOUR: f32 = 44.;

fn monday(date: NaiveDate) -> NaiveDate {
    date - TimeDelta::days(date.weekday().num_days_from_monday().into())
}

fn month_bounds(date: NaiveDate) -> (NaiveDate, usize) {
    let first = date.with_day(1).unwrap();
    let start = monday(first);
    let next = first + chrono::Months::new(1);
    (start, ((next - start).num_days() as usize).div_ceil(7))
}

fn clipped(block: TimeBlock, date: NaiveDate, zone: Tz) -> Option<TimeBlock> {
    let (a, b) = date_window(DateSpan::new(date, date).ok()?, zone)?;
    let (start, end) = (block.start.max(a), block.end.min(b));
    (start < end).then_some(TimeBlock { start, end })
}

pub(super) fn day_minutes(block: TimeBlock, date: NaiveDate, zone: Tz) -> i64 {
    clipped(block, date, zone).map_or(0, |s| (s.end - s.start).num_minutes())
}

fn clock(instant: DateTime<Utc>, day: NaiveDate, zone: Tz) -> u32 {
    let local = instant.with_timezone(&zone);
    if local.date_naive() > day {
        1440
    } else {
        local.num_seconds_from_midnight() / 60
    }
}

fn hhmm(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

struct Event<'a> {
    row: &'a Row,
    start: u32,
    end: u32,
    lane: usize,
    width: usize,
}

impl Event<'_> {
    // Reserve one line for a very short event. Two tiny appointments must
    // still be selectable even if their rendered labels would overlap.
    fn visual_end(&self) -> u32 {
        self.end.max(self.start + 26).min(1440)
    }
}

fn assign_lanes(events: &mut [Event<'_>]) {
    events.sort_by_key(|e| (e.start, e.end, e.row.item.id));
    // Reclaim full width as soon as the entire overlapping group has ended.
    let mut group = 0;
    let mut through = 0;
    let mut ends = Vec::<u32>::new();
    for i in 0..events.len() {
        if events[i].start >= through {
            for e in &mut events[group..i] {
                e.width = ends.len();
            }
            group = i;
            ends.clear();
        }
        let e = &mut events[i];
        let end = e.visual_end();
        through = through.max(end);
        e.lane = ends
            .iter()
            .position(|&t| t <= e.start)
            .unwrap_or(ends.len());
        if e.lane == ends.len() {
            ends.push(end);
        } else {
            ends[e.lane] = end;
        }
    }
    for e in &mut events[group..] {
        e.width = ends.len();
    }
}

struct Day<'a> {
    date: NaiveDate,
    events: Vec<Event<'a>>,
    deadlines: Vec<&'a Row>,
    minutes: i64,
}

fn week(desk: &Desk, start: NaiveDate) -> [Day<'_>; 7] {
    let mut days = std::array::from_fn(|i| Day {
        date: start + TimeDelta::days(i as i64),
        events: vec![],
        deadlines: vec![],
        minutes: 0,
    });
    let zone = desk.zone;
    for row in desk.view.rows.iter().filter(|r| !r.item.inbox) {
        if let Some(due) = row.item.due
            && let Some(day) = days.get_mut((due - start).num_days() as usize)
        {
            day.deadlines.push(row);
        }
        let Some(block) = row.item.block else {
            continue;
        };
        let first = (block.start.with_timezone(&zone).date_naive() - start)
            .num_days()
            .max(0);
        let last = (block.end.with_timezone(&zone).date_naive() - start)
            .num_days()
            .min(6);
        for n in first..=last {
            let day = &mut days[n as usize];
            let Some(part) = clipped(block, day.date, zone) else {
                continue;
            };
            let start = clock(part.start, day.date, zone);
            let end = clock(part.end, day.date, zone);
            day.minutes += (part.end - part.start).num_minutes();
            day.events.push(Event {
                row,
                start,
                end,
                lane: 0,
                width: 1,
            });
        }
    }
    for day in &mut days {
        assign_lanes(&mut day.events);
    }
    days
}

fn selected_bg(date: NaiveDate, selected: NaiveDate) -> u32 {
    if date == selected {
        CHOSEN
    } else if date.weekday().num_days_from_monday() >= 5 {
        PANEL
    } else {
        BG
    }
}

fn date_badge(day: NaiveDate, selected: NaiveDate, today: NaiveDate) -> Div {
    let active = day == selected;
    let ink = if active {
        BG
    } else if day == today {
        BLUE
    } else {
        TEXT
    };
    let badge = div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(25.))
        .flex_none()
        .rounded_md()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
        .child(day.day().to_string());
    if active {
        badge.bg(rgb(BLUE))
    } else if day == today {
        badge.border_1().border_color(rgb(BLUE))
    } else if day.month() != selected.month() {
        badge.text_color(rgb(MUTED))
    } else {
        badge
    }
}

fn project_color(index: usize) -> (u32, u32) {
    [
        (BLUE, 0x28334b),
        (0xbb9af7, 0x353149),
        (MINT, 0x293a3d),
        (AMBER, 0x3b3431),
        (SKY, 0x253645),
    ][index % 5]
}

pub(super) fn scope_color(desk: &Desk, id: Id) -> (u32, u32) {
    project_color(desk.scopes.iter().position(|s| s.id == id).unwrap_or(0))
}

/// A project has its own dates, even before it owns any scheduled work.
/// Only use the server's visible directory and current board.
pub(super) fn active_projects(desk: &Desk) -> Vec<&Scope> {
    let mut homes: std::collections::HashSet<_> = desk
        .view
        .rows
        .iter()
        .filter(|r| !r.item.inbox)
        .map(|r| r.item.home)
        .collect();
    homes.insert(desk.scope);
    desk.scopes
        .iter()
        .filter(|s| s.project.is_some() && (homes.contains(&s.id) || s.home == Some(desk.scope)))
        .collect()
}

fn project_deadline(
    s: &Scope,
    date: NaiveDate,
    narrow: bool,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    let id = s.id;
    let label = if narrow {
        "◇ 截止".into()
    } else {
        format!("◇ {} 截止", s.name)
    };
    caption(label)
        .id(format!("project-due-{date}"))
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(cx.listener(move |app, _, w, cx| {
            app.show_calendar_details(CalendarDetails::Project(id), w, cx)
        }))
        .truncate()
        .text_size(px(12.))
        .text_color(rgb(AMBER))
}

fn strip(
    desk: &Desk,
    projects: &[&Scope],
    monday: NaiveDate,
    cap: usize,
    cx: &mut Context<Workbench>,
) -> Option<Div> {
    let sunday = monday + TimeDelta::days(6);
    let mut tracks = column().flex_none().gap_0p5().py_0p5();
    let mut count = 0;
    for project in projects {
        let Some(range) = project.project.and_then(|p| p.active) else {
            continue;
        };
        if range.start() > sunday || range.through() < monday {
            continue;
        }
        let left = (range.start().max(monday) - monday).num_days() as f32;
        let right = (range.through().min(sunday) - monday).num_days() as f32 + 1.;
        let id = project.id;
        let (accent, bg) = scope_color(desk, id);
        let before = if range.start() < monday { "‹  " } else { "" };
        let after = if range.through() > sunday {
            "  ›"
        } else {
            ""
        };
        tracks = tracks.child(
            div().h(px(19.)).relative().w_full().child(
                div()
                    .absolute()
                    .left(relative(left / 7.))
                    .w(relative((right - left) / 7.))
                    .px_0p5()
                    .child(
                        div()
                            .id(format!("bar-{monday}-{id}"))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                            .on_click(cx.listener(move |app, _, w, cx| {
                                app.show_calendar_details(CalendarDetails::Project(id), w, cx)
                            }))
                            .truncate()
                            .h(px(19.))
                            .line_height(px(18.))
                            .px_1()
                            .rounded_sm()
                            .border_l_2()
                            .border_color(rgb(accent))
                            .bg(rgb(bg))
                            .text_size(px(12.))
                            .text_color(rgb(accent))
                            .child(format!("{before}{}{after}", project.name)),
                    ),
            ),
        );
        count += 1;
        if count >= cap {
            break;
        }
    }
    (count > 0).then_some(tracks)
}

#[derive(Clone)]
struct DragBlock {
    view_date: NaiveDate,
    mode: Mode,
    id: Id,
    title: String,
    cursor: Cursor,
    scope: Id,
}

impl Render for DragBlock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(148.))
            .px_2()
            .py_1()
            .rounded_md()
            .shadow_md()
            .bg(rgb(BLUE))
            .text_color(rgb(BG))
            .text_size(px(13.))
            .truncate()
            .child(self.title.clone())
    }
}

impl Workbench {
    pub(super) fn show_calendar_details(
        &mut self,
        details: CalendarDetails,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if self.form.is_some() || self.sending {
            return;
        }
        self.remember();
        self.nav.calendar_details = details;
        self.nav.hide_details = false;
        self.nav.compact_details = w.viewport_size().width < px(780.);
        cx.notify();
    }

    fn show_date(&mut self, date: NaiveDate, w: &mut Window, cx: &mut Context<Self>) {
        self.show_calendar_details(CalendarDetails::Date, w, cx);
        if self.shown.view.date != date {
            self.set_date(date, w, cx);
        }
    }

    pub(super) fn calendar_inspector(&self, width: f32, cx: &mut Context<Self>) -> Option<Div> {
        if !matches!(self.nav.mode, Mode::Week | Mode::Month)
            && !(self.nav.mode == Mode::Day
                && matches!(self.nav.calendar_details, CalendarDetails::Project(_)))
        {
            return None;
        }
        let desk = &self.shown;
        let date = desk.view.date;
        let projects = active_projects(desk);
        let project = match self.nav.calendar_details {
            CalendarDetails::Work => return None,
            CalendarDetails::Date => None,
            CalendarDetails::Project(id) => projects.iter().copied().find(|s| s.id == id),
        };
        let mut rows: Vec<_> = desk
            .view
            .rows
            .iter()
            .filter(|r| {
                !r.item.inbox
                    && project.map_or_else(
                        || scheduled(r, desk) || r.item.due == Some(date),
                        |p| r.item.home == p.id,
                    )
            })
            .collect();
        rows.sort_by_key(|r| {
            (
                r.item.block.is_none(),
                r.item.block.map(|b| b.start),
                r.item.due,
                r.item.id,
            )
        });
        let mut content = column()
            .id("calendar-inspector")
            .flex_1()
            .overflow_y_scroll()
            .p_4()
            .gap_1();
        if let Some(s) = project {
            content = content
                .child(title(s.name.clone()))
                .child(caption(scope_caption(desk, s.id)));
            if let Some(span) = s.project.and_then(|p| p.active) {
                content = content.child(caption(format!(
                    "活动期   {} 至 {}",
                    span.start(),
                    span.through()
                )));
            }
            if let Some(due) = s.project.and_then(|p| p.due) {
                content = content.child(caption(format!("◇ {due} 截止")).text_color(rgb(AMBER)));
            }
            content = content
                .child(caption(format!("当前范围的相关工作 · {} 项", rows.len())).mt_3())
                .child(
                    control("back-agenda")
                        .child(icon(Icon::Left, BLUE))
                        .child("当日安排")
                        .on_click(cx.listener(|app, _, w, cx| {
                            let panel = if app.nav.mode == Mode::Day {
                                CalendarDetails::Work
                            } else {
                                CalendarDetails::Date
                            };
                            app.show_calendar_details(panel, w, cx)
                        })),
                );
        } else {
            let total = rows
                .iter()
                .filter_map(|r| r.item.block)
                .map(|b| day_minutes(b, date, desk.zone))
                .sum();
            content = content
                .child(title(format!(
                    "{} 月 {} 日   周{}",
                    date.month(),
                    date.day(),
                    WEEK[date.weekday().num_days_from_monday() as usize]
                )))
                .child(caption(format!(
                    "{} 项    ·    已安排 {}",
                    rows.len(),
                    minutes(total)
                )))
                .child(
                    row().child(
                        control("open-day")
                            .bg(rgb(CARD))
                            .child(icon(Icon::Calendar, BLUE))
                            .child("打开日程")
                            .on_click(cx.listener(move |app, _, w, cx| app.go_day(date, w, cx))),
                    ),
                );
        }
        content = content.child(div().h(px(1.)).flex_none().bg(rgb(BORDER)).my_2());
        if rows.is_empty() {
            content = content.child(caption("暂无工作项"));
        }
        for r in rows {
            let id = r.item.id;
            let (status, _) = inspect::status(r);
            let when = match r.item.block {
                Some(b) if project.is_some() => format!(
                    "{}  {}",
                    b.start.with_timezone(&desk.zone).format("%m-%d"),
                    agenda::time_label(desk, b)
                ),
                Some(b) if scheduled(r, desk) => agenda::time_label(desk, b),
                _ if r.item.due == Some(date) => "当日截止".into(),
                _ => "未排期".into(),
            };
            let color = scope_color(desk, r.item.home).0;
            let target = if project.is_some() {
                r.item
                    .block
                    .map(|b| b.start.with_timezone(&desk.zone).date_naive())
                    .or(r.item.due)
                    .unwrap_or(date)
            } else {
                date
            };
            let mut line = column()
                .id(format!("day-row-{id}"))
                .flex_none()
                .px_2()
                .py_1()
                .rounded_sm()
                .border_l_2()
                .border_color(rgb(color))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .on_click(cx.listener(move |app, _, w, cx| app.pick_event(id, target, w, cx)))
                .child(div().truncate().child(r.item.title.clone()))
                .child(caption(format!("{when}    ·    {status}")).truncate());
            if desk.focus == Some(id) {
                line = line.bg(rgb(SELECT));
            }
            content = content.child(line);
        }
        if project.is_none() {
            for s in projects
                .iter()
                .filter(|s| s.project.is_some_and(|p| p.on(date)))
            {
                let id = s.id;
                content = content.child(
                    control(format!("today-plan-{id}"))
                        .child(icon(Icon::Calendar, scope_color(desk, id).0))
                        .child(div().flex_1().truncate().child(s.name.clone()))
                        .child(icon(Icon::Right, MUTED))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.show_calendar_details(CalendarDetails::Project(id), w, cx)
                        })),
                );
            }
        }
        Some(
            inspect::inspector_panel(
                if project.is_some() {
                    "项目详情"
                } else {
                    "当日安排"
                },
                width,
                cx,
            )
            .child(content),
        )
    }

    fn placement_selection(&self) -> Option<&Row> {
        self.selected()
            .filter(|r| self.nav.calendar_details == CalendarDetails::Work && self.can_place(r))
    }

    fn can_place(&self, r: &Row) -> bool {
        r.item.status.is_active()
            && !r.item.inbox
            && !self.sending
            && self.offline.is_none()
            && self.form.is_none()
            && self.shown.can_write_work()
    }

    fn drop_slot(
        &mut self,
        dragged: Option<&DragBlock>,
        date: NaiveDate,
        minute: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = if let Some(source) = dragged {
            if source.cursor != self.shown.view.cursor
                || source.scope != self.shown.scope
                || source.view_date != self.shown.view.date
                || source.mode != self.nav.mode
            {
                self.error = Some("工作区已变化，请核对时间后再移动。".into());
                cx.notify();
                return;
            }
            source.id
        } else if let Some(r) = self.placement_selection() {
            r.item.id
        } else {
            self.go_day(date, window, cx);
            return;
        };
        let Some(r) = self
            .shown
            .view
            .rows
            .iter()
            .find(|r| r.item.id == id && self.can_place(r))
        else {
            return;
        };
        let zone = self.shown.zone;
        let previous = r.item.block;
        let at = minute.map_or_else(
            || {
                previous.map_or_else(
                    || date.and_hms_opt(9, 0, 0).unwrap(),
                    |b| date.and_time(b.start.with_timezone(&zone).time()),
                )
            },
            |m| date.and_hms_opt(m / 60, m % 60, 0).unwrap(),
        );
        let Some(block) = place_block(at, previous, zone) else {
            self.error = Some("这个时间不存在或有两种偏移，请在「安排」中指定准确时间。".into());
            cx.notify();
            return;
        };
        if previous == Some(block) {
            return;
        }
        self.place_event(id, block, window, cx);
    }

    fn event_button(
        &self,
        row: &Row,
        date: NaiveDate,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.item.id;
        let card = column()
            .id(format!("{key}-{date}-{id}"))
            .overflow_hidden()
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, w, cx| {
                cx.stop_propagation();
                app.pick_event(id, date, w, cx);
            }));
        if !self.can_place(row) || (self.nav.mode == Mode::Month && row.item.block.is_none()) {
            return card;
        }
        let source = DragBlock {
            view_date: self.shown.view.date,
            mode: self.nav.mode,
            id,
            title: row.item.title.clone(),
            scope: self.shown.scope,
            cursor: self.shown.view.cursor.clone(),
        };
        card.on_drag(source, |payload, _, _, cx| cx.new(|_| payload.clone()))
    }

    fn day_header(
        &self,
        day: &Day,
        today: NaiveDate,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let date = day.date;
        let selected = self.shown.view.date;
        let mut head = if width < 630. {
            column().gap_0().items_center().justify_center()
        } else {
            row().gap_1().px_2()
        }
        .id(format!("week-head-{date}"))
        .flex_1()
        .min_w_0()
        .h_full()
        .border_l_1()
        .border_color(rgb(RULE))
        .bg(rgb(selected_bg(date, selected)))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(HOVER)))
        .on_click(cx.listener(move |app, _, w, cx| app.go_day(date, w, cx)))
        .child(date_badge(date, selected, today))
        .child(
            caption(format!(
                "周{}",
                WEEK[date.weekday().num_days_from_monday() as usize]
            ))
            .text_color(rgb(if date == selected { BLUE } else { MUTED })),
        );
        if width >= 960. && day.minutes > 0 {
            head = head.child(div().flex_1()).child(
                mono(minutes(day.minutes))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED)),
            );
        }
        head
    }

    fn week_grid(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let selected = desk.view.date;
        let first = monday(selected);
        let days = week(desk, first);
        let now = Utc::now().with_timezone(&desk.zone);
        let today = now.date_naive();
        let narrow = width < 630.;
        let axis = if narrow { 40. } else { 64. };
        let col_width = (width - axis) / 7.;
        let axis_label = |s: &'static str| caption(s).w(px(axis)).text_center().flex_none();
        let header = row()
            .h(px(49.))
            .gap_0()
            .flex_none()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(axis_label("日期"))
            .children(days.iter().map(|d| self.day_header(d, today, width, cx)));
        let mut grid = column().size_full().child(header);
        let projects = active_projects(desk);
        if let Some(bars) = strip(desk, &projects, first, 3, cx) {
            grid = grid.child(
                row()
                    .gap_0()
                    .flex_none()
                    .child(axis_label("跨日"))
                    .child(bars.flex_1().border_l_1().border_color(rgb(RULE))),
            );
        }
        let project_due = |date| {
            projects
                .iter()
                .copied()
                .filter(move |s| s.project.is_some_and(|p| p.due == Some(date)))
        };
        if days
            .iter()
            .any(|d| !d.deadlines.is_empty() || project_due(d.date).next().is_some())
        {
            grid = grid.child(
                row()
                    .gap_0()
                    .flex_none()
                    .h(px(30.))
                    .border_b_1()
                    .border_color(rgb(RULE))
                    .child(axis_label("截止"))
                    .children(days.iter().map(|day| {
                        let mut col = column()
                            .h_full()
                            .justify_center()
                            .flex_1()
                            .px_1()
                            .border_l_1()
                            .border_color(rgb(RULE));
                        let date = day.date;
                        let count = day.deadlines.len() + project_due(date).count();
                        if count > 1 {
                            col =
                                col.child(
                                    caption(format!("{count} 项"))
                                        .id(format!("due-{date}"))
                                        .text_color(rgb(AMBER))
                                        .cursor_pointer()
                                        .hover(|s| s.underline())
                                        .on_click(cx.listener(move |app, _, w, cx| {
                                            app.show_date(date, w, cx)
                                        })),
                                );
                        } else if let Some(s) = project_due(date).next() {
                            col = col.child(project_deadline(s, date, narrow, cx));
                        } else if let Some(event) = day.deadlines.first() {
                            col = col.child(
                                self.event_button(event, date, "deadline", cx)
                                    .text_color(rgb(AMBER))
                                    .text_size(px(12.))
                                    .hover(|s| s.bg(rgb(HOVER)))
                                    .child(
                                        div().truncate().child(format!("◇ {}", event.item.title)),
                                    ),
                            );
                        }
                        col
                    })),
            );
        }
        let ruler = column()
            .w(px(axis))
            .flex_none()
            .children((0..24).map(|hour| {
                mono(if narrow {
                    format!("{hour:02}")
                } else {
                    format!("{hour:02}:00")
                })
                .h(px(HOUR))
                .text_size(px(12.))
                .pt_1()
                .text_center()
                .border_t_1()
                .border_color(rgb(RULE))
                .text_color(rgb(MUTED))
            }));
        let mut timeline = row()
            .gap_0()
            .items_stretch()
            .w_full()
            .h(px(24. * HOUR))
            .flex_none()
            .child(ruler);
        let place = self.placement_selection();
        for day in &days {
            let date = day.date;
            let mut col = column()
                .relative()
                .flex_1()
                .bg(rgb(selected_bg(date, selected)))
                .border_l_1()
                .border_color(rgb(RULE));
            for half in 0..48 {
                let minute = half * 30;
                let mut slot = div()
                    .id(("slot", half as usize))
                    .group("calendar-slot")
                    .h(px(HOUR / 2.))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .drag_over::<DragBlock>(|s, _, _, _| {
                        s.bg(rgb(0x394f7d)).border_t_2().border_color(rgb(BLUE))
                    })
                    .on_drop(cx.listener(move |app, item: &DragBlock, w, cx| {
                        app.drop_slot(Some(item), date, Some(minute), w, cx)
                    }))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.drop_slot(None, date, Some(minute), w, cx)
                    }));
                if half % 2 == 0 {
                    slot = slot.border_t_1().border_color(rgb(RULE));
                }
                if place.is_some() {
                    slot = slot.child(
                        caption(if narrow {
                            hhmm(minute)
                        } else {
                            format!("＋ {}", hhmm(minute))
                        })
                        .text_size(px(12.))
                        .pl_1()
                        .text_color(rgb(BLUE))
                        .invisible()
                        .group_hover("calendar-slot", |s| s.visible()),
                    );
                }
                col = col.child(slot);
            }
            for event in &day.events {
                col = col.child(self.week_event(date, event, col_width / event.width as f32, cx));
            }
            if date == today {
                let minute = now.num_seconds_from_midnight() as f32 / 60.;
                col = col.child(
                    div()
                        .absolute()
                        .top(px(minute * HOUR / 60.))
                        .w_full()
                        .h(px(1.))
                        .bg(rgb(RED)),
                );
            }
            timeline = timeline.child(col.id(format!("week-col-{date}")));
        }
        if self.week_scroll.bounds().size.height == px(0.) {
            let first_hour = days
                .iter()
                .flat_map(|d| d.events.first())
                .map(|e| e.start / 60)
                .min()
                .unwrap_or(8)
                .min(8);
            self.week_scroll
                .set_offset(point(px(0.), px(-HOUR * first_hour as f32)));
        }
        let tip = if let Some(work) = place {
            if narrow {
                format!("点击空格安排「{}」· 每格 30 分钟", work.item.title)
            } else {
                format!(
                    "点空白格安排「{}」或拖动时段改期 · 每格 30 分钟",
                    work.item.title
                )
            }
        } else if !desk.can_write_work() {
            "点击日期查看当天安排".into()
        } else {
            "点击日期查看当天安排 · 拖动时段改期".into()
        };
        grid.child(
            column()
                .id("week-scroll")
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.week_scroll)
                .child(timeline),
        )
        .child(
            caption(tip)
                .flex_none()
                .truncate()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(rgb(RULE)),
        )
    }

    fn week_event(&self, date: NaiveDate, e: &Event, width: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let r = e.row;
        let focus =
            self.nav.calendar_details == CalendarDetails::Work && Some(r.item.id) == desk.focus;
        let complete = !r.item.status.is_active();
        let (accent, fill) = if complete {
            (MINT, 0x253339)
        } else if !r.ready {
            (AMBER, 0x393229)
        } else {
            scope_color(desk, r.item.home)
        };
        let label = if complete {
            format!("✓ {}", r.item.title)
        } else {
            r.item.title.clone()
        };
        let height = ((e.visual_end() - e.start) as f32 * HOUR / 60. - 2.).max(17.);
        let ink = if complete {
            MUTED
        } else if focus {
            TEXT
        } else {
            accent
        };
        let mut text = div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(label);
        if complete {
            text = text.line_through();
        }
        let mut card = self
            .event_button(r, date, "week-event", cx)
            .size_full()
            .px(px(if width < 65. { 1. } else { 4. }))
            .rounded_sm()
            .bg(rgb(if focus { 0x344367 } else { fill }))
            .border_l_2()
            .border_color(rgb(if focus { BLUE } else { accent }))
            .text_size(px(if width < 75. { 12. } else { 13. }))
            .line_height(px(16.))
            .text_color(rgb(ink))
            .hover(|s| s.bg(rgb(0x344367)))
            .child(text);
        if focus {
            card = card.border_1().border_l_2();
        }
        if height >= 34. && width >= 42. {
            let hours = if width < 92. {
                hhmm(e.start)
            } else {
                format!("{}–{}", hhmm(e.start), hhmm(e.end))
            };
            card = card.child(mono(hours).text_size(px(11.)).text_color(rgb(accent)));
        }
        if height >= 52. && width >= 76. && !complete {
            card = card.child(
                caption(if !r.ready {
                    "等待前置".into()
                } else {
                    agenda::scope_name(desk, r.item.home)
                })
                .text_size(px(11.))
                .truncate()
                .text_color(rgb(if r.ready { MUTED } else { AMBER })),
            );
        }
        div()
            .absolute()
            .left(relative(e.lane as f32 / e.width as f32))
            .w(relative(1. / e.width as f32))
            .top(px(
                (e.start as f32 * HOUR / 60. + 1.).min(24. * HOUR - height)
            ))
            .h(px(height))
            .px_0p5()
            .child(card)
    }

    fn month_cell(
        &self,
        day: &Day,
        today: NaiveDate,
        projects: &[&Scope],
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let date = day.date;
        let selected = self.shown.view.date;
        let count = day.events.len()
            + day
                .deadlines
                .iter()
                .filter(|r| !day.events.iter().any(|e| e.row.item.id == r.item.id))
                .count();
        let mut head = row()
            .px(px(if narrow { 0. } else { 6. }))
            .h(px(30.))
            .flex_none()
            .justify_between()
            .child(date_badge(date, selected, today));
        if count > 0 {
            head = head.child(
                caption(if narrow {
                    count.to_string()
                } else {
                    format!("{count} 项")
                })
                .text_size(px(12.))
                .pr_1(),
            );
        }
        let mut cell = column()
            .id(format!("month-cell-{date}"))
            .flex_1()
            .border_l_1()
            .border_color(rgb(RULE))
            .bg(rgb(selected_bg(date, selected)))
            .pb_1()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .drag_over::<DragBlock>(|s, _, _, _| {
                s.bg(rgb(0x394f7d)).border_1().border_color(rgb(BLUE))
            })
            .on_drop(cx.listener(move |app, item: &DragBlock, w, cx| {
                app.drop_slot(Some(item), date, None, w, cx)
            }))
            .on_click(cx.listener(move |app, _, w, cx| app.show_date(date, w, cx)))
            .child(head)
            .child(div().flex_1());
        if let Some(s) = projects
            .iter()
            .find(|s| s.project.is_some_and(|p| p.due == Some(date)))
        {
            cell = cell.child(project_deadline(s, date, narrow, cx).px(px(if narrow {
                2.
            } else {
                8.
            })));
        } else if let Some(work) = day
            .deadlines
            .first()
            .copied()
            .or_else(|| day.events.first().map(|e| e.row))
        {
            if day.deadlines.is_empty() && count > 1 {
                cell = cell.child(
                    caption(if narrow {
                        minutes(day.minutes)
                    } else {
                        format!("计划 {}", minutes(day.minutes))
                    })
                    .px(px(if narrow { 2. } else { 8. }))
                    .truncate()
                    .text_size(px(12.)),
                );
            } else {
                let (ink, label) = if day.deadlines.is_empty() {
                    (MUTED, work.item.title.clone())
                } else {
                    (AMBER, format!("◇ {} 截止", work.item.title))
                };
                cell = cell.child(
                    self.event_button(work, date, "month-event", cx)
                        .px(px(if narrow { 2. } else { 8. }))
                        .text_size(px(12.))
                        .text_color(rgb(ink))
                        .hover(|s| s.text_color(rgb(TEXT)))
                        .child(div().truncate().child(label)),
                );
            }
        }
        cell
    }

    fn month_grid(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let (start, rows) = month_bounds(desk.view.date);
        let today = Utc::now().with_timezone(&desk.zone).date_naive();
        let projects = active_projects(desk);
        let cell_height = ((height - 38.) / rows as f32).max(90.);
        let tracks = ((cell_height - 62.) / 21.).clamp(1., 3.) as usize;
        let header = row()
            .gap_0()
            .h(px(38.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(BORDER))
            .children(WEEK.map(|d| caption(format!("周{d}")).flex_1().text_center()));
        let mut weeks = column().id("month-scroll").flex_1().overflow_y_scroll();
        for i in 0..rows {
            let first = start + TimeDelta::days(i as i64 * 7);
            let days = week(desk, first);
            let mut cells = row()
                .relative()
                .gap_0()
                .items_stretch()
                .flex_1()
                .min_h(px(62. + 21. * tracks as f32))
                .border_b_1()
                .border_color(rgb(BORDER))
                .children(
                    days.iter()
                        .map(|day| self.month_cell(day, today, &projects, width < 570., cx)),
                );
            if let Some(bars) = strip(desk, &projects, first, tracks, cx) {
                cells = cells.child(bars.absolute().left_0().top(px(30.)).w_full());
            }
            weeks = weeks.child(cells);
        }
        column().size_full().child(header).child(weeks)
    }

    pub(super) fn calendar_grid(
        &self,
        month: bool,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let grid = if month {
            self.month_grid(width, height, cx)
        } else {
            self.week_grid(width, cx)
        };
        grid.bg(rgb(BG))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::{WorkItem, service::View};

    #[test]
    fn month_shows_complete_weeks_across_years() {
        let date = |s: &str| s.parse::<NaiveDate>().unwrap();
        assert_eq!(month_bounds(date("2026-12-18")), (date("2026-11-30"), 5));
        assert_eq!(month_bounds(date("2027-05-18")), (date("2027-04-26"), 6));
        assert_eq!(month_bounds(date("2027-02-28")), (date("2027-02-01"), 4));
    }

    #[test]
    fn durations_use_elapsed_time_and_drops_require_unambiguous_clocks() {
        let zone = chrono_tz::America::New_York;
        let day = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let block = TimeBlock {
            start: "2026-11-01T04:00:00Z".parse().unwrap(),
            end: "2026-11-02T05:00:00Z".parse().unwrap(),
        };
        assert_eq!(day_minutes(block, day, zone), 25 * 60);
        assert_eq!(day_minutes(block, day.succ_opt().unwrap(), zone), 0);
        assert_eq!(
            place_block(day.and_hms_opt(1, 30, 0).unwrap(), None, zone),
            None
        );
        let spring = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        assert_eq!(
            place_block(spring.and_hms_opt(2, 30, 0).unwrap(), None, zone),
            None
        );
        assert_eq!(
            place_block(spring.and_hms_opt(1, 30, 0).unwrap(), None, zone)
                .map(|b| b.end.with_timezone(&zone).naive_local()),
            spring.and_hms_opt(3, 30, 0)
        );
        let precise = TimeBlock {
            start: block.start,
            end: block.start + TimeDelta::seconds(3605),
        };
        let moved = place_block(day.and_hms_opt(0, 30, 0).unwrap(), Some(precise), zone).unwrap();
        assert_eq!(moved.end - moved.start, TimeDelta::seconds(3605));
        let shift = mcbtodo_client::desk::shift_block;
        let next = shift(moved, 1, zone).unwrap();
        assert_eq!(next.start - moved.start, TimeDelta::hours(25));
        assert_eq!(next.end - next.start, TimeDelta::seconds(3605));
        let ambiguous = place_block(
            day.pred_opt().unwrap().and_hms_opt(1, 30, 0).unwrap(),
            None,
            zone,
        )
        .unwrap();
        assert!(shift(ambiguous, 1, zone).is_none());
        assert_eq!(
            moved.end,
            "2026-11-01T05:30:05Z".parse::<DateTime<Utc>>().unwrap()
        );
    }

    #[test]
    fn week_clips_cross_day_events_skips_inbox_and_reclaims_overlap_lanes() {
        let zone = chrono_tz::Asia::Shanghai;
        let date: NaiveDate = "2026-12-14".parse().unwrap();
        let instant = |minutes| {
            (date
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_local_timezone(zone)
                .unwrap()
                + TimeDelta::minutes(minutes))
            .to_utc()
        };
        let root = Id::from_u128(1);
        let row = |n, start, end, inbox| Row {
            item: WorkItem {
                id: Id::from_u128(n),
                home: root,
                rev: 1,
                title: n.to_string(),
                status: Default::default(),
                inbox,
                due: None,
                block: Some(TimeBlock {
                    start: instant(start),
                    end: instant(end),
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
        let view = View {
            cursor: Cursor {
                root,
                epoch: Id::from_u128(2),
                seq: 3,
                digest: String::new(),
            },
            timezone: zone.to_string(),
            date,
            rows: vec![
                row(10, -30, 30, false),
                row(11, 0, 60, false),
                row(12, 30, 55, false),
                row(13, 60, 120, false),
                row(14, 90, 140, true),
                row(15, 1410, 1500, false),
            ],
        };
        let desk = Desk::from_view("socket".into(), "vault".into(), zone, None, view);
        let days = week(&desk, date);
        let layout: Vec<_> = days[0]
            .events
            .iter()
            .map(|e| (e.start, e.end, e.lane, e.width))
            .collect();
        assert_eq!(
            layout,
            [
                (0, 30, 0, 2),
                (0, 60, 1, 2),
                (30, 55, 0, 2),
                (60, 120, 0, 1),
                (1410, 1440, 0, 1)
            ]
        );
        assert_eq!(days[0].minutes, 205);
        assert_eq!(days[1].minutes, 60);
        assert_eq!(days[1].events[0].row.item.id, Id::from_u128(15));
    }
}
