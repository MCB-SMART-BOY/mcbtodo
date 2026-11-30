//! The single application window: daemon-backed month calendar, day agenda,
//! and focus timer. All data crosses the same client/protocol path as the
//! TUI; blocking socket calls run on GPUI's background executor.

use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, InteractiveElement, IntoElement, KeyBinding,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement, Styled as _, Window,
    actions, div, px,
};
use mcbtodo_client::daemon_client::{self, TimerOperation};
use mcbtodo_domain::{CalendarItem, CalendarKind, Occurrence, time::Span};
use mcbtodo_platform::{TuiTheme, WorkspacePaths};
use mcbtodo_protocol::TimerState;

use crate::palette::Palette;

actions!(
    mcbtodo_gui,
    [
        Quit, PrevDay, NextDay, PrevMonth, NextMonth, Today, Reload, TimerStart, TimerPause,
        TimerStop
    ]
);

const CONTEXT: &str = "McbTodo";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("q", Quit, Some(CONTEXT)),
        KeyBinding::new("cmd-q", Quit, Some(CONTEXT)),
        KeyBinding::new("left", PrevDay, Some(CONTEXT)),
        KeyBinding::new("right", NextDay, Some(CONTEXT)),
        KeyBinding::new("[", PrevMonth, Some(CONTEXT)),
        KeyBinding::new("]", NextMonth, Some(CONTEXT)),
        KeyBinding::new("pageup", PrevMonth, Some(CONTEXT)),
        KeyBinding::new("pagedown", NextMonth, Some(CONTEXT)),
        KeyBinding::new("t", Today, Some(CONTEXT)),
        KeyBinding::new("r", Reload, Some(CONTEXT)),
    ]);
}

#[derive(Clone, Copy, Debug)]
enum LoadState {
    Loading,
    Ready,
    Failed,
}

/// One retained view for the whole window.
pub struct WorkspaceApp {
    paths: WorkspacePaths,
    timezone: Tz,
    palette: Palette,
    month_anchor: NaiveDate,
    selected_day: NaiveDate,
    calendar_items: Vec<CalendarItem>,
    load_state: LoadState,
    load_error: Option<String>,
    timer: Option<mcbtodo_protocol::TimerStatus>,
    daemon_online: bool,
    focus_handle: gpui_kit::FocusHandle,
    _tasks: Vec<gpui_kit::Task<()>>,
}

impl WorkspaceApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        paths: WorkspacePaths,
        timezone: Tz,
        theme: TuiTheme,
    ) -> Self {
        let today = chrono::Utc::now().with_timezone(&timezone).date_naive();
        let mut app = Self {
            paths,
            timezone,
            palette: Palette::for_choice(theme),
            month_anchor: today.with_day(1).unwrap_or(today),
            selected_day: today,
            calendar_items: Vec::new(),
            load_state: LoadState::Loading,
            load_error: None,
            timer: None,
            daemon_online: false,
            focus_handle: cx.focus_handle(),
            _tasks: Vec::new(),
        };
        app.refresh_calendar(cx);
        app.fetch_timer(cx);
        // Poll the timer like the TUI does so elapsed time advances while
        // the window is open. The task dies with the entity.
        let weak = cx.entity().downgrade();
        let tick = cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let Some(entity) = weak.upgrade() else { break };
                entity.update(cx, |app, cx| app.fetch_timer(cx));
            }
        });
        app._tasks.push(tick);
        window.focus(&app.focus_handle, cx);
        app
    }

    fn grid_span(&self) -> Option<(NaiveDate, NaiveDate)> {
        let month_start = self.month_anchor.with_day(1)?;
        let week_start = month_start
            - chrono::Duration::days(i64::from(month_start.weekday().num_days_from_monday()));
        Some((week_start, week_start + chrono::Duration::days(41)))
    }

    fn refresh_calendar(&mut self, cx: &mut Context<Self>) {
        let Some((grid_start, grid_through)) = self.grid_span() else {
            return;
        };
        self.load_state = LoadState::Loading;
        self.load_error = None;
        let paths = self.paths.clone();
        let timezone = self.timezone;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let window = mcbtodo_domain::time::DateSpan::new(grid_start, grid_through)
                        .map_err(|error| error.to_string());
                    match window {
                        Ok(window) => daemon_client::calendar(&paths, window, timezone)
                            .map_err(|error| error.to_string()),
                        Err(error) => Err(error),
                    }
                })
                .await;
            let Some(entity) = this.upgrade() else { return };
            entity.update(cx, |app, cx| match result {
                Ok(items) => {
                    app.calendar_items = items;
                    app.load_state = LoadState::Ready;
                    app.daemon_online = true;
                    cx.notify();
                }
                Err(message) => {
                    app.load_state = LoadState::Failed;
                    app.load_error = Some(message);
                    app.daemon_online = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fetch_timer(&mut self, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { daemon_client::timer(&paths, TimerOperation::Status) },
                )
                .await;
            let Some(entity) = this.upgrade() else { return };
            entity.update(cx, |app, cx| match result {
                Ok(status) => {
                    app.timer = Some(status);
                    app.daemon_online = true;
                    cx.notify();
                }
                Err(_) => {
                    app.daemon_online = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_timer_op(&mut self, operation: TimerOperation, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::timer(&paths, operation) })
                .await;
            let Some(entity) = this.upgrade() else { return };
            entity.update(cx, |app, cx| match result {
                Ok(status) => {
                    app.timer = Some(status);
                    app.daemon_online = true;
                    cx.notify();
                }
                Err(message) => {
                    app.load_error = Some(message.to_string());
                    app.daemon_online = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn day_items(&self, day: NaiveDate) -> Vec<&CalendarItem> {
        let mut items: Vec<&CalendarItem> = self
            .calendar_items
            .iter()
            .filter(|item| item.on_day(day, self.timezone))
            .collect();
        items.sort_by_key(|item| agenda_rank(item));
        items
    }

    fn select_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        if self.selected_day == day {
            return;
        }
        self.selected_day = day;
        let month_start = day.with_day(1).unwrap_or(day);
        if month_start != self.month_anchor {
            self.month_anchor = month_start;
            self.refresh_calendar(cx);
        }
        cx.notify();
    }

    fn on_quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn on_prev_day(&mut self, _: &PrevDay, _window: &mut Window, cx: &mut Context<Self>) {
        let day = self.selected_day - chrono::Duration::days(1);
        self.select_day(day, cx);
    }

    fn on_next_day(&mut self, _: &NextDay, _window: &mut Window, cx: &mut Context<Self>) {
        let day = self.selected_day + chrono::Duration::days(1);
        self.select_day(day, cx);
    }

    fn shift_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let (year, month) = (self.month_anchor.year(), self.month_anchor.month() as i32);
        let total = year * 12 + (month - 1) + delta;
        let new_year = total.div_euclid(12);
        let new_month = total.rem_euclid(12) + 1;
        if let Some(anchor) = NaiveDate::from_ymd_opt(new_year, new_month as u32, 1) {
            self.month_anchor = anchor;
            self.refresh_calendar(cx);
            cx.notify();
        }
    }

    fn on_prev_month(&mut self, _: &PrevMonth, _window: &mut Window, cx: &mut Context<Self>) {
        self.shift_month(-1, cx);
    }

    fn on_next_month(&mut self, _: &NextMonth, _window: &mut Window, cx: &mut Context<Self>) {
        self.shift_month(1, cx);
    }

    fn on_today(&mut self, _: &Today, _window: &mut Window, cx: &mut Context<Self>) {
        let today = chrono::Utc::now()
            .with_timezone(&self.timezone)
            .date_naive();
        self.select_day(today, cx);
    }

    fn on_reload(&mut self, _: &Reload, _window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_calendar(cx);
        self.fetch_timer(cx);
    }

    fn on_timer_start(&mut self, _: &TimerStart, _window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.timer.as_ref().map(|status| status.state),
            Some(TimerState::Running)
        ) {
            return;
        }
        self.run_timer_op(TimerOperation::Start { work_unit_id: None }, cx);
    }

    fn on_timer_pause(&mut self, _: &TimerPause, _window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.timer.as_ref().map(|status| status.state),
            Some(TimerState::Running)
        ) {
            return;
        }
        self.run_timer_op(TimerOperation::Pause, cx);
    }

    fn on_timer_stop(&mut self, _: &TimerStop, _window: &mut Window, cx: &mut Context<Self>) {
        match self.timer.as_ref().map(|status| status.state) {
            Some(TimerState::Running | TimerState::Paused) => {}
            _ => return,
        }
        self.run_timer_op(TimerOperation::Stop, cx);
    }

    fn timer_state_color(&self) -> gpui_kit::Rgba {
        match self.timer.as_ref().map(|status| status.state) {
            Some(TimerState::Running) => self.palette.success.gpui(),
            Some(TimerState::Paused | TimerState::NeedsReview) => self.palette.warning.gpui(),
            _ => self.palette.muted.gpui(),
        }
    }

    fn kind_color(&self, kind: CalendarKind) -> gpui_kit::Rgba {
        match kind {
            CalendarKind::Event => self.palette.event.gpui(),
            CalendarKind::TaskOccurrence => self.palette.task.gpui(),
            CalendarKind::TimeBlock => self.palette.block.gpui(),
            CalendarKind::Deadline => self.palette.warning.gpui(),
            CalendarKind::ActivePeriod => self.palette.accent.gpui(),
        }
    }
}

fn agenda_rank(item: &CalendarItem) -> (u8, Option<i64>) {
    match item.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => (1, Some(span.start().timestamp())),
        Occurrence::Span(Span::DateSpan(_)) => (0, None),
        Occurrence::Deadline(_) => (2, None),
    }
}

impl Render for WorkspaceApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let palette = self.palette;
        let month_title = SharedString::from(self.month_anchor.format("%B %Y").to_string());
        let selected_label =
            SharedString::from(self.selected_day.format("%A, %Y-%m-%d").to_string());

        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_prev_day))
            .on_action(cx.listener(Self::on_next_day))
            .on_action(cx.listener(Self::on_prev_month))
            .on_action(cx.listener(Self::on_next_month))
            .on_action(cx.listener(Self::on_today))
            .on_action(cx.listener(Self::on_reload))
            .on_action(cx.listener(WorkspaceApp::on_timer_start))
            .on_action(cx.listener(WorkspaceApp::on_timer_pause))
            .on_action(cx.listener(WorkspaceApp::on_timer_stop))
            .child(header(self, month_title, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(month_grid(self, cx))
                    .child(day_agenda(self, selected_label, palette, cx)),
            )
            .child(timer_bar(self, cx))
    }
}

fn header(
    app: &WorkspaceApp,
    month_title: SharedString,
    cx: &mut Context<WorkspaceApp>,
) -> gpui_kit::AnyElement {
    let dot_color = if app.daemon_online {
        app.palette.success.gpui()
    } else {
        app.palette.error.gpui()
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .py_2()
        .child(Label::new("mcbtodo"))
        .child(div().size_2p5().rounded_full().bg(dot_color))
        .child(Label::new(if app.daemon_online {
            "online"
        } else {
            "offline — start mcbtodo-daemon"
        }))
        .child(div().flex_1())
        .child(
            Button::new("prev-month")
                .ghost()
                .label("<")
                .on_click(cx.listener(|app, _, _, cx| app.shift_month(-1, cx))),
        )
        .child(Label::new(month_title))
        .child(
            Button::new("next-month")
                .ghost()
                .label(">")
                .on_click(cx.listener(|app, _, _, cx| app.shift_month(1, cx))),
        )
        .child(
            Button::new("today")
                .ghost()
                .label("Today")
                .on_click(cx.listener(|app, _, _, cx| {
                    let today = chrono::Utc::now().with_timezone(&app.timezone).date_naive();
                    app.select_day(today, cx);
                })),
        )
        .child(
            Button::new("reload")
                .ghost()
                .label("Reload (r)")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.refresh_calendar(cx);
                    app.fetch_timer(cx);
                })),
        )
        .into_any_element()
}

fn month_grid(app: &WorkspaceApp, cx: &mut Context<WorkspaceApp>) -> gpui_kit::AnyElement {
    let Some((grid_start, _)) = app.grid_span() else {
        return div().w(px(560.)).into_any_element();
    };
    let mut grid = div().flex().flex_col().w(px(560.)).p_2().gap_1();
    grid = grid.child(div().flex().w_full().children(
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(|day| {
            div()
                .flex_1()
                .text_sm()
                .text_color(app.palette.muted.gpui())
                .child(day)
        }),
    ));
    for week in 0..6 {
        let mut row = div().flex().w_full();
        for column in 0..7 {
            let day = grid_start + chrono::Duration::days(i64::from(week * 7 + column));
            let in_month = day.month() == app.month_anchor.month();
            let selected = day == app.selected_day;
            let items = app.day_items(day);
            let markers: Vec<gpui_kit::AnyElement> = items
                .iter()
                .take(4)
                .map(|item| {
                    div()
                        .size_1p5()
                        .rounded_full()
                        .bg(app.kind_color(item.kind))
                        .into_any_element()
                })
                .collect();
            let cell = div()
                .id(ElementId::named_usize("day", (week * 7 + column) as usize))
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .h(px(72.))
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(if selected {
                    app.palette.accent.gpui().into()
                } else {
                    cx.theme().border
                })
                .bg(if selected {
                    app.palette.accent.gpui_alpha(0.15).into()
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if in_month {
                    cx.theme().foreground
                } else {
                    app.palette.muted.gpui().into()
                })
                .child(Label::new(day.day().to_string()))
                .child(div().flex().gap_1().children(markers))
                .on_click(cx.listener(move |app, _, _, cx| app.select_day(day, cx)));
            row = row.child(cell);
        }
        grid = grid.child(row);
    }
    if let Some(message) = &app.load_error {
        grid = grid.child(
            div()
                .p_2()
                .text_color(app.palette.error.gpui())
                .child(Label::new(format!(
                    "{}{}",
                    match app.load_state {
                        LoadState::Failed => "daemon offline: ",
                        _ => "",
                    },
                    message
                ))),
        );
    }
    grid.into_any_element()
}

fn day_agenda(
    app: &WorkspaceApp,
    selected_label: SharedString,
    palette: Palette,
    cx: &mut Context<WorkspaceApp>,
) -> gpui_kit::AnyElement {
    let items = app.day_items(app.selected_day);
    let mut list = div()
        .id("day-agenda")
        .flex_1()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(cx.theme().border)
        .p_4()
        .gap_2()
        .overflow_y_scroll();
    list = list.child(Label::new(selected_label));
    if items.is_empty() {
        list = list.child(
            div()
                .text_color(palette.muted.gpui())
                .child(Label::new("nothing scheduled")),
        );
    }
    for item in items {
        let (time_text, time_color) = match item.occurrence {
            Occurrence::Span(Span::DateTimeSpan(span)) => (
                format!(
                    "{}–{}",
                    span.start().format("%H:%M"),
                    span.end().format("%H:%M")
                ),
                app.kind_color(item.kind),
            ),
            Occurrence::Span(Span::DateSpan(span)) => {
                if span.start() == span.through() {
                    ("all-day".to_string(), palette.muted.gpui())
                } else {
                    (
                        format!("{} → {}", span.start(), span.through()),
                        palette.muted.gpui(),
                    )
                }
            }
            Occurrence::Deadline(_) => ("due".to_string(), palette.warning.gpui()),
        };
        list = list.child(
            div()
                .flex()
                .gap_3()
                .items_center()
                .child(div().w(px(110.)).text_color(time_color).child(time_text))
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(app.kind_color(item.kind))
                        .text_sm()
                        .child(Label::new(item.kind.label())),
                )
                .child(div().flex_1().child(Label::new(item.title.clone()))),
        );
    }
    list.into_any_element()
}

fn timer_bar(app: &WorkspaceApp, cx: &mut Context<WorkspaceApp>) -> gpui_kit::AnyElement {
    let status_text = match &app.timer {
        Some(status) => SharedString::from(mcbtodo_client::timer_label(status)),
        None if app.daemon_online => SharedString::from("timer: loading…"),
        None => SharedString::from("daemon offline — start mcbtodo-daemon, then press r"),
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(div().size_2p5().rounded_full().bg(app.timer_state_color()))
        .child(Label::new(status_text))
        .child(div().flex_1())
        .child("q quit · ←/→ day · [ ] month · t today")
        .child(
            Button::new("timer-start")
                .primary()
                .label("Start")
                .on_click(cx.listener(|app, _, window, cx| {
                    app.on_timer_start(&TimerStart, window, cx);
                })),
        )
        .child(
            Button::new("timer-pause")
                .ghost()
                .label("Pause")
                .on_click(cx.listener(|app, _, window, cx| {
                    app.on_timer_pause(&TimerPause, window, cx);
                })),
        )
        .child(
            Button::new("timer-stop")
                .danger()
                .label("Stop")
                .on_click(cx.listener(|app, _, window, cx| {
                    app.on_timer_stop(&TimerStop, window, cx);
                })),
        )
        .into_any_element()
}
