//! Daily workbench and plan editor. Conversation has its own page and input.
mod agenda;
mod calendar;
pub(super) use mcbtodo_client::desk::place_block;
mod chat;
pub(super) use chat::ModelSettings;
mod palette;
mod plans;
pub(super) use palette::Palette;
use palette::{Panel, Task};
mod chrome;
mod graph;
mod icons;
mod inspect;
mod reschedule;
pub(super) mod scopes;
use super::*;
use crate::widgets::*;
use chrono::Datelike;
use gpui_kit::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement as _,
    Render, Stateful, StatefulInteractiveElement, Styled as _, component::input::Input, div, px,
    rgb, uniform_list,
};
use icons::{Icon, icon};

fn plan_status(status: PlanStatus, confirm: bool) -> &'static str {
    match (status, confirm) {
        (PlanStatus::Draft, true) => "待提交",
        (PlanStatus::Applied, true) => "待撤回",
        (PlanStatus::Draft, false) => "草案",
        (PlanStatus::Applied, false) => "已提交",
        (PlanStatus::Undone, _) => "已撤回",
    }
}

pub(super) fn scope_caption(desk: &Desk, id: Id) -> String {
    let path = desk.scope_path(id);
    let Some((i, scope)) = desk.scopes.iter().enumerate().find(|(_, s)| s.id == id) else {
        return path;
    };
    // A whole subtree may separate namesakes. Use the visible /scope number.
    if desk
        .scopes
        .iter()
        .any(|s| s.id != id && s.home == scope.home && s.name == scope.name)
    {
        format!("{path}  ·  #{}", i + 1)
    } else {
        path
    }
}

fn caption(label: impl Into<String>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(MUTED))
        .child(label.into())
}

fn button(id: impl Into<ElementId>, label: impl Into<String>) -> Stateful<Div> {
    row()
        .id(id)
        .flex_none()
        .justify_center()
        .rounded_md()
        .h(px(32.))
        .px_3()
        .bg(rgb(CARD))
        .cursor_pointer()
        .hover(|s| s.border_1().border_color(rgb(SKY)))
        .child(label.into())
}

fn command(label: &str, text: impl Into<String>, cx: &mut Context<Workbench>) -> Stateful<Div> {
    let text = text.into();
    button(text.clone(), label).on_click(cx.listener(move |app, _, window, cx| {
        app.submit(text.clone(), Source::Button, window, cx);
    }))
}

fn primary(button: Stateful<Div>) -> Stateful<Div> {
    button
        .bg(rgb(BLUE))
        .text_color(rgb(BG))
        .font_weight(FontWeight::SEMIBOLD)
}

// Only expand visible names. Retain the server's interval and redaction.
fn conflict_label(msg: &str, desk: &Desk) -> String {
    let Some((target, other)) = msg.split_once(" · ") else {
        return msg.into();
    };
    let Some(row) = desk
        .view
        .rows
        .iter()
        .find(|r| r.item.id.to_string() == target)
    else {
        return msg.into();
    };
    let mut label = other.to_owned();
    if let Some((name, rest)) = other.rsplit_once(" (")
        && let Some((key, slot)) = rest.split_once(") ")
        && let Ok(id) = key.parse::<Id>()
        && desk
            .view
            .rows
            .iter()
            .any(|r| r.item.id == id && r.item.title == name)
    {
        label = format!("「{name}」  #{short}   {slot}", short = &key[..8]);
    }
    format!("「{}」与 {label}", row.item.title)
}

impl Workbench {
    fn edit_form(&self, form: &Form, width: f32, cx: &mut Context<Self>) -> Div {
        let add = form.command == "/add";
        let hint = if form.schedule {
            format!("{}  ·  {}", form.day, self.shown.zone)
        } else if let Some(index) = form.command.strip_prefix("/set ") {
            format!("第 {index} 项   ·   {}", self.shown.zone)
        } else if add {
            "工作标题".to_string()
        } else {
            "回车保存".to_string()
        };
        let entry = |state: &Entity<InputState>, label: String, i| {
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .aria_label(label)
                    .tab_index(i)
                    .disabled(self.sending)
                    .w_full()
                    .h(px(38.))
                    .bg(rgb(BG)),
            )
        };
        let inputs = if form.schedule && width < 520. {
            column()
                .gap_1()
                .flex_none()
                .child(caption("开始"))
                .child(entry(&self.field, "开始".into(), 0).flex_none())
                .child(caption("结束"))
                .child(entry(&self.end, "结束".into(), 1).flex_none())
        } else if form.schedule {
            row()
                .child(caption("开始"))
                .child(entry(&self.field, "开始".into(), 0))
                .child(caption("结束"))
                .child(entry(&self.end, "结束".into(), 1))
        } else {
            row().child(entry(&self.field, form.caption.clone(), 0))
        };
        let buttons = row()
            .child(
                button("cancel-edit", "取消")
                    .on_click(cx.listener(|app, _, w, cx| app.cancel_form(w, cx))),
            )
            .child(primary(
                button(
                    "save-edit",
                    if add {
                        "创建"
                    } else if form.command.starts_with("/set") {
                        "保存草案"
                    } else if form.command == "/slots" {
                        "预览"
                    } else {
                        "保存"
                    },
                )
                .on_click(cx.listener(|app, _, w, cx| app.save_form(w, cx))),
            ));
        let mut panel = column()
            .flex_none()
            .p_3()
            .bg(rgb(CARD))
            .rounded_lg()
            .gap_2()
            .child(
                row()
                    .child(title(form.caption.clone()).text_size(px(15.)).flex_none())
                    .child(caption(hint).truncate()),
            );
        if form.schedule {
            panel = panel.child(caption(if form.command == "/slots" {
                "填写第一项的时段，后续工作按选择顺序等长排列。"
            } else {
                "输入时分即可。跨天请填写日期和时间。"
            }));
        }
        if width < 520. {
            panel
                .child(inputs)
                .child(row().justify_end().child(buttons))
        } else {
            panel.child(inputs.child(buttons))
        }
    }

    fn feedback(&self) -> Option<Stateful<Div>> {
        let error = self.error.as_ref().or(self.offline.as_ref());
        let notice = error.or_else(|| {
            if self.page == Page::Chat {
                None
            } else {
                self.notice.as_ref()
            }
        })?;
        Some(
            div()
                .id("notice")
                .max_h(px(68.))
                .overflow_y_scroll()
                .flex_none()
                .px_3()
                .py_2()
                .text_color(rgb(if error.is_some() { RED } else { MINT }))
                .bg(rgb(PANEL))
                .rounded_md()
                .child(notice.clone()),
        )
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.finish_jump();
        // The native window switcher should reflect the active page and any
        // pending decision, without exposing message content or work titles.
        let page = match self.page {
            Page::Chat => "会话",
            Page::Scopes => "选择范围",
            Page::Board => "工作台",
            Page::Plan => "共享计划",
        };
        let state = if self.sending {
            Some("处理中")
        } else if self.offline.is_some() {
            Some("重连中")
        } else if self.error.is_some() {
            Some("需处理")
        } else if let Some(redo) = self.shown.pending_redo()
            && self
                .shown
                .plan
                .as_ref()
                .is_some_and(|p| p.status == PlanStatus::Draft)
        {
            Some(if redo { "待重做" } else { "待撤销" })
        } else {
            self.shown
                .plan
                .as_ref()
                .map(|plan| plan_status(plan.status, self.shown.confirm))
        };
        let mut title = format!("mcbtodo · {page}");
        if let Some(state) = state {
            title.push_str(" · ");
            title.push_str(state);
        }
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let width = window.viewport_size().width.to_f64() as f32;
        let height = window.viewport_size().height.to_f64() as f32;
        self.fit_sets(width);
        let mut body = column().flex_1().overflow_hidden();

        if self.offline.is_some() {
            body = body.child(
                row()
                    .flex_wrap()
                    .child(caption("连接已中断，保留上次内容和未发送的输入。"))
                    .child(
                        button("reconnect", "重新连接  F5")
                            .on_click(cx.listener(|app, _, w, cx| app.reconnect(w, cx))),
                    ),
            );
        }
        if self.page == Page::Chat {
            body = body.child(self.dialogue(width, height, cx));
        } else if self.page == Page::Scopes {
            body = body.child(self.scopes(width, height, cx));
            if let Some(note) = self.feedback() {
                body = body.child(note);
            }
        } else {
            if self.page == Page::Board {
                body = body.child(self.workspace(width, (height - 60.).max(160.), cx));
            } else {
                body = body.child(self.plan(width, cx));
            }
            if (self.page != Page::Board || self.error.is_some() || self.offline.is_some())
                && let Some(note) = self.feedback()
            {
                body = body.child(note);
            }
            if self.page == Page::Plan
                && let Some(form) = &self.form
            {
                body = body.child(self.edit_form(form, width, cx));
            }
        }
        let mut root = column()
            .key_context(if self.palette.is_some() {
                "DailyPalette"
            } else if self.nav.shift.is_some() {
                "DailyReschedule"
            } else if self.page == Page::Scopes {
                if self.room.editing() {
                    "DailyScopeEditor"
                } else {
                    "DailyDesk DailyScopes"
                }
            } else if self.page == Page::Chat {
                "DailyDesk DailyChat"
            } else if self.page == Page::Plan && self.form.is_none() {
                "DailyDesk DailyPlan"
            } else if self.page == Page::Board && self.form.is_none() && !self.nav.finding {
                "DailyDesk DailyBoard"
            } else {
                CONTEXT
            })
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Noto Sans CJK SC")
            .text_size(px(14.))
            .capture_action(cx.listener(|app, _: &MarkAll, _, cx| {
                cx.stop_propagation();
                app.mark_all(cx)
            }))
            .capture_action(cx.listener(|app, _: &Today, w, cx| {
                cx.stop_propagation();
                app.perform(Task::Today, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &FollowUp, w, cx| {
                cx.stop_propagation();
                app.jump_related(true, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &FollowDown, w, cx| {
                cx.stop_propagation();
                app.jump_related(false, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &OpenPanel, w, cx| {
                cx.stop_propagation();
                app.open_panel(Panel::Actions, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &Guide, w, cx| {
                cx.stop_propagation();
                app.open_panel(Panel::Guide, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &EditLog, w, cx| {
                cx.stop_propagation();
                app.open_panel(Panel::Log, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &Previous, w, cx| {
                cx.stop_propagation();
                app.travel(true, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &NextPage, w, cx| {
                cx.stop_propagation();
                app.travel(false, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &Dismiss, w, cx| {
                cx.stop_propagation();
                app.dismiss_palette(w, cx)
            }))
            .capture_action(cx.listener(|app, _: &PickPrev, _, cx| {
                cx.stop_propagation();
                app.step_command(-1, cx)
            }))
            .capture_action(cx.listener(|app, _: &PickNext, _, cx| {
                cx.stop_propagation();
                app.step_command(1, cx)
            }))
            .capture_action(cx.listener(|app, _: &RepeatEdit, w, cx| {
                cx.stop_propagation();
                app.perform(Task::Redo, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &RevertEdit, w, cx| {
                cx.stop_propagation();
                app.perform(Task::Undo, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &AcceptMenu, w, cx| {
                cx.stop_propagation();
                app.apply_command(w, cx)
            }))
            .on_action(cx.listener(|app, _: &Exit, _, cx| {
                if app.can_close(cx) {
                    cx.quit();
                }
            }))
            .capture_action(cx.listener(|app, _: &Reconnect, w, cx| {
                if app.offline.is_some() {
                    app.reconnect(w, cx)
                } else if app.page == Page::Board && app.form.is_none() && !app.nav.finding {
                    app.set_mode(Mode::Day, w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Find, w, cx| app.find(w, cx)))
            .on_key_down(cx.listener(|app, event: &gpui_kit::KeyDownEvent, w, cx| {
                if app.palette.is_some() {
                    return;
                }
                if !event.keystroke.modifiers.modified()
                    && !event.is_held
                    && !(app.page == Page::Scopes && app.room.editing())
                    && !app.sending
                    && app.form.is_none()
                    && !app.nav.finding
                {
                    let key = event.keystroke.key.as_str();
                    if key == "f2" {
                        app.toggle_sets(w, cx);
                        return;
                    }
                    if app.page == Page::Scopes {
                        app.scope_key(key, w, cx);
                        return;
                    }
                }
                if app.page == Page::Plan
                    && app.form.is_none()
                    && !app.sending
                    && app.offline.is_none()
                    && !event.is_held
                    && !event.keystroke.modifiers.modified()
                {
                    app.plan_key(&event.keystroke.key, w, cx);
                    return;
                }
                if event.is_held
                    || event.keystroke.modifiers.modified()
                    || app.nav.finding
                    || app.form.is_some()
                    || app.page != Page::Board
                    || app.sending
                    || app.offline.is_some()
                {
                    return;
                }
                if app.nav.shift.is_some() {
                    if event.keystroke.key == "escape" {
                        app.nav.shift = None;
                        cx.notify();
                    } else {
                        app.shift_key(&event.keystroke.key, w, cx);
                    }
                    return;
                }
                if event.keystroke.key == "v" && !matches!(app.nav.mode, Mode::Day | Mode::Items) {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if app.nav.multi {
                    if let Ok(digit @ 0..=9) = key.parse::<usize>() {
                        app.nav.repeat = (app.nav.repeat * 10 + digit).min(999);
                        cx.notify();
                        return;
                    }
                    if key == "m" {
                        app.shift_selection(w, cx);
                        return;
                    }
                    if key != "j" && key != "k" {
                        app.nav.repeat = 0;
                    }
                }
                if (app.nav.multi
                    || !matches!(app.nav.calendar_details, navigation::CalendarDetails::Work))
                    && matches!(
                        event.keystroke.key.as_str(),
                        "t" | "m" | "x" | "d" | "n" | "e"
                    )
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "space" if !app.nav.multi => app.open_panel(Panel::Actions, w, cx),
                    "o" | "a" => app.perform(Task::Add, w, cx),
                    "e" => app.perform(Task::Rename, w, cx),
                    "t" | "m" => app.perform(Task::Schedule, w, cx),
                    "d" => app.perform(Task::Due, w, cx),
                    "n" => app.perform(Task::Unschedule, w, cx),
                    "u" => app.perform(Task::Undo, w, cx),

                    "enter" if app.nav.multi => app.schedule_selection(w, cx),
                    "enter" => app.perform(Task::Details, w, cx),
                    "f4" => app.details(w, cx),
                    "f6" => app.perform(Task::Week, w, cx),
                    "f7" => app.perform(Task::Month, w, cx),
                    "f8" => app.perform(Task::Items, w, cx),
                    "f9" => app.perform(Task::Graph, w, cx),
                    "/" => app.find(w, cx),
                    "j" | "k" if app.nav.multi => {
                        app.extend_selection(if key == "j" { 1 } else { -1 }, cx)
                    }
                    "up" | "k" if matches!(app.nav.mode, Mode::Day | Mode::Items) => {
                        app.move_selection(-1, cx)
                    }
                    "down" | "j" if matches!(app.nav.mode, Mode::Day | Mode::Items) => {
                        app.move_selection(1, cx)
                    }
                    "v" if app.shown.can_write_work() => {
                        app.toggle_selection(cx);
                    }
                    "space" if app.nav.multi => {
                        if let Some(id) = app.shown.focus {
                            app.mark(id, cx);
                        }
                    }
                    "h" | "left" => app.shift_day(-1, false, w, cx),
                    "l" | "right" => app.shift_day(1, false, w, cx),
                    "x" if app.shown.can_write_work()
                        && app.selected().is_some_and(|r| r.ready) =>
                    {
                        app.completing
                            .get_or_insert_with(|| DraftContext::new(&app.shown));
                    }
                    _ => {}
                }
            }))
            // Act on release so holding X cannot complete the next focused row.
            .on_key_up(cx.listener(|app, event: &gpui_kit::KeyUpEvent, w, cx| {
                if event.keystroke.key == "x"
                    && let Some(target) = app.completing.take()
                    && target == DraftContext::new(&app.shown)
                    && !app.nav.multi
                    && !app.nav.finding
                    && matches!(app.nav.calendar_details, navigation::CalendarDetails::Work)
                    && !event.keystroke.modifiers.modified()
                    && app.page == Page::Board
                    && app.form.is_none()
                    && app.offline.is_none()
                    && app.shown.can_write_work()
                    && app.selected().is_some_and(|r| r.ready)
                {
                    app.submit("/done".into(), Source::Button, w, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ReviewPlan, w, cx| {
                if !app.shown.confirm
                    && app.shown.can_decide()
                    && app
                        .shown
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.issues.is_empty() && p.status != PlanStatus::Undone)
                {
                    app.submit("/review".into(), Source::Button, w, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ConfirmPlan, w, cx| {
                if app.shown.confirm && app.shown.can_decide() {
                    app.submit("/confirm".into(), Source::Button, w, cx);
                }
            }))
            .capture_action(cx.listener(|app, _: &NewConversation, w, cx| {
                cx.stop_propagation();
                app.new_conversation(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &ScopeSave, w, cx| {
                cx.stop_propagation();
                app.save_room(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Compose, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Chat, w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Plans, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Plan, w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Scopes, w, cx| {
                cx.stop_propagation();
                app.room.home();
                app.navigate(Page::Scopes, w, cx);
            }))
            .on_action(cx.listener(|app, _: &ScopePrev, _, cx| app.room_step(-1, cx)))
            .on_action(cx.listener(|app, _: &ScopeNext, _, cx| app.room_step(1, cx)))
            .on_action(cx.listener(|app, _: &ScopeEnter, w, cx| app.enter_room(w, cx)))
            .capture_action(cx.listener(|app, _: &Back, w, cx| {
                cx.stop_propagation();
                if matches!(app.page, Page::Board | Page::Plan) && app.form.is_some() {
                    app.cancel_form(w, cx);
                } else if app.page == Page::Chat && app.live.is_some() {
                    app.stop_reply(cx);
                } else if app.page == Page::Chat && app.dismiss_chat_controls(w, cx) {
                } else if app.page == Page::Chat && app.conversations_open {
                    app.activate(Page::Chat, w, cx);
                } else if app.page == Page::Scopes && app.dismiss_room(w, cx) {
                } else if app.shown.confirm && matches!(app.page, Page::Plan | Page::Chat) {
                    app.submit("/cancel".into(), Source::Button, w, cx);
                } else if app.page == Page::Board && app.nav.finding {
                    app.nav.finding = false;
                    app.nav.query.clear();
                    app.nav.reset_focus(&mut app.shown);
                    w.focus(&app.focus, cx);
                    cx.notify();
                } else if app.page == Page::Board && app.nav.multi {
                    app.nav.clear_marks();
                    cx.notify();
                } else if app.page == Page::Board && app.nav.compact_details {
                    app.nav.compact_details = false;
                    cx.notify();
                } else {
                    app.error = None;
                    app.notice = None;
                    app.navigate(Page::Board, w, cx);
                }
            }))
            .capture_action(cx.listener(|app, _: &HistoryUp, w, cx| {
                if app.page == Page::Board {
                    app.shift_day(-1, false, w, cx)
                } else if app.page == Page::Chat {
                    app.scroll_history(1., cx)
                }
            }))
            .capture_action(cx.listener(|app, _: &HistoryDown, w, cx| {
                if app.page == Page::Board {
                    app.shift_day(1, false, w, cx)
                } else if app.page == Page::Chat {
                    app.scroll_history(-1., cx)
                }
            }))
            .child(if self.page == Page::Scopes && self.room.editing() {
                row()
                    .px_4()
                    .flex_none()
                    .h(px(60.))
                    .child(icon(Icon::Edit, BLUE))
                    .child("编辑工作环境")
                    .child(div().flex_1())
                    .child(caption("Ctrl ↵ 保存    Esc 取消"))
            } else {
                self.header(width, cx)
            })
            .child(body);
        if let Some((from, to)) = self.nav.shift {
            root = root.child(self.date_picker(from, to, width, height, cx));
        }
        if self.palette.is_some() {
            root = root.child(self.command_panel(width, height, cx));
        }
        root
    }
}
