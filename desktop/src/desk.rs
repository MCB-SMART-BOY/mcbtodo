//! One in-flight request per window. Keep the last rendered observation while
//! the session is away on the background executor, including across reconnects.
mod commands;
mod forms;
mod layout;
mod navigation;
mod session;
mod travel;
mod ui;
use navigation::{Filter, Mode, Navigation};

use crate::{
    Opening,
    workspace_client::{Completion, CompletionState, Observation, WindowSession},
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyBinding, ScrollHandle, ScrollStrategy,
    UniformListScrollHandle, Window, actions,
    component::input::{InputEvent, InputState, Position, TextareaState},
};
use mcbtodo_client::model::{
    Edit, Id,
    edit::parse_block,
    planning::PlanStatus,
    workspace::{Row, TimeBlock},
};
use mcbtodo_client::{
    Pending,
    desk::{AgentSelection, Desk, DeskAction, Message},
};
use std::{collections::HashMap, time::Duration};

const CONTEXT: &str = "DailyDesk";
const BOARD: &str = "DailyBoard";
actions!(
    daily_desk,
    [
        AcceptMenu,
        Today,
        MarkAll,
        FollowUp,
        FollowDown,
        OpenPanel,
        Guide,
        EditLog,
        Previous,
        NextPage,
        Exit,
        SpawnView,
        ChangeAppearance,
        OpenSettings,
        Dismiss,
        PickPrev,
        PickNext,
        RepeatEdit,
        RevertEdit,
        Reconnect,
        Compose,
        Back,
        Plans,
        Scopes,
        PickScope,
        ScopePrev,
        ScopeNext,
        ScopeEnter,
        ScopeSave,
        NewConversation,
        ChooseModel,
        ReviewPlan,
        ConfirmPlan,
        HistoryUp,
        Find,
        HistoryDown
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", AcceptMenu, Some("DailyPalette")),
        KeyBinding::new("ctrl-shift-p", OpenPanel, Some(CONTEXT)),
        KeyBinding::new("f1", Guide, Some(CONTEXT)),
        KeyBinding::new("ctrl-h", EditLog, Some(CONTEXT)),
        KeyBinding::new("ctrl-o", Previous, Some(CONTEXT)),
        KeyBinding::new("ctrl-i", NextPage, Some(CONTEXT)),
        KeyBinding::new("alt-left", Previous, Some(CONTEXT)),
        KeyBinding::new("alt-right", NextPage, Some(CONTEXT)),
        KeyBinding::new("ctrl-q", Exit, Some("DailyPalette")),
        KeyBinding::new("escape", Dismiss, Some("DailyPalette")),
        KeyBinding::new("up", PickPrev, Some("DailyPalette")),
        KeyBinding::new("down", PickNext, Some("DailyPalette")),
        KeyBinding::new("shift-5", MarkAll, Some(BOARD)),
        KeyBinding::new("%", MarkAll, Some(BOARD)),
        KeyBinding::new("g d", FollowUp, Some(BOARD)),
        KeyBinding::new("g r", FollowDown, Some(BOARD)),
        KeyBinding::new("g g", Today, Some(BOARD)),
        KeyBinding::new("ctrl-g", Today, Some(BOARD)),
        KeyBinding::new("shift-u", RepeatEdit, Some(BOARD)),
        KeyBinding::new("shift-;", OpenPanel, Some(BOARD)),
        KeyBinding::new(":", OpenPanel, Some(BOARD)),
        KeyBinding::new("ctrl-z", RevertEdit, Some("DailyBoard")),
        KeyBinding::new("ctrl-y", RepeatEdit, Some("DailyBoard")),
        KeyBinding::new("ctrl-shift-z", RepeatEdit, Some("DailyBoard")),
        KeyBinding::new("ctrl-z", RevertEdit, Some("DailyPlan")),
        KeyBinding::new("ctrl-y", RepeatEdit, Some("DailyPlan")),
        KeyBinding::new("ctrl-shift-z", RepeatEdit, Some("DailyPlan")),
        KeyBinding::new("ctrl-z", RevertEdit, Some("DailyScopes")),
        KeyBinding::new("ctrl-y", RepeatEdit, Some("DailyScopes")),
        KeyBinding::new("ctrl-shift-z", RepeatEdit, Some("DailyScopes")),
        KeyBinding::new("ctrl-q", Exit, Some("DailyReschedule")),
        KeyBinding::new("ctrl-k", Find, Some(BOARD)),
        KeyBinding::new("ctrl-q", Exit, Some(CONTEXT)),
        KeyBinding::new("ctrl-w", Exit, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-n", SpawnView, Some(CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(CONTEXT)),
        KeyBinding::new("ctrl-,", Back, Some("DailySettings")),
        KeyBinding::new("ctrl-f", Find, Some("DailySettings")),
        KeyBinding::new("ctrl-k", Find, Some("DailySettings")),
        KeyBinding::new("up", PickPrev, Some("SettingsQuery")),
        KeyBinding::new("down", PickNext, Some("SettingsQuery")),
        KeyBinding::new("escape", Back, Some("DailySettings")),
        KeyBinding::new("alt-left", Back, Some("DailySettings")),
        KeyBinding::new("ctrl-q", Exit, Some("DailySettings")),
        KeyBinding::new("f5", Reconnect, Some("DailySettings")),
        KeyBinding::new("ctrl-w", Exit, Some("DailySettings")),
        KeyBinding::new("ctrl-shift-t", ChangeAppearance, Some("DailySettings")),
        KeyBinding::new("ctrl-shift-t", ChangeAppearance, Some(CONTEXT)),
        KeyBinding::new("f5", Reconnect, Some(CONTEXT)),
        KeyBinding::new("cmd-q", Exit, Some(CONTEXT)),
        KeyBinding::new("ctrl-l", Compose, Some(CONTEXT)),
        KeyBinding::new("c", Compose, Some(BOARD)),
        KeyBinding::new("s", Scopes, Some(BOARD)),
        KeyBinding::new("ctrl-s", Scopes, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-s", PickScope, Some(CONTEXT)),
        KeyBinding::new("ctrl-q", Exit, Some("DailyScopePicker")),
        KeyBinding::new("up", ScopePrev, Some("DailyScopes")),
        KeyBinding::new("down", ScopeNext, Some("DailyScopes")),
        KeyBinding::new("enter", ScopeEnter, Some("DailyScopes")),
        KeyBinding::new("ctrl-enter", ScopeSave, Some("DailyScopeEditor")),
        KeyBinding::new("escape", Back, Some("DailyScopeEditor")),
        KeyBinding::new("ctrl-q", Exit, Some("DailyScopeEditor")),
        KeyBinding::new("ctrl-n", NewConversation, Some("DailyChat")),
        KeyBinding::new("ctrl-shift-m", ChooseModel, Some("DailyChat")),
        KeyBinding::new("enter", ReviewPlan, Some("DailyPlan")),
        KeyBinding::new("ctrl-enter", ConfirmPlan, Some("DailyPlan")),
        KeyBinding::new("escape", Back, Some(CONTEXT)),
        KeyBinding::new("ctrl-b", Back, Some(CONTEXT)),
        KeyBinding::new("ctrl-p", Plans, Some(CONTEXT)),
        KeyBinding::new("pageup", HistoryUp, Some(CONTEXT)),
        KeyBinding::new("pagedown", HistoryDown, Some(CONTEXT)),
    ]);
}

struct Submission {
    transcript: bool,
    source: Source,
}

enum Source {
    Complete(Completion),
    DismissReceipt(Pending),
    Home,
    Travel(bool, Box<travel::Location>),
    OpenPlan(Id),
    Switch(Page, DeskAction),
    Slots(Vec<Id>, TimeBlock),
    Shift(Vec<Id>, i64),
    Chat(ComposerInput),
    Form(DeskAction),
    Button(DeskAction),
}

// Only explicit user text goes through the text parser. An implicit question
// carries the attachment decision separately from its body.
#[derive(Debug, PartialEq)]
enum ComposerInput {
    Text(String),
    Question { entered: String, focus: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Board,
    Review,
    Chat,
    Scopes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FormKind {
    Add,
    Rename,
    Due,
    Schedule,
    Slots,
    SetTitle(usize),
    SetDue(usize),
    SetSchedule(usize),
}

struct Form {
    page: Page,
    slots: Vec<Id>,
    caption: String,
    kind: FormKind,
    context: DraftContext,
    day: chrono::NaiveDate,
}

enum FormValue {
    Text(String),
    Due(Option<chrono::NaiveDate>),
    Time(String, String),
}

impl FormValue {
    // Replacing a prefilled timestamp by just HH:MM retains the plan row's date.
    fn anchor(&self, desk: &Desk) -> chrono::NaiveDate {
        if let Self::Time(s, _) = self {
            if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
                return t.with_timezone(&desk.zone).date_naive();
            }
            if let Some((date, _)) = s.split_once(['T', ' '])
                && let Ok(d) = date.parse()
            {
                return d;
            }
        }
        desk.view.date
    }
    fn schedule(desk: &Desk, block: Option<TimeBlock>) -> Self {
        let Some(block) = block else {
            return Self::Time("09:00".into(), "10:00".into());
        };
        let start = block.start.with_timezone(&desk.zone);
        let end = block.end.with_timezone(&desk.zone);
        let a = start.format("%F %H:%M").to_string();
        let b = end.format("%F %H:%M").to_string();
        // Only shorten the display if both instants survive the round trip.
        if !parse_block(&a, &b, desk.zone)
            .is_ok_and(|v| v.start_utc() == block.start && v.end_utc() == block.end)
        {
            return Self::Time(start.to_rfc3339(), end.to_rfc3339());
        }
        Self::Time(
            if start.date_naive() == desk.view.date {
                start.format("%H:%M").to_string()
            } else {
                a
            },
            if end.date_naive() == start.date_naive() {
                end.format("%H:%M").to_string()
            } else {
                b
            },
        )
    }
}

fn schedule_value(
    start: &str,
    end: &str,
    day: chrono::NaiveDate,
    zone: chrono_tz::Tz,
) -> Result<TimeBlock, String> {
    let start = if start.contains(['T', ' ']) {
        start.replace(' ', "T")
    } else {
        format!("{day}T{start}")
    };
    let end = end.replace(' ', "T");
    let span = parse_block(&start, &end, zone).map_err(|_| format!(
        "请填写有效的 {zone} 时间，如 09:30。结束应晚于开始，跨天请补全日期，夏令时重叠时需指定偏移。"
    ))?;
    Ok(TimeBlock {
        start: span.start_utc(),
        end: span.end_utc(),
    })
}

#[derive(Default)]
struct Unsent {
    form: Option<Form>,
    field: String,
    end: String,
}

// Input follows a particular conversation, even when a different thread
// in the same Scope becomes active. Business forms still follow their Scope.
#[derive(Default)]
struct ComposerDrafts(HashMap<(Id, Id), (String, Option<DraftContext>)>);

impl ComposerDrafts {
    fn exchange(
        &mut self,
        old: (Id, Id),
        new: (Id, Id),
        text: String,
        observed: Option<DraftContext>,
    ) -> (String, Option<DraftContext>) {
        if !text.is_empty() {
            self.0.insert(old, (text, observed));
        }
        self.0.remove(&new).unwrap_or_default()
    }
}

struct LiveReply {
    prompt: String,
    message: Option<Message>,
    approval: Option<u64>,
    stopping: bool,
    quit_when_done: bool,
    _poll: gpui_kit::Task<()>,
}

// Multiline inputs reset to the beginning on set_value and replace_all.
// GPUI's cursor API counts characters within the current line.
fn end_of_input(text: &str) -> Position {
    let (line, tail) = text.split('\n').enumerate().last().unwrap_or_default();
    Position::new(line as u32, tail.chars().count() as u32)
}

/// A line of text can address the selected work implicitly or a plan by
/// position. Never let a refresh retarget an unfinished line silently.
#[derive(Debug, PartialEq, Eq)]
struct DraftContext {
    seen: Observation,
    focus: Option<Id>,
    agent: String,
    model: Option<(String, bool)>,
    endpoint: Option<String>,
    service: Option<Id>,
    drafting: bool,
    plan: Option<(Id, String)>,
}

impl DraftContext {
    fn new(desk: &Desk) -> Self {
        Self {
            seen: Observation::capture(desk),
            focus: desk.focus,
            agent: desk.agent_name().into(),
            model: desk
                .active_model()
                .map(|(id, personal)| (id.into(), personal)),
            endpoint: desk.active_endpoint().map(str::to_owned),
            service: desk.active_service_id(),
            drafting: desk.drafting(),
            plan: desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        }
    }

    fn stale(&self, desk: &Desk, input: &ComposerInput) -> bool {
        if input.asks() && !input.shares_focus() {
            return self.agent != desk.agent_name()
                || self.endpoint.as_deref() != desk.active_endpoint()
                || self.service != desk.active_service_id()
                || !self.seen.same_scope(desk)
                || self
                    .model
                    .as_ref()
                    .map(|(id, personal)| (id.as_str(), *personal))
                    != desk.active_model();
        }
        (input.asks() || input.entered().trim_start().starts_with('/')) && self != &Self::new(desk)
    }
}

pub struct Workbench {
    trail: travel::Trail,
    palette: Option<ui::Palette>,
    command_input: Entity<InputState>,
    session: WindowSession,
    shown: Desk,
    nav: Navigation,
    week_scroll: ScrollHandle,
    search: Entity<InputState>,
    page: Page,
    window_title: String,
    unsent: HashMap<Id, Unsent>,
    picker_scope: Id,
    scope_picker: bool,
    review_picker: bool,
    room: ui::scopes::Room,
    scope_scroll: UniformListScrollHandle,
    focus: FocusHandle,
    completing: Option<DraftContext>,
    form: Option<Form>,
    field: Entity<InputState>,
    end: Entity<InputState>,
    notice: Option<String>,
    recent_edit: Option<(String, u64, std::time::Instant)>,
    draft: Option<DraftContext>,
    input: Entity<TextareaState>,
    history: ScrollHandle,
    follow_latest: bool,
    chat_panels: ui::ChatPanels,
    panels: layout::Panels,
    chat_details: bool,
    chat_share: Option<(Id, DraftContext)>,
    chat_rename: Option<Entity<InputState>>,
    settings: Option<ui::Settings>,
    chat_options: crate::appearance::Preferences,
    preference_layers: crate::appearance::layers::ChatPreferences,
    model_picker: Option<ui::ModelPicker>,
    tool_overrides: std::collections::HashSet<(Id, usize, String)>,
    drafts: ComposerDrafts,
    live: Option<LiveReply>,
    sending: bool,
    checking: Option<Pending>,
    read_denied: bool,
    queued: Option<Submission>,
    error: Option<String>,
    offline: Option<String>,
    reconnect: bool,
}

impl Workbench {
    pub fn new(
        mut desk: Desk,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut nav = Navigation {
            hide_details: true,
            ..Default::default()
        };
        if opening.review {
            nav.mode = Mode::Items;
            nav.filter = Filter::Review;
        }
        nav.reset_focus(&mut desk);
        let command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索操作，或输入 date +2d"));
        cx.subscribe_in(
            &command_input,
            window,
            |app: &mut Self, input, event: &InputEvent, w, cx| match event {
                InputEvent::Change => {
                    app.filter_commands(input.read(cx).value().to_string(), w, cx)
                }
                InputEvent::PressEnter { .. } => app.apply_command(w, cx),
                _ => {}
            },
        )
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索工作项"));
        cx.subscribe_in(
            &search,
            window,
            |app: &mut Self, input, event: &InputEvent, w, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().trim().to_lowercase();
                    if !app.nav.finding || app.nav.query == query {
                        return;
                    }
                    app.nav.query = query;
                    app.nav.reset_focus(&mut app.shown);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    app.nav.finding = false;
                    w.focus(&app.focus, cx);
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        let mut preference_layers = crate::appearance::layers::ChatPreferences::default();
        let chat_options = preference_layers.sync(&desk);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .submit_on_enter(!chat_options.ctrl_enter)
                .placeholder("写下想法或问题…")
        });
        let focus = cx.focus_handle();
        let field = cx.new(|cx| InputState::new(window, cx));
        let end = cx.new(|cx| InputState::new(window, cx));
        if opening.chat {
            input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&focus, cx);
        }
        for entry in [&field, &end] {
            cx.subscribe_in(
                entry,
                window,
                |app: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => app.save_form(window, cx),
                    InputEvent::Change if app.form.is_some() => {
                        cx.notify();
                    }
                    InputEvent::Focus
                        if app.form.as_ref().is_some_and(|form| form.kind.schedule()) =>
                    {
                        input.update(cx, |s, cx| s.select_all(window, cx));
                    }
                    _ => {}
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &input,
            window,
            |app: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } if *secondary || !app.chat_options.ctrl_enter => {
                    app.submit_chat(input.read(cx).value().to_string(), window, cx)
                }
                InputEvent::Change => {
                    if input.read(cx).value().is_empty() {
                        app.draft = None;
                    } else if app.draft.is_none() {
                        app.draft = Some(DraftContext::new(&app.shown));
                    }
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update_in(cx, |app, window, cx| {
                        if let Some((label, seq, at)) = &app.recent_edit
                            && (at.elapsed() >= Duration::from_secs(6)
                                || *seq != app.shown.view.cursor.seq)
                        {
                            if app.notice.as_ref() == Some(label) {
                                app.notice = None;
                                cx.notify();
                            }
                            app.recent_edit = None;
                        }
                        app.request(None, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |app, cx| app.can_close(cx)).unwrap_or(true)
        });
        Self {
            unsent: HashMap::new(),
            picker_scope: desk.scope,
            scope_picker: false,
            review_picker: false,
            room: Default::default(),
            scope_scroll: Default::default(),
            session: WindowSession::new(desk.clone()),
            notice: desk.completion_notice().map(str::to_owned),
            shown: desk,
            nav,
            week_scroll: Default::default(),
            search,
            window_title: String::new(),
            page: if opening.chat {
                Page::Chat
            } else {
                Page::Board
            },
            field,
            end,
            focus,
            completing: None,
            form: None,
            recent_edit: None,
            draft: None,
            input,
            history: ScrollHandle::new(),
            follow_latest: true,
            chat_panels: ui::ChatPanels::with_context(chat_options.show_context),
            panels: Default::default(),
            chat_details: false,
            chat_share: None,
            chat_rename: None,
            settings: None,
            chat_options,
            preference_layers,
            model_picker: None,
            tool_overrides: Default::default(),
            drafts: ComposerDrafts::default(),
            live: None,
            trail: travel::Trail::default(),
            palette: None,
            command_input,
            queued: None,
            sending: false,
            checking: None,
            read_denied: false,
            error: None,
            offline: None,
            reconnect: false,
        }
    }

    fn select(&mut self, id: Id, cx: &mut Context<Self>) {
        if !self.sending && self.form.is_none() {
            self.shown.focus = Some(id);
            self.nav.calendar_details = navigation::CalendarDetails::Work;
            self.notice = None;
            cx.notify();
        }
    }

    fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.room.editing() {
            return;
        }
        if self.shown.confirm && matches!(page, Page::Board | Page::Scopes) {
            self.submit(Source::Switch(page, DeskAction::Cancel), window, cx);
            return;
        }
        if self.page != page {
            self.notice = None;
            self.remember();
        }
        self.activate(page, window, cx);
    }
    fn activate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.form
            && matches!(page, Page::Board | Page::Review)
            && page != form.page
        {
            self.page = form.page;
            self.error = Some("请先保存当前编辑，或按 Esc 取消。".into());
            self.field.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        }
        self.panels.drawer = false;
        self.completing = None;
        if self.page == Page::Chat {
            self.dismiss_chat_controls(window, cx);
            self.chat_share = None;
        }
        self.scope_picker = false;
        self.review_picker = false;
        self.page = page;
        if matches!(page, Page::Board | Page::Review) && self.nav.mode == Mode::Canvas {
            self.refresh_room(window, cx);
        }
        self.nav.finding = false;
        if page == Page::Chat {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            self.follow_latest = true;
        } else if page == Page::Scopes {
            window.focus(&self.focus, cx);
            self.picker_scope = self.shown.scope;
            self.move_scope(0, cx);
            self.refresh_room(window, cx);
        } else if self.form.is_some() {
            self.field.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn close_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if self.form.is_some() {
            self.cancel_form(w, cx);
        }
        self.navigate(Page::Board, w, cx);
    }

    fn move_scope(&mut self, by: isize, cx: &mut Context<Self>) {
        let scopes = &self.shown.scopes;
        if scopes.is_empty() {
            return;
        }
        let index = scopes
            .iter()
            .position(|s| s.id == self.picker_scope)
            .unwrap_or(0)
            .saturating_add_signed(by)
            .min(scopes.len() - 1);
        self.picker_scope = scopes[index].id;
        self.scope_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose_scope(&mut self, id: Id, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.scope_picker = false;
        if id == self.shown.scope {
            self.navigate(page, window, cx);
        } else {
            self.submit(Source::Switch(page, DeskAction::Scope(id)), window, cx);
        }
    }

    fn has_draft(&self, scope: Id) -> bool {
        self.unsent.contains_key(&scope) || self.drafts.0.keys().any(|(s, _)| *s == scope)
    }

    fn swap_drafts(&mut self, next: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_chat_controls(window, cx);
        self.chat_share = None;
        self.tool_overrides.clear();
        let input = self.input.read(cx).value().to_string();
        let (text, draft) = self.drafts.exchange(
            (self.shown.scope, self.shown.conversation_id()),
            (next.scope, next.conversation_id()),
            input,
            self.draft.take(),
        );
        self.input.update(cx, |s, cx| {
            let end = end_of_input(&text);
            s.set_value(text, window, cx);
            if self.page == Page::Chat {
                s.set_cursor_position(end, window, cx);
            }
        });
        self.draft = draft;
        self.follow_latest = true;
        if next.scope == self.shown.scope {
            return;
        }
        if self.form.is_some() {
            self.unsent.insert(
                self.shown.scope,
                Unsent {
                    form: self.form.take(),
                    field: self.field.read(cx).value().to_string(),
                    end: self.end.read(cx).value().to_string(),
                },
            );
        }
        let saved = self.unsent.remove(&next.scope).unwrap_or_default();
        self.form = saved.form;
        self.panels.fold_form = false;
        self.panels.journal_work = None;
        if let Some(i) = next.scopes.iter().position(|s| s.id == next.scope) {
            self.panels.tree.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        if let Some(form) = &self.form
            && !form.slots.is_empty()
        {
            self.nav.marked = form.slots.clone();
            self.nav.multi = true;
        }
        self.field
            .update(cx, |s, cx| s.set_value(saved.field, window, cx));
        self.end
            .update(cx, |s, cx| s.set_value(saved.end, window, cx));
        self.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::{
        planning::{DayPlan, PlanStatus},
        workspace::{Cursor, Scope, View},
    };

    fn desk() -> Desk {
        let view = View {
            cursor: Cursor {
                root: Id::from_u128(1),
                epoch: Id::from_u128(2),
                seq: 3,
                digest: String::new(),
            },
            date: "2026-12-19".parse().unwrap(),
            timezone: "UTC".into(),
            rows: vec![],
        };
        Desk::from_view("socket".into(), "vault".into(), chrono_tz::UTC, None, view)
    }

    #[test]
    fn selected_completion_needs_no_command_or_transcript() {
        let mut desk = desk();
        assert!(Submission::completion(&desk).is_none());
        desk.focus = Some(Id::from_u128(5));
        let request = Submission::completion(&desk).unwrap();
        assert!(matches!(request.source, Source::Complete(_)));
        assert!(!request.transcript);
    }

    #[test]
    fn form_targets_keep_literal_titles_plan_offsets_and_calendar_dates() {
        let desk = desk();
        let mut form = Form {
            page: Page::Board,
            slots: vec![],
            caption: String::new(),
            kind: FormKind::Add,
            context: DraftContext::new(&desk),
            day: desk.view.date,
        };
        let action = |form: &Form, field: &str, end: &str| {
            let Source::Form(action) = form.submission(field, end, desk.zone).unwrap() else {
                panic!("expected an editor action")
            };
            action
        };
        let title = "/confirm  /toggle 3";
        assert_eq!(action(&form, title, ""), DeskAction::Add(title.into()));
        form.kind = FormKind::Rename;
        assert_eq!(action(&form, title, ""), DeskAction::Rename(title.into()));
        form.kind = FormKind::Due;
        assert!(form.submission("-", "", desk.zone).is_err());
        assert_eq!(
            action(&form, "2026-12-19", ""),
            DeskAction::Due(Some(desk.view.date))
        );
        form.page = Page::Review;
        form.kind = FormKind::SetTitle(0);
        assert_eq!(
            action(&form, title, ""),
            DeskAction::Set {
                row: 0,
                value: title.into()
            }
        );
        form.kind = FormKind::SetDue(1);
        assert_eq!(
            action(&form, "-", ""),
            DeskAction::SetDue { row: 1, date: None }
        );
        form.kind = FormKind::SetSchedule(2);
        assert_eq!(
            action(&form, "23:45", "2026-12-20 00:30"),
            DeskAction::SetSchedule {
                row: 2,
                start: "2026-12-19T23:45:00+00:00".into(),
                end: "2026-12-20T00:30:00+00:00".into(),
            }
        );
    }

    #[test]
    fn slot_form_retains_the_selection_order_and_repeated_local_hour() {
        let desk = desk();
        let form = Form {
            page: Page::Board,
            slots: vec![Id::from_u128(8), Id::from_u128(2)],
            caption: String::new(),
            kind: FormKind::Slots,
            context: DraftContext::new(&desk),
            day: "2026-11-01".parse().unwrap(),
        };
        let zone = chrono_tz::America::New_York;
        assert!(form.submission("01:30", "02:30", zone).is_err());
        let Source::Slots(ids, block) = form
            .submission(
                "2026-11-01T01:30:00-04:00",
                "2026-11-01T01:30:00-05:00",
                zone,
            )
            .unwrap()
        else {
            panic!("expected a batch schedule")
        };
        assert_eq!(ids, form.slots);
        assert_eq!(block.end - block.start, chrono::TimeDelta::hours(1));
    }

    #[test]
    fn completion_and_draft_resume_after_the_last_character() {
        assert_eq!(end_of_input(""), Position::new(0, 0));
        assert_eq!(end_of_input("/chat-title "), Position::new(0, 12));
        assert_eq!(end_of_input("/ask 今天\n明天💡"), Position::new(1, 3));
        assert_eq!(end_of_input("第一行\n"), Position::new(1, 0));
    }

    #[test]
    fn unsent_commands_follow_their_scope_and_conversation_without_rebinding() {
        let mut drafts = ComposerDrafts::default();
        let mut desk = desk();
        let a = (desk.scope, Id::from_u128(10));
        let b = (desk.scope, Id::from_u128(11));
        let c = (Id::from_u128(5), a.1);
        let first = DraftContext::new(&desk);
        let (text, _) = drafts.exchange(a, b, "/done".into(), Some(first));
        assert!(text.is_empty());
        let (text, _) = drafts.exchange(b, c, "第二条".into(), None);
        assert!(text.is_empty());
        desk.focus = Some(Id::from_u128(999));
        let (text, original) = drafts.exchange(c, a, "".into(), None);
        assert_eq!(text, "/done");
        assert!(
            original
                .unwrap()
                .stale(&desk, &ComposerInput::Text(text.clone()))
        );
        assert_eq!(drafts.exchange(a, b, "".into(), None).0, "第二条");
        assert!(drafts.0.is_empty());
    }

    #[test]
    fn schedule_form_binds_local_clocks_to_the_selected_day() {
        let day = desk().view.date;
        let zone = chrono_tz::Asia::Shanghai;
        assert_eq!(
            schedule_value("09:30", "11:15", day, zone).unwrap(),
            TimeBlock {
                start: "2026-12-19T01:30:00Z".parse().unwrap(),
                end: "2026-12-19T03:15:00Z".parse().unwrap()
            }
        );
        assert!(schedule_value("09:30", "08:00", day, zone).is_err());
        assert_eq!(
            schedule_value("23:30", "2026-12-20 00:15", day, zone).unwrap(),
            TimeBlock {
                start: "2026-12-19T15:30:00Z".parse().unwrap(),
                end: "2026-12-19T16:15:00Z".parse().unwrap()
            }
        );
    }

    #[test]
    fn adjusting_a_repeated_hour_keeps_both_offsets() {
        let mut desk = desk();
        desk.zone = chrono_tz::America::New_York;
        let block = TimeBlock {
            start: "2026-11-01T05:30:00Z".parse().unwrap(),
            end: "2026-11-01T06:30:00Z".parse().unwrap(),
        };
        let FormValue::Time(a, b) = FormValue::schedule(&desk, Some(block)) else {
            panic!()
        };
        let span = parse_block(&a, &b, desk.zone).unwrap();
        assert_eq!((span.start_utc(), span.end_utc()), (block.start, block.end));
    }

    #[test]
    fn scope_numbers_only_disambiguate_siblings_even_with_subtrees_in_between() {
        let mut desk = desk();
        let scope = |id, home: Option<u128>, name: &str| Scope {
            id: Id::from_u128(id),
            home: home.map(Id::from_u128),
            name: name.into(),
            rev: 1,
            project: None,
        };
        desk.scopes = vec![
            scope(1, None, "工作室"),
            scope(2, Some(1), "设计"),
            scope(3, Some(2), "设计"),
            scope(4, Some(1), "设计"),
        ];
        let label = |i| ui::scope_caption(&desk, Id::from_u128(i));
        assert_eq!(label(1), "工作室");
        assert_eq!(label(2), "工作室 / 设计  ·  #2");
        assert_eq!(label(3), "工作室 / 设计 / 设计");
        assert_eq!(label(4), "工作室 / 设计  ·  #4");
    }

    #[test]
    fn in_progress_commands_stay_bound_to_the_observed_selection_and_plan() {
        let mut desk = desk();
        desk.focus = Some(Id::from_u128(4));
        desk.plan = Some(DayPlan {
            id: Id::from_u128(5),
            status: PlanStatus::Draft,
            source: "test".into(),
            proof: "first".into(),
            rows: vec![],
            conflicts: vec![],
            issues: vec![],
        });
        let draft = DraftContext::new(&desk);
        assert!(!draft.stale(&desk, &ComposerInput::Text("/done".into())));
        let mut other_mode = DraftContext::new(&desk);
        other_mode.drafting = !desk.drafting();
        assert!(other_mode.stale(&desk, &ComposerInput::Text("/time 10:00 11:00".into())));
        let mut changed = desk.clone();
        changed.focus = Some(Id::from_u128(6));
        assert!(draft.stale(&changed, &ComposerInput::Text("  /done".into())));
        assert!(!draft.stale(&changed, &ComposerInput::Text("记录今天的进度".into())));
        assert!(!draft.stale(&changed, &ComposerInput::Text("/ask 无附件".into())));
        assert!(draft.stale(&changed, &ComposerInput::Text("/ask --focus 分享".into())));
        let question = |focus| ComposerInput::Question {
            entered: "分享".into(),
            focus,
        };
        assert!(draft.stale(&changed, &question(true)));
        assert!(!draft.stale(&changed, &question(false)));
        let mut recipient = DraftContext::new(&desk);
        recipient.agent = "opencode".to_owned();
        assert!(recipient.stale(&desk, &ComposerInput::Text("/ask 未发送的草稿".into())));
        let mut previous = DraftContext::new(&desk);
        previous.model = Some(("former-model".into(), false));
        assert!(previous.stale(&desk, &ComposerInput::Text("/ask draft".into())));
        assert!(previous.stale(&desk, &ComposerInput::Text("/ask --focus draft".into())));
        let mut rebound = DraftContext::new(&desk);
        rebound.service = Some(Id::new_v4());
        assert!(rebound.stale(&desk, &ComposerInput::Text("/ask 旧服务".into())));
        let mut moved = DraftContext::new(&desk);
        moved.endpoint = Some("http://127.0.0.1:1234/v1".into());
        assert!(moved.stale(&desk, &ComposerInput::Text("/ask draft".into())));
        changed = desk.clone();
        changed.plan.as_mut().unwrap().proof = "new revision".into();
        assert!(draft.stale(&changed, &ComposerInput::Text("/toggle 1".into())));
        changed = desk.clone();
        std::sync::Arc::make_mut(&mut changed.view).date = desk.view.date.succ_opt().unwrap();
        assert!(draft.stale(
            &changed,
            &ComposerInput::Text("/time 2026-12-19T15:00 16:00".into())
        ));
    }
}
