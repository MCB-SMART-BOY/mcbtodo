//! Daily workbench and plan editor. Conversation has its own page and input.
mod agenda;
mod calendar;
pub(super) mod canvas;
mod editor;
pub(super) use mcbtodo_client::desk::place_block;
mod chat;
pub(super) use chat::{ChatPanels, ModelPicker};
mod settings;
pub(super) use settings::Settings;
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
mod shell;
use super::*;
use crate::components::*;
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

fn command(label: &str, text: impl Into<String>, cx: &mut Context<Workbench>) -> Stateful<Div> {
    let text = text.into();
    button(text.clone(), label).on_click(cx.listener(move |app, _, window, cx| {
        app.submit(text.clone(), Source::Button, window, cx);
    }))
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
        label = if desk
            .view
            .rows
            .iter()
            .any(|r| r.item.id != id && r.item.title == name)
        {
            format!("「{name}」  #{short}   {slot}", short = &key[..8])
        } else {
            format!("「{name}」  {slot}")
        };
    }
    format!("「{}」与 {label}", row.item.title)
}

impl Workbench {
    // The directory belongs to the Scope. The active review and pending
    // confirmation belong only to the window that made that choice.
    fn has_pending_plan(&self) -> bool {
        self.shown
            .plan
            .as_ref()
            .is_some_and(|p| p.status == PlanStatus::Draft)
            || self
                .shown
                .plans
                .iter()
                .any(|p| p.status == PlanStatus::Draft)
    }

    fn toggle_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Review {
            self.close_review(w, cx);
        } else {
            self.navigate(Page::Review, w, cx);
        }
    }

    fn change_view_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let mode = match key {
            "f5" => Mode::Day,
            "f6" => Mode::Week,
            "f7" => Mode::Month,
            "f8" => Mode::Items,
            "f9" => Mode::Graph,
            "f10" => Mode::Canvas,
            _ => return false,
        };
        self.set_mode(mode, w, cx);
        true
    }
    fn feedback(&self) -> Option<Stateful<Div>> {
        let error = self
            .error
            .as_ref()
            .or_else(|| self.offline.as_ref().filter(|_| !self.lost_access()));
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
                .text_color(rgb(if error.is_some() {
                    colors().red
                } else {
                    colors().mint
                }))
                .bg(rgb(colors().panel))
                .rounded_md()
                .child(notice.clone()),
        )
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_chat_options(cx);
        self.finish_jump();
        // The native window switcher should reflect the active page and any
        // pending decision, without exposing message content or work titles.
        let page = match self.page {
            Page::Chat => "会话",
            Page::Scopes if self.room.is_journal() => "手账",
            Page::Scopes => "选择范围",
            Page::Board => "工作台",
            Page::Review => "共享计划",
        };
        let state = if self.sending {
            Some("处理中")
        } else if self.lost_access() {
            Some("无访问权限")
        } else if self.offline.is_some() {
            Some("重连中")
        } else if self.shown.pending_completion().is_some() {
            Some("待核对")
        } else if self.shown.completion_needs_refresh() {
            Some("刷新中")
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
                .or_else(|| self.has_pending_plan().then_some("草案"))
        };
        let page = if self.settings.is_some() {
            "设置"
        } else {
            page
        };
        let mut title = format!("mcbtodo · {page}");
        if let Some(state) = state {
            title.push_str(" · ");
            title.push_str(state);
        }
        if !self.lost_access() {
            title.push_str(" — ");
            title.push_str(&scope_caption(&self.shown, self.shown.scope));
        }
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        if self.lost_access() {
            // Keep drafts in this window while the reader reauthenticates,
            // without showing work, settings, the scope name or cached chat.
            let mut cover = window_content()
                .key_context(CONTEXT)
                .track_focus(&self.focus)
                .on_action(cx.listener(|app, _: &Reconnect, w, cx| app.reconnect(w, cx)))
                .on_action(cx.listener(|app, _: &Exit, w, cx| {
                    if app.can_close(cx) {
                        w.remove_window();
                    }
                }))
                .child(self.connection_banner(cx));
            if self.room.unsaved(cx) && !self.sending {
                cover = cover.child(
                    button("discard-and-quit", "放弃当前未保存的修改并退出")
                        .on_click(cx.listener(|_, _, w, _| w.remove_window())),
                );
            }
            return cover;
        }
        let width = window.viewport_size().width.to_f64() as f32;
        let height = window.viewport_size().height.to_f64() as f32;
        if let Some(settings) = &self.settings {
            return self.settings_view(settings, width, height, cx);
        }
        let body = self.surface(width, height, window, cx);
        let mut root = window_content()
            .relative()
            .key_context(if self.scope_picker {
                "DailyScopePicker"
            } else if self.palette.is_some() || self.model_picker.is_some() {
                "DailyPalette"
            } else if self.nav.shift.is_some() {
                "DailyReschedule"
            } else if self.page == Page::Scopes
                && self.form.as_ref().is_none_or(|f| f.page != self.page)
            {
                if self.room.editing() {
                    "DailyScopeEditor"
                } else {
                    "DailyDesk DailyScopes"
                }
            } else if self.page == Page::Chat {
                "DailyDesk DailyChat"
            } else if self.page == Page::Review && self.form.is_none() {
                "DailyDesk DailyPlan"
            } else if self.page == Page::Board && self.form.is_none() && !self.nav.finding {
                "DailyDesk DailyBoard"
            } else {
                CONTEXT
            })
            .track_focus(&self.focus)
            .capture_action(cx.listener(|app, _: &OpenSettings, w, cx| {
                cx.stop_propagation();
                app.open_preferences(w, cx);
            }))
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
                if app.model_picker.is_some() {
                    app.dismiss_chat_controls(w, cx);
                } else {
                    app.dismiss_palette(w, cx)
                }
            }))
            .capture_action(cx.listener(|app, _: &PickPrev, _, cx| {
                cx.stop_propagation();
                if app.model_picker.is_some() {
                    app.step_model(-1, cx)
                } else {
                    app.step_command(-1, cx)
                }
            }))
            .capture_action(cx.listener(|app, _: &PickNext, _, cx| {
                cx.stop_propagation();
                if app.model_picker.is_some() {
                    app.step_model(1, cx)
                } else {
                    app.step_command(1, cx)
                }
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
                if app.model_picker.is_some() {
                    app.accept_model(w, cx)
                } else {
                    app.apply_command(w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &SpawnView, w, cx| app.perform(Task::NewWindow, w, cx)))
            .on_action(
                cx.listener(|app, _: &ChangeAppearance, w, cx| app.perform(Task::Theme, w, cx)),
            )
            .on_action(cx.listener(|app, _: &Exit, w, cx| {
                if app.can_close(cx) {
                    w.remove_window();
                }
            }))
            .capture_action(cx.listener(|app, _: &Reconnect, w, cx| {
                if app.offline.is_some() {
                    app.reconnect(w, cx)
                } else if matches!(app.page, Page::Board | Page::Review)
                    && app.form.is_none()
                    && !app.nav.finding
                {
                    app.set_mode(Mode::Day, w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Find, w, cx| app.find(w, cx)))
            .on_key_down(cx.listener(|app, event: &gpui_kit::KeyDownEvent, w, cx| {
                if app.scope_picker {
                    let key = event.keystroke.key.as_str();
                    match key {
                        "up" | "k" => app.move_scope(-1, cx),
                        "down" | "j" => app.move_scope(1, cx),
                        "escape" => app.dismiss_scopes(w, cx),
                        "enter" => app.pick_scope(app.picker_scope, w, cx),
                        _ => {}
                    }
                    return;
                }
                if app.palette.is_some() || app.model_picker.is_some() {
                    return;
                }
                // A row menu owns keyboard input until it returns focus to the board.
                if app.page == Page::Board && !app.focus.is_focused(w) {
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
                        if !app.change_view_key(key, w, cx) {
                            app.scope_key(key, w, cx);
                        }
                        return;
                    }
                }
                if app.page == Page::Review
                    && !app.review_picker
                    && app.form.is_none()
                    && !app.sending
                    && app.offline.is_none()
                    && !event.is_held
                    && !event.keystroke.modifiers.modified()
                {
                    if !app.change_view_key(&event.keystroke.key, w, cx) {
                        app.plan_key(&event.keystroke.key, w, cx);
                    }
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
                if app.change_view_key(&event.keystroke.key, w, cx) {
                    return;
                }
                if app.nav.multi
                    && !matches!(app.nav.mode, Mode::Day | Mode::Items)
                    && matches!(
                        event.keystroke.key.as_str(),
                        "j" | "k" | "enter" | "m" | "space"
                    )
                {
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
                    app.complete_selection(w, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ReviewPlan, w, cx| {
                if !app.review_picker
                    && !app.shown.confirm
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
                if !app.review_picker && app.shown.confirm && app.shown.can_decide() {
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
            .capture_action(cx.listener(|app, _: &ChooseModel, w, cx| {
                cx.stop_propagation();
                app.open_model_picker(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Compose, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Chat, w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Plans, w, cx| {
                cx.stop_propagation();
                app.toggle_review(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &PickScope, w, cx| {
                cx.stop_propagation();
                app.open_scopes(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Scopes, w, cx| {
                cx.stop_propagation();
                app.manage_scopes(w, cx);
            }))
            .on_action(cx.listener(|app, _: &ScopePrev, w, cx| app.room_step(-1, w, cx)))
            .on_action(cx.listener(|app, _: &ScopeNext, w, cx| app.room_step(1, w, cx)))
            .on_action(cx.listener(|app, _: &ScopeEnter, w, cx| app.enter_room(w, cx)))
            .capture_action(cx.listener(|app, _: &Back, w, cx| {
                cx.stop_propagation();
                if cx.stop_active_drag(w) {
                    return;
                }
                if app.panels.drawer {
                    app.panels.drawer = false;
                    cx.notify();
                } else if app.form.as_ref().is_some_and(|form| form.page == app.page) {
                    app.cancel_form(w, cx);
                } else if app.page == Page::Chat
                    && let Some(left) = app.chat_drawer(w)
                {
                    app.toggle_chat_panel(left, w, cx);
                } else if app.page == Page::Chat && app.live.is_some() {
                    app.stop_reply(cx);
                } else if app.page == Page::Chat && app.dismiss_chat_controls(w, cx) {
                } else if app.page == Page::Scopes
                    && !app.room.editing()
                    && app.panels.journal_work.take().is_some()
                {
                    cx.notify();
                } else if app.page == Page::Scopes && app.dismiss_room(w, cx) {
                } else if app.page == Page::Review && app.review_picker {
                    app.review_picker = false;
                    cx.notify();
                } else if app.shown.confirm && matches!(app.page, Page::Review | Page::Chat) {
                    app.submit("/cancel".into(), Source::Button, w, cx);
                } else if app.page == Page::Board && app.nav.finding {
                    app.nav.finding = false;
                    app.nav.query.clear();
                    app.nav.reset_focus(&mut app.shown);
                    w.focus(&app.focus, cx);
                    cx.notify();
                } else if app.page == Page::Review {
                    app.close_review(w, cx);
                } else if app.page == Page::Board
                    && app.nav.mode == Mode::Canvas
                    && app.nav.canvas.clear()
                {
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
            .child(self.header(width, cx))
            .child(body);
        root = self.decorate(root, width, cx);
        if self.scope_picker {
            root = root.child(self.scope_menu(width, height, cx));
        }
        if let Some((from, to)) = self.nav.shift {
            root = root.child(self.date_picker(from, to, width, height, cx));
        }
        if self.palette.is_some() {
            root = root.child(self.command_panel(width, height, cx));
        }
        if let Some(picker) = &self.model_picker {
            root = root.child(self.model_overlay(picker, width, height, cx));
        }
        root
    }
}
