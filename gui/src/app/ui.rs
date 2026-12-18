//! The buttons dispatch the same workbench actions as their key bindings.
mod agenda;
mod board;
mod editor;
mod graph;
mod plans;

use super::edit::Form;
use super::*;
use gpui_kit::{
    Action, AnyElement, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement as _, Render, Rgba, StatefulInteractiveElement, Styled as _, div, px, rgb,
    uniform_list,
};
use mcbtodo_domain::{CalendarKind, Occurrence, WorkSummary, WorkUnitStatus, time::Span};

const BG: u32 = 0x1a1b26;
const PANEL: u32 = 0x1e2130;
const CARD: u32 = 0x25293c;
const BORDER: u32 = 0x343950;
const TEXT: u32 = 0xe5ebfc;
const HOVER: u32 = 0x30354c;
const WEEK: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
fn title(label: impl Into<String>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(19.))
        .truncate()
        .child(label.into())
}
fn mono(label: impl Into<String>) -> Div {
    div()
        .font_family("Maple Mono NF CN")
        .text_size(px(13.))
        .truncate()
        .child(label.into())
}
fn chip(label: impl Into<String>, color: Rgba) -> Div {
    let mut tint = color;
    tint.a = 0.1;
    div()
        .flex_none()
        .bg(tint)
        .px_2()
        .py_0p5()
        .rounded_md()
        .text_color(color)
        .text_size(px(12.))
        .child(label.into())
}
fn button(key: &'static str, label: &'static str, action: impl Action) -> gpui_kit::Stateful<Div> {
    row()
        .id(key)
        .cursor_pointer()
        .flex_none()
        .rounded_md()
        .px_3()
        .h(px(31.))
        .justify_center()
        .hover(|s| s.bg(rgb(HOVER)))
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        .child(label)
}
fn abbreviated(id: Id) -> String {
    format!("…{}", &id.simple().to_string()[24..])
}
fn time_text(row: &CalendarItem, zone: Tz) -> String {
    match row.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => {
            let start = span.start().with_timezone(&zone);
            let end = span.end().with_timezone(&zone);
            let date = if start.date_naive() == end.date_naive() {
                "%H:%M"
            } else {
                "%m-%d %H:%M"
            };
            format!("{}–{}", start.format(date), end.format(date))
        }
        Occurrence::Span(Span::DateSpan(span)) if span.start() == span.through() => "全天".into(),
        Occurrence::Span(Span::DateSpan(span)) => format!(
            "{}–{}",
            span.start().format("%m-%d"),
            span.through().format("%m-%d")
        ),
        Occurrence::Deadline(d) => d
            .datetime(zone)
            .map_or("当日".into(), |t| t.format("%H:%M").to_string()),
    }
}

impl WorkspaceApp {
    fn muted(&self, label: impl Into<String>) -> Div {
        div()
            .text_color(self.palette.muted.gpui())
            .text_size(px(13.))
            .truncate()
            .child(label.into())
    }
    fn kind(&self, kind: CalendarKind) -> (&'static str, Rgba) {
        let p = self.palette;
        match kind {
            CalendarKind::Event => ("日历事件", p.event.gpui()),
            CalendarKind::TaskOccurrence => ("周期任务", p.task.gpui()),
            CalendarKind::TimeBlock => ("时间块", p.block.gpui()),
            CalendarKind::Deadline => ("截止", p.warning.gpui()),
            CalendarKind::ActivePeriod => ("活动周期", p.accent.gpui()),
        }
    }
    fn status(&self, item: &WorkSummary) -> (&'static str, Rgba) {
        self.state_label(item.status, item.blocked)
    }
    fn state_label(&self, status: WorkUnitStatus, blocked: bool) -> (&'static str, Rgba) {
        let p = self.palette;
        match status {
            WorkUnitStatus::Completed => ("已完成", p.success.gpui()),
            WorkUnitStatus::Cancelled => ("已取消", p.muted.gpui()),
            WorkUnitStatus::WaitingReview => ("待评审", p.task.gpui()),
            WorkUnitStatus::InProgress => ("进行中", p.accent.gpui()),
            WorkUnitStatus::Todo if blocked => ("待办", p.muted.gpui()),
            WorkUnitStatus::Todo => ("可开始", p.success.gpui()),
        }
    }
    fn header(&self, compact: bool) -> Div {
        let p = self.palette;
        let day = matches!(self.location, Location::Day(_));
        let work = matches!(self.location, Location::Work(_));
        let inbox = matches!(self.location, Location::Inbox(_));
        let has_graph = self.selected_work().is_some();
        let review = matches!(self.location, Location::Review(_));
        let mut left = row()
            .h(px(60.))
            .flex_none()
            .px_5()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .text_size(px(24.))
                    .text_color(p.accent.gpui())
                    .child("✓"),
            );
        if self.viewport.width >= px(890.) {
            left = left.child(
                mono("mcbtodo")
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .mr_4(),
            );
        } else {
            left = left.px_2().gap_1();
        }
        for (tab, active, enabled) in [
            (button("agenda", "日程", Agenda), day, true),
            (button("work", "工作项", Work), work, true),
            (
                button("graph", "关系图", Graph),
                matches!(self.location, Location::Graph { .. }),
                has_graph,
            ),
            (button("review", "继续  V", Review), review, true),
            (button("inbox", "收件箱  I", Inbox), inbox, true),
            (
                button("board", "工作台  W", Board),
                matches!(self.location, Location::Board(..)),
                true,
            ),
        ] {
            let tab = if self.viewport.width < px(760.) {
                tab.px_1()
            } else {
                tab
            };
            let tab = tab
                .h(px(59.))
                .rounded_none()
                .border_b_2()
                .border_color(rgb(PANEL))
                .text_color(p.muted.gpui());
            left = left.child(if active {
                tab.border_color(p.accent.gpui())
                    .text_color(p.accent.gpui())
                    .font_weight(FontWeight::SEMIBOLD)
            } else if !enabled {
                tab.opacity(0.45).cursor_default()
            } else {
                tab
            });
        }
        left = left.child(div().flex_1());
        if !compact {
            let (label, color) = if self.load_error.is_some()
                || self.timer_error.is_some()
                || (matches!(self.location, Location::Board(..)) && self.board.error.is_some())
            {
                ("连接异常", p.error.gpui())
            } else if self.pending {
                ("刷新中", p.warning.gpui())
            } else if self.watch.is_none_or(|status| !status.watching) {
                ("手动刷新", p.warning.gpui())
            } else {
                ("已连接", p.success.gpui())
            };
            left = left
                .child(div().size_2().rounded_full().bg(color))
                .child(self.muted(label).mr_4());
        }
        if self.viewport.width >= px(760.) {
            left = left.child(
                button("reload", "刷新   R", Reload)
                    .border_1()
                    .border_color(rgb(BORDER)),
            );
        }
        if self.viewport.width < px(540.) {
            return left
                .child(
                    button("small-capture", "收集", Capture)
                        .px_2()
                        .bg(rgb(CARD)),
                )
                .child(
                    button("small-add", "新建", Add)
                        .px_2()
                        .bg(p.accent.gpui())
                        .text_color(rgb(BG)),
                );
        }
        left.child(button("capture", "收集  C", Capture).bg(rgb(CARD)))
            .child(
                button("add", "＋ 新建  A", Add)
                    .bg(p.accent.gpui())
                    .text_color(rgb(BG))
                    .font_weight(FontWeight::SEMIBOLD),
            )
    }

    fn summary(&self, d: &DependencyDetails) -> Div {
        let p = self.palette;
        let (status, color) = self.status(&d.item);
        let mut col = column()
            .flex_none()
            .gap_3()
            .child(
                self.muted(format!("{}  /  {}", d.item.project, d.item.task))
                    .text_color(p.accent.gpui()),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(19.))
                    .child(d.item.title.clone()),
            )
            .child(
                mono(d.item.id.to_string())
                    .text_size(px(11.))
                    .text_color(p.muted.gpui()),
            )
            .child(row().child(chip(status, color)).child(if d.item.blocked {
                chip(
                    format!("受阻  ·  等待 {} 项前置", d.blockers()),
                    p.warning.gpui(),
                )
            } else {
                chip("无阻塞", p.muted.gpui())
            }));
        if let Some(deadline) = d.item.deadline
            && let Some(day) = deadline.local_date(self.timezone)
        {
            col = col.child(self.muted(format!(
                    "截止    {} {}",
                    day,
                    deadline
                        .datetime(self.timezone)
                        .map_or(String::new(), |t| t.format("%H:%M").to_string())
                )));
        }
        col
    }

    fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut pane = column()
            .id("inspector")
            .overflow_y_scroll()
            .flex_none()
            .w(px(320.))
            .h_full()
            .p_5()
            .gap_4()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(self.muted(if matches!(self.location, Location::Inbox(_)) {
                "收件箱详情"
            } else if self.selected_work().is_some() {
                "工作项详情"
            } else {
                "日程详情"
            }));
        if matches!(self.location, Location::Inbox(_)) {
            if let Some(i) = self.index() {
                let row = &self.inbox[i];
                pane = pane
                    .child(title(row.title.clone()))
                    .child(self.muted(format!(
                            "收集于 {}",
                            row.captured_at
                                .with_timezone(&self.timezone)
                                .format("%Y-%m-%d %H:%M")
                        )))
                    .child(
                        button("file-item", "转为工作项    Enter", FileItem)
                            .bg(p.accent.gpui())
                            .text_color(rgb(BG)),
                    );
            } else {
                pane = pane.child(self.muted("先收集，想清楚再转为工作项。"));
            }
        } else if let Some(d) = &self.details {
            pane = pane
                .child(self.summary(d))
                .child(self.edit_actions(d, cx))
                .child(
                    button("show-deps", "查看关系图     F9", Graph)
                        .bg(p.accent.gpui_alpha(0.14))
                        .text_color(p.accent.gpui())
                        .h(px(37.)),
                );
            for (name, edges) in [("直接前置", &d.prerequisites), ("直接后续", &d.dependents)]
            {
                pane = pane.child(
                    self.muted(format!("{}    {}", name, edges.len()))
                        .flex_none()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .pt_3(),
                );
                for item in edges.iter().take(4) {
                    let (status, color) = self.status(item);
                    let id = item.id;
                    pane = pane.child(
                        row()
                            .id(id.to_string())
                            .flex_none()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(HOVER)))
                            .child(chip(status, color))
                            .child(div().truncate().flex_1().child(item.title.clone()))
                            .child(self.muted("›"))
                            .on_click(cx.listener(move |app, _, _, cx| app.show_graph(id, cx))),
                    );
                }
                if edges.len() > 4 {
                    pane = pane.child(
                        button(name, "在关系图中查看全部", Graph).text_color(p.accent.gpui()),
                    );
                }
            }
        } else if self.selected_work().is_some() {
            pane = pane.child(
                div().child(
                    self.detail_error
                        .clone()
                        .unwrap_or_else(|| "正在读取依赖…".into()),
                ),
            );
        } else if let Some(index) = self.index() {
            let item = self.agenda_row(index);
            let (kind, color) = self.kind(item.kind);
            pane = pane
                .child(title(item.title.clone()))
                .child(
                    row()
                        .child(chip(kind, color))
                        .child(mono(time_text(item, self.timezone))),
                )
                .child(self.muted("可在工作项中浏览依赖关系。"))
                .child(button("go-work", "查看工作项   F8", Work).bg(rgb(CARD)));
        } else {
            pane = pane
                .child(self.muted("选择工作项后可以排期、设置截止日期，"))
                .child(self.muted("或添加有前置依赖的后续工作。"));
        }
        pane.into_any_element()
    }

    fn footer(&self, compact: bool) -> Div {
        let p = self.palette;
        let graph = matches!(self.location, Location::Graph { .. });
        let mut footer = row()
            .flex_none()
            .px_4()
            .h(px(53.))
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER));
        if !self.history.is_empty() {
            footer = footer.child(
                button("back", "‹  返回    Esc", Back)
                    .bg(rgb(CARD))
                    .text_color(p.accent.gpui()),
            );
        }
        if !compact {
            let keys = if matches!(self.location, Location::Board(..)) {
                "Tab  切换分栏    j / k  选择    S  排期    Z  起草    P  计划"
            } else if matches!(self.location, Location::Inbox(_)) {
                "j / k  选择    Enter  转为工作项    C  收集"
            } else if matches!(self.location, Location::Review(_)) {
                "j / k  选择    M  调整时段    S  新增时段    D  截止    Enter  关系图"
            } else if graph {
                "j / k  选择    Enter  跳转    gd  前置    gr  后续"
            } else {
                "j / k  选择    Enter  关系图    F7  日程    F8  工作项"
            };
            footer = footer.child(self.muted(keys));
        }
        footer = footer.child(div().flex_1());
        if let Some(status) = &self.timer {
            let elapsed = status.session.as_ref().map_or(0, |s| s.elapsed_seconds);
            let (state, op, color) = match status.state {
                TimerState::Idle => ("专注", "开始", p.muted.gpui()),
                TimerState::Running => ("专注中", "暂停", p.success.gpui()),
                TimerState::Paused => ("已暂停", "继续", p.warning.gpui()),
                TimerState::NeedsReview => ("待复核", "", p.warning.gpui()),
            };
            footer = footer
                .child(div().size_2().rounded_full().bg(color))
                .child(self.muted(state))
                .child(mono(format!(
                    "{:02}:{:02}:{:02}",
                    elapsed / 3600,
                    elapsed / 60 % 60,
                    elapsed % 60
                )));
            if !op.is_empty() {
                footer = footer.child(
                    button("toggle", op, TimerToggle)
                        .bg(rgb(CARD))
                        .text_color(p.accent.gpui()),
                );
            }
            if matches!(status.state, TimerState::Running | TimerState::Paused) {
                footer = footer.child(button("stop", "停止", TimerStop).text_color(p.error.gpui()));
            }
        }
        footer
    }
}

impl Render for WorkspaceApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.viewport != window.viewport_size() {
            self.viewport = window.viewport_size();
            self.reveal();
        }
        let compact = self.viewport.width < px(985.);
        let mut root = column()
            .key_context(if let Some(panel) = &self.board.panel {
                if panel.form.is_some() {
                    PLAN_INPUT
                } else if panel.confirming {
                    PLAN_CONFIRM
                } else {
                    PLANNING
                }
            } else if self
                .editor
                .as_ref()
                .is_some_and(|e| matches!(e.form, Form::Pick { .. }))
            {
                CHOOSING
            } else if self.editor.is_some() {
                EDITING
            } else {
                CONTEXT
            })
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Noto Sans CJK SC")
            .text_size(px(14.))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .on_action(cx.listener(|app, _: &Reload, _, cx| app.reload(cx)))
            .on_action(cx.listener(|app, _: &Today, _, cx| app.go_to_today(app.today(), cx)))
            .on_action(cx.listener(|app, _: &PrevDay, _, cx| app.horizontal(false, cx)))
            .on_action(cx.listener(|app, _: &NextDay, _, cx| app.horizontal(true, cx)))
            .on_action(cx.listener(|app, _: &PrevMonth, _, cx| {
                app.select_day(app.day - chrono::Months::new(1), cx)
            }))
            .on_action(cx.listener(|app, _: &NextMonth, _, cx| {
                app.select_day(app.day + chrono::Months::new(1), cx)
            }))
            .on_action(cx.listener(|app, _: &Board, _, cx| {
                if !matches!(app.location, Location::Board(..)) {
                    app.jump(
                        app.day,
                        Location::Board(0, app.selected_work().map(Slot::work)),
                        cx,
                    )
                }
            }))
            .on_action(cx.listener(|app, _: &NextLane, _, cx| {
                if let Location::Board(lane, _) = app.location {
                    for n in 1..=3 {
                        let next = (lane + n) % 3;
                        if app.board.len(next) > 0 {
                            app.select_board(next, 0, cx);
                            break;
                        }
                    }
                }
            }))
            .on_action(cx.listener(|app, _: &PlanOpen, _, cx| app.open_plan(cx)))
            .on_action(cx.listener(|app, _: &PlanNew, w, cx| app.new_plan(w, cx)))
            .on_action(cx.listener(|app, _: &PlanAppend, w, cx| app.edit_change(false, w, cx)))
            .on_action(cx.listener(|app, _: &PlanAdjust, w, cx| app.edit_change(true, w, cx)))
            .on_action(cx.listener(|app, _: &PlanUp, _, cx| app.move_selection(-1, cx)))
            .on_action(cx.listener(|app, _: &PlanDown, _, cx| app.move_selection(1, cx)))
            .on_action(cx.listener(|app, _: &PlanConfirm, w, cx| app.confirm_plan(false, w, cx)))
            .on_action(cx.listener(|app, _: &PlanUndo, w, cx| app.confirm_plan(true, w, cx)))
            .on_action(cx.listener(|app, _: &PlanCommit, _, cx| app.commit_plan(cx)))
            .on_action(cx.listener(|app, _: &PlanPageUp, _, cx| app.page_plan(false, cx)))
            .on_action(cx.listener(|app, _: &PlanPageDown, _, cx| app.page_plan(true, cx)))
            .on_action(cx.listener(|app, _: &PlanToggle, _, cx| app.toggle_change(cx)))
            .on_action(cx.listener(|app, _: &PlanPrev, _, cx| app.browse_plan(-1, cx)))
            .on_action(cx.listener(|app, _: &PlanNext, _, cx| app.browse_plan(1, cx)))
            .on_action(cx.listener(|app, _: &PlanClose, w, cx| app.close_plan(w, cx)))
            .on_action(cx.listener(|app, _: &PlanReload, _, cx| {
                let id = app
                    .board
                    .panel
                    .as_ref()
                    .and_then(|p| p.plan.as_ref().map(|p| p.id));
                app.load_plan(id, cx)
            }))
            .on_action(cx.listener(|app, _: &Agenda, _, cx| {
                if !matches!(app.location, Location::Day(_)) {
                    let slot = app
                        .history
                        .iter()
                        .rev()
                        .find_map(|(_, location)| match location {
                            Location::Day(slot) => *slot,
                            _ => None,
                        });
                    app.history.clear();
                    app.locate(Location::Day(slot), cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Review, _, cx| {
                if !matches!(app.location, Location::Review(_)) {
                    app.jump(app.day, Location::Review(app.selected_work()), cx);
                } else {
                    app.read_review(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Work, _, cx| {
                if !matches!(app.location, Location::Work(_)) {
                    app.jump(app.day, Location::Work(app.selected_work()), cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Graph, _, cx| {
                if !matches!(app.location, Location::Graph { .. })
                    && let Some(id) = app.selected_work()
                {
                    app.show_graph(id, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Open, window, cx| {
                if matches!(app.location, Location::Inbox(_)) {
                    return app.file_item(window, cx);
                }
                let target = match app.location {
                    Location::Graph { edge, .. } => edge,
                    _ => app.selected_work(),
                };
                if let Some(id) = target {
                    app.show_graph(id, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Prerequisite, _, cx| {
                if let Some(item) = app.details.as_ref().and_then(|d| d.prerequisites.first()) {
                    app.show_graph(item.id, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Dependent, _, cx| {
                if let Some(item) = app.details.as_ref().and_then(|d| d.dependents.first()) {
                    app.show_graph(item.id, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Up, _, cx| {
                if let Some(i) = app.index()
                    && i > 0
                {
                    app.select_index(i - 1, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &First, _, cx| app.select_index(0, cx)))
            .on_action(
                cx.listener(|app, _: &Last, _, cx| {
                    app.select_index(app.len().saturating_sub(1), cx)
                }),
            )
            .on_action(cx.listener(|app, _: &Down, _, cx| {
                if let Some(i) = app.index() {
                    app.select_index(i + 1, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Back, _, cx| {
                if let Some((day, prev)) = app.history.pop() {
                    app.restore(day, prev, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TimerToggle, _, cx| {
                let op = match app.timer.as_ref().map(|t| t.state) {
                    Some(TimerState::Running) => TimerOperation::Pause,
                    Some(TimerState::Idle | TimerState::Paused) => {
                        TimerOperation::Start { work_unit_id: None }
                    }
                    _ => return,
                };
                app.run_timer(op, cx);
            }))
            .on_action(cx.listener(|app, _: &TimerStop, _, cx| {
                if app
                    .timer
                    .as_ref()
                    .is_some_and(|t| matches!(t.state, TimerState::Running | TimerState::Paused))
                {
                    app.run_timer(TimerOperation::Stop, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Add, w, cx| app.open_form(Form::Add(None), w, cx)))
            .on_action(cx.listener(|app, _: &FollowUp, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Add(Some((t.id, t.title))), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Capture, w, cx| app.open_form(Form::Capture, w, cx)))
            .on_action(cx.listener(|app, _: &Inbox, _, cx| {
                if !matches!(app.location, Location::Inbox(_)) {
                    app.jump(app.day, Location::Inbox(None), cx);
                }
            }))
            .on_action(cx.listener(|app, _: &FileItem, w, cx| app.file_item(w, cx)))
            .on_action(cx.listener(|app, _: &Due, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Due(t), w, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ScheduleBlock, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Schedule(t, None), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &MoveBlock, w, cx| {
                app.edit_span(
                    app.review_row()
                        .and_then(|row| row.previous)
                        .or_else(|| app.selected_span()),
                    false,
                    w,
                    cx,
                )
            }))
            .on_action(cx.listener(|app, _: &PrevBlock, _, cx| app.navigate_blocks(-1, cx)))
            .on_action(cx.listener(|app, _: &NextBlock, _, cx| app.navigate_blocks(1, cx)))
            .on_action(cx.listener(|app, _: &Rename, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Rename(t), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Unschedule, w, cx| {
                app.edit_span(app.selected_span(), true, w, cx)
            }))
            .on_action(cx.listener(|app, _: &Reopen, w, cx| {
                if app.details.as_ref().is_some_and(|d| {
                    matches!(
                        d.item.status,
                        WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
                    )
                }) && let Some(t) = app.target()
                {
                    app.open_form(Form::Reopen(t), w, cx)
                } else {
                    app.note("请选择已完成或取消的工作项", cx);
                }
            }))
            .on_action(cx.listener(|app, _: &Undo, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Undo(t), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Link, w, cx| {
                if let Some(t) = app.target() {
                    app.open_form(Form::Dependency(t, true), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Unlink, w, cx| {
                if let Some(t) = app.target() {
                    if app
                        .details
                        .as_ref()
                        .is_some_and(|d| d.prerequisites.is_empty())
                    {
                        app.note("当前工作项没有前置", cx);
                    } else {
                        app.open_form(Form::Dependency(t, false), w, cx)
                    }
                }
            }))
            .on_action(cx.listener(|app, _: &Done, w, cx| app.done(w, cx)))
            .on_action(cx.listener(|app, _: &Confirm, w, cx| app.confirm(w, cx)))
            .on_action(cx.listener(|app, _: &Cancel, w, cx| app.cancel(w, cx)))
            .on_action(cx.listener(|app, _: &Revise, w, cx| app.revise(w, cx)))
            .on_action(cx.listener(|app, _: &ClearDate, w, cx| app.clear_date(w, cx)))
            .on_action(cx.listener(|app, _: &Dismiss, _, cx| {
                app.notice = None;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &Unlock, _, cx| {
                if let Some(row) = app.notice.as_ref().and_then(|n| n.unlocked.first()) {
                    app.open_unlocked(row.id, cx);
                }
            }))
            .child(self.header(compact));
        if let Some(notice) = &self.notice {
            root = root.child(self.feedback(notice, cx));
        }
        if let Some(err) = self.load_error.as_ref().or(self.timer_error.as_ref()) {
            root = root.child(
                div()
                    .flex_none()
                    .px_5()
                    .py_2()
                    .text_color(self.palette.error.gpui())
                    .child(format!("刷新失败 · {err}    R 重试")),
            );
        }
        if matches!(self.location, Location::Graph { .. }) {
            root = root.child(self.graph(compact, cx));
        } else if let Location::Board(lane, _) = self.location {
            root = root.child(self.render_board(lane, cx));
        } else {
            let mut body = row().gap_0().flex_1().overflow_hidden();
            if !compact && matches!(self.location, Location::Day(_)) {
                body = body.child(self.calendar(cx));
            }
            body = body.child(self.agenda(cx));
            if window.viewport_size().width >= px(660.) {
                body = body.child(self.inspector(cx));
            }
            root = root.child(body);
            if self.viewport.width < px(660.) {
                if let Some(d) = &self.details {
                    root = root.child(
                        column()
                            .flex_none()
                            .px_4()
                            .py_2()
                            .gap_2()
                            .bg(rgb(PANEL))
                            .border_t_1()
                            .border_color(rgb(BORDER))
                            .child(
                                row()
                                    .child(self.muted(d.item.title.clone()).flex_1())
                                    .child(self.muted("滚动查看更多操作")),
                            )
                            .child(
                                column()
                                    .id("narrow-edits")
                                    .max_h(px(141.))
                                    .overflow_y_scroll()
                                    .child(self.edit_actions(d, cx)),
                            ),
                    );
                } else if matches!(self.location, Location::Inbox(Some(_))) {
                    root = root
                        .child(button("file-small", "转为工作项    Enter", FileItem).bg(rgb(CARD)));
                }
            }
        }
        root = root.child(self.footer(compact));
        if let Some(panel) = &self.board.panel {
            root = root.child(self.render_plan(panel, cx));
        } else if let Some(editor) = &self.editor {
            root = root.child(self.dialog(editor, cx));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::time::DateTimeSpan;
    #[test]
    fn renders_display_timezone_including_midnight_crossing() {
        let tokyo = chrono_tz::Asia::Tokyo;
        let span = DateTimeSpan::new(
            "2026-12-19T00:30:00+09:00".parse().unwrap(),
            "2026-12-19T01:30:00+09:00".parse().unwrap(),
            tokyo,
        )
        .unwrap();
        let event = CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(1),
            title: "讨论".into(),
            kind: CalendarKind::Event,
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
            busy: false,
        };
        assert_eq!(time_text(&event, tokyo), "00:30–01:30");
        assert_eq!(
            time_text(&event, chrono_tz::Asia::Shanghai),
            "12-18 23:30–12-19 00:30"
        );
    }
}
