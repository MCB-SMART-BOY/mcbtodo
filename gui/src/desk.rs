//! One in-flight request per window. Keep the last rendered observation while
//! the session is away on the background executor, including across reconnects.
mod navigation;
mod travel;
mod ui;
use navigation::{Filter, Mode, Navigation};

use crate::Opening;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyBinding, ScrollHandle, ScrollStrategy,
    UniformListScrollHandle, Window, actions,
    component::input::{InputEvent, InputState, Position, TextareaState},
};
use mcbtodo_client::desk::{Desk, Message};
use mcbtodo_domain::{
    Edit, Id,
    edit::parse_block,
    planning::PlanStatus,
    workspace::{TimeBlock, service::Row},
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
    text: String,
    // Composer text may have been routed to /ask. Never clear a newer draft.
    entered: Option<String>,
    source: Source,
}

#[derive(PartialEq)]
enum Source {
    Travel(bool, Box<travel::Location>),
    OpenPlan(Id),
    Switch(Page),
    Slots(Vec<Id>),
    Shift(Vec<Id>, i64),
    Chat,
    Form,
    Button,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Board,
    Review,
    Chat,
    Scopes,
}

struct Form {
    page: Page,
    slots: Vec<Id>,
    caption: String,
    command: String,
    context: DraftContext,
    day: chrono::NaiveDate,
    schedule: bool,
    due: bool,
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
) -> Result<String, String> {
    let start = if start.contains(['T', ' ']) {
        start.replace(' ', "T")
    } else {
        format!("{day}T{start}")
    };
    let end = end.replace(' ', "T");
    parse_block(&start, &end, zone).map_err(|_| format!(
        "请填写有效的 {zone} 时间，如 09:30。结束应晚于开始，跨天请补全日期，夏令时重叠时需指定偏移。"
    ))?;
    Ok(format!("{start} {end}"))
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
    scope: Id,
    focus: Option<Id>,
    date: chrono::NaiveDate,
    seq: u64,
    agent: String,
    plan: Option<(Id, String)>,
}

impl DraftContext {
    fn new(desk: &Desk) -> Self {
        Self {
            scope: desk.scope,
            focus: desk.focus,
            date: desk.view.date,
            seq: desk.view.cursor.seq,
            agent: desk.agent_name().into(),
            plan: desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        }
    }

    fn stale(&self, desk: &Desk, text: &str) -> bool {
        if text.split_whitespace().next() == Some("/ask") && !Desk::shares_focus(text) {
            return self.agent != desk.agent_name() || self.scope != desk.scope;
        }
        text.trim_start().starts_with('/') && self != &Self::new(desk)
    }
}

pub struct Workbench {
    trail: travel::Trail,
    palette: Option<ui::Palette>,
    command_input: Entity<InputState>,
    session: Option<Desk>,
    shown: Desk,
    nav: Navigation,
    week_scroll: ScrollHandle,
    search: Entity<InputState>,
    page: Page,
    window_title: String,
    unsent: HashMap<Id, Unsent>,
    selected_scope: Id,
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
    draft: Option<DraftContext>,
    input: Entity<TextareaState>,
    history: ScrollHandle,
    conversations_open: bool,
    chat_share: Option<(Id, DraftContext)>,
    chat_rename: Option<Entity<InputState>>,
    chat_model: Option<ui::ModelSettings>,
    drafts: ComposerDrafts,
    live: Option<LiveReply>,
    sending: bool,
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
        let mut nav = Navigation::default();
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
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .submit_on_enter(true)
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
                    InputEvent::Focus if app.form.as_ref().is_some_and(|form| form.schedule) => {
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
                InputEvent::PressEnter { shift: false, .. } => {
                    app.submit(input.read(cx).value().to_string(), Source::Chat, window, cx)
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
                    .update_in(cx, |app, window, cx| app.request(None, window, cx))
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
        let history = ScrollHandle::new();
        if opening.chat {
            history.scroll_to_bottom();
        }
        Self {
            unsent: HashMap::new(),
            selected_scope: desk.scope,
            scope_picker: false,
            review_picker: false,
            room: Default::default(),
            scope_scroll: Default::default(),
            session: Some(desk.clone()),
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
            notice: None,
            draft: None,
            input,
            history,
            conversations_open: false,
            chat_share: None,
            chat_rename: None,
            chat_model: None,
            drafts: ComposerDrafts::default(),
            live: None,
            trail: travel::Trail::default(),
            palette: None,
            command_input,
            queued: None,
            sending: false,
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
            self.submit("/cancel".into(), Source::Switch(page), window, cx);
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
        self.conversations_open = false;
        self.nav.finding = false;
        if page == Page::Chat {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            self.history.scroll_to_bottom();
        } else if page == Page::Scopes {
            window.focus(&self.focus, cx);
            self.selected_scope = self.shown.scope;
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
            .position(|s| s.id == self.selected_scope)
            .unwrap_or(0)
            .saturating_add_signed(by)
            .min(scopes.len() - 1);
        self.selected_scope = scopes[index].id;
        self.scope_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose_scope(&mut self, id: Id, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.scope_picker = false;
        if id == self.shown.scope {
            self.navigate(page, window, cx);
        } else {
            self.submit(format!("/scope {id}"), Source::Switch(page), window, cx);
        }
    }

    fn has_draft(&self, scope: Id) -> bool {
        self.unsent.contains_key(&scope) || self.drafts.0.keys().any(|(s, _)| *s == scope)
    }

    fn swap_drafts(&mut self, next: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_chat_controls(window, cx);
        self.chat_share = None;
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
        self.conversations_open = false;
        self.history.scroll_to_bottom();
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

    fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sending {
            self.form = None;
            self.error = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn edit(
        &mut self,
        caption: &str,
        command: &str,
        value: &FormValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending
            || self.form.is_some()
            || (self.page == Page::Review && !command.starts_with("/set"))
        {
            return;
        }
        self.error = None;
        self.notice = None;
        self.nav.finding = false;
        self.form = Some(Form {
            page: self.page,
            slots: if command == "/slots" {
                self.nav.marked.clone()
            } else {
                vec![]
            },
            caption: caption.into(),
            command: command.into(),
            context: DraftContext::new(&self.shown),
            day: value.anchor(&self.shown),
            schedule: matches!(value, FormValue::Time(..)),
            due: matches!(value, FormValue::Due(_)),
        });
        let (value, end) = match value {
            FormValue::Text(value) => (value.clone(), String::new()),
            FormValue::Due(day) => (
                day.map_or_else(|| "-".into(), |d| d.to_string()),
                String::new(),
            ),
            FormValue::Time(start, end) => (start.clone(), end.clone()),
        };
        self.end.update(cx, |s, cx| s.set_value(end, window, cx));
        self.field.update(cx, |s, cx| {
            s.set_placeholder(
                match command {
                    "/add" | "/quick edit" => "例如，准备周会提纲",
                    "/quick due" => "年-月-日",
                    _ => "09:00",
                },
                window,
                cx,
            );
            s.set_value(value, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    fn selected(&self) -> Option<&Row> {
        self.shown
            .view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == self.shown.focus)
    }

    fn new_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(
            "新工作",
            "/add",
            &FormValue::Text(String::new()),
            window,
            cx,
        );
    }

    fn start_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected() else { return };
        if !row.item.status.is_active() {
            return;
        }
        let mut block = row.item.block;
        if row.unscheduled
            && let Some(b) = block
        {
            let local = b.start.with_timezone(&self.shown.zone);
            let start = self.shown.view.date.and_time(local.time());
            let Some(moved) = ui::place_block(start, block, self.shown.zone) else {
                self.edit(
                    "指定新时段",
                    "/quick time",
                    &FormValue::Time(start.format("%F %T").to_string(), String::new()),
                    window,
                    cx,
                );
                self.error = Some("这个本地时间不存在或有两个偏移，请明确指定时间和偏移。".into());
                cx.notify();
                return;
            };
            block = Some(moved);
        }
        let value = FormValue::schedule(&self.shown, block);
        self.edit(
            if row.item.block.is_some() {
                "移动时段"
            } else {
                "安排时间"
            },
            "/quick time",
            &value,
            window,
            cx,
        );
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        if form.context != DraftContext::new(&self.shown) {
            self.error = Some("目标已变化，请取消并重新选择工作或计划。".into());
            cx.notify();
            return;
        }
        let field = self.field.read(cx).value();
        let value = if form.schedule {
            match schedule_value(
                field.trim(),
                self.end.read(cx).value().trim(),
                form.day,
                self.shown.zone,
            ) {
                Ok(value) => value,
                Err(msg) => {
                    self.error = Some(msg);
                    cx.notify();
                    return;
                }
            }
        } else if field.trim().is_empty() {
            self.error = Some(
                if form.due {
                    "请点选日期，或输入年-月-日。"
                } else {
                    "先写下工作名称。"
                }
                .into(),
            );
            cx.notify();
            return;
        } else {
            if form.due
                && !(form.page == Page::Review && field.trim() == "-")
                && field.trim().parse::<chrono::NaiveDate>().is_err()
            {
                self.error = Some("请点选日期，或按年-月-日填写，例如 2026-12-21。".into());
                cx.notify();
                return;
            }
            field.trim().to_owned()
        };
        if form.command == "/slots" {
            self.submit(value, Source::Slots(form.slots.clone()), window, cx);
            return;
        }
        let text = format!("{} {value}", form.command);
        self.submit(text, Source::Form, window, cx);
    }

    fn open_plan(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_none() && !self.sending && !self.shown.confirm {
            self.submit("浏览计划".into(), Source::OpenPlan(id), w, cx);
        }
    }

    fn submit(
        &mut self,
        text: String,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Review
            && source == Source::Button
            && matches!(
                text.split_whitespace().next(),
                Some("/done" | "/quick" | "/day" | "/add")
            )
        {
            self.notice = Some("关闭审阅后可以修改工作。".into());
            cx.notify();
            return;
        }
        if self.form.is_some() && source == Source::Button {
            self.error = Some("请先保存当前编辑，或按 Esc 取消。".into());
            cx.notify();
            return;
        }
        if self.sending || text.trim().is_empty() {
            return;
        }
        let (text, entered) = if source == Source::Chat {
            if self.page != Page::Chat || self.chat_model.is_some() || self.offline.is_some() {
                return;
            }
            let routed = match self.chat_submission(&text) {
                Ok(line) => line,
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            };
            (routed, Some(text))
        } else {
            (text, None)
        };
        if source == Source::Chat
            && self
                .draft
                .as_ref()
                .is_some_and(|d| d.stale(&self.shown, &text))
        {
            if Desk::shares_focus(&text)
                && self.draft.as_ref().is_some_and(|d| {
                    d.focus != self.shown.focus || d.agent != self.shown.agent_name()
                })
            {
                self.error = Some("将分享的工作或 Agent 已变化，请清空后重新输入。".into());
            } else {
                self.draft = Some(DraftContext::new(&self.shown));
                self.error = Some(
                    if text.split_whitespace().next() == Some("/ask") {
                        "草稿尚未发出。请核对当前 Agent 和附件，再次发送。"
                    } else {
                        "输入期间工作区或选择已变化。请核对当前工作与计划，再次发送。"
                    }
                    .into(),
                );
            }
            cx.notify();
            return;
        }
        if matches!(
            source,
            Source::Slots(_) | Source::Shift(..) | Source::Switch(_) | Source::OpenPlan(_)
        ) || matches!(
            text.split_whitespace().next(),
            Some("/switch" | "/chat-new")
        ) || text.starts_with("/day ")
            || text.starts_with("/plan ")
            || text.starts_with("/scope ")
            || text.starts_with("/focus ")
        {
            self.remember();
        }
        self.sending = true;
        self.error = None;
        self.notice = None;
        let transcript = source == Source::Chat
            || (self.page == Page::Chat
                && source == Source::Button
                && !text.starts_with("/agent ")
                && !matches!(text.as_str(), "/undo" | "/redo"));
        self.request(
            Some(Submission {
                text,
                entered,
                source,
                transcript,
            }),
            window,
            cx,
        );
        cx.notify();
    }

    fn after_submit(&mut self, sent: &Submission, desk: &Desk) -> Option<Page> {
        if matches!(sent.source, Source::Slots(_) | Source::Shift(..)) {
            self.nav.clear_marks();
            self.notice = Some("请核对顺序与时间，可逐项调整或取消选择。".into());
            return Some(Page::Review);
        }
        if matches!(sent.source, Source::OpenPlan(_)) {
            return Some(Page::Review);
        }
        if let Source::Switch(page) = sent.source {
            return Some(page);
        }
        self.notice = desk
            .messages
            .last()
            .filter(|m| !m.user)
            .map(|m| m.text.clone());
        if !matches!(self.page, Page::Board | Page::Review)
            && !matches!(sent.text.as_str(), "/undo" | "/redo")
        {
            return None;
        }
        match sent.text.split_whitespace().next()? {
            "/add" => {
                self.nav.calendar_details = navigation::CalendarDetails::Work;
                self.nav.clear_marks();
                self.nav.filter = Filter::All;
                self.nav.query.clear();
                self.nav.hide_details = false;
                self.notice = Some("已创建，可以拖到时间轴或点「安排时间」。".into());
            }
            "/done" => {
                if let Some(title) = self.shown.focus_title() {
                    self.notice = Some(format!(
                        "{title}  ·  {}",
                        self.notice.as_deref().unwrap_or("已完成")
                    ));
                }
            }
            "/confirm" => {
                // Recover the accepted rows in plan order. Never select skipped,
                // vanished or off-screen items just because their row numbers match.
                self.nav.clear_marks();
                if let Some(plan) = &desk.plan
                    && (plan.status == PlanStatus::Undone
                        || self.shown.pending_redo() == Some(false))
                    && matches!(self.nav.mode, Mode::Day | Mode::Items)
                    && desk.can_write_work()
                {
                    let rows = &desk.view.rows;
                    let visible: std::collections::HashSet<_> = self
                        .nav
                        .indices(desk)
                        .into_iter()
                        .filter_map(|i| rows[i].item.status.is_active().then_some(rows[i].item.id))
                        .collect();
                    for row in &plan.rows {
                        if row.selected
                            && visible.contains(&row.id)
                            && !self.nav.marked.contains(&row.id)
                        {
                            self.nav.marked.push(row.id);
                        }
                    }
                    self.nav.multi = self.nav.marked.len() > 1;
                    if !self.nav.multi {
                        self.nav.marked.clear();
                    }
                }
                let undone = desk
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Undone);
                self.notice = Some(if let Some(redo) = self.shown.pending_redo() {
                    if redo {
                        "已重做。".into()
                    } else {
                        "已撤销。".into()
                    }
                } else if undone {
                    "已撤回，工作台已更新。".into()
                } else {
                    "已提交。按 U 预览整批撤回。".into()
                });
                return Some(Page::Board);
            }
            "/review" if desk.confirm => {
                self.notice = None;
                return Some(Page::Review);
            }
            "/day" => self.notice = None,
            "/undo"
                if desk.confirm
                    && desk
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                self.notice = Some("请核对整批撤回后的安排。".into());
                return Some(Page::Review);
            }
            "/undo" | "/redo" if !desk.confirm => {
                let is_redo = sent.text == "/redo";
                let name = if is_redo {
                    self.shown.redo_label()
                } else {
                    self.shown.undo_label()
                };
                if let Some(name) = name {
                    self.notice = Some(format!(
                        "{} · {name}",
                        if is_redo { "已重做" } else { "已撤销" }
                    ));
                }
            }
            "/new" if self.page == Page::Review => {
                self.notice = None;
                return Some(Page::Chat);
            }
            "/plan" | "/toggle" if self.page == Page::Review => self.notice = None,
            "/redo" if desk.confirm => {
                self.notice = Some("请核对重做后的安排。".into());
                return Some(Page::Review);
            }
            "/quick" | "/undo" if desk.confirm => {
                self.notice = Some(
                    if desk.plan.as_ref().is_some_and(|p| !p.conflicts.is_empty()) {
                        "时间有冲突，请核对差异或调整时段。".into()
                    } else {
                        "请核对撤销后的变化。".into()
                    },
                );
                return Some(Page::Review);
            }
            "/quick"
                if desk.plan.as_ref().is_some_and(|p| {
                    p.status == PlanStatus::Draft
                        && self.shown.plan.as_ref().map(|x| x.id) != Some(p.id)
                }) =>
            {
                return Some(Page::Review);
            }
            "/quick" if desk.view.cursor == self.shown.view.cursor => {
                self.notice = Some("内容没有变化".into());
            }
            "/quick" if sent.text.starts_with("/quick time ") => {
                if let Some(block) = desk
                    .view
                    .rows
                    .iter()
                    .find(|r| Some(r.item.id) == self.shown.focus)
                    .and_then(|r| r.item.block)
                {
                    let start = block.start.with_timezone(&desk.zone);
                    self.notice = Some(format!("已安排在 {}", start.format("%m 月 %d 日 %H:%M")));
                }
            }
            "/quick" => {
                self.notice = Some(
                    match sent.text.split_whitespace().nth(1) {
                        Some("edit") => "已更新标题",
                        Some("due") => "已设置截止日期",
                        Some("clear") => "已清除截止日期",
                        Some("unschedule") => "已取消排期",
                        _ => "已保存",
                    }
                    .into(),
                );
            }
            "/set" => {
                self.notice = Some("草案已保存。确认提交后工作台才会更新。".into());
                return Some(Page::Review);
            }
            _ => {}
        }
        None
    }

    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.offline.is_some() && !self.sending {
            self.reconnect = true;
            self.request(None, window, cx);
        }
    }

    fn stop_reply(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            // The background worker may still be checking the selected identity.
            // Retry cancellation in the poller until the turn actually starts.
            live.stopping = true;
            self.shown.cancel_agent();
            cx.notify();
        }
    }

    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(live) = &mut self.live {
            live.quit_when_done = true;
            self.stop_reply(cx);
            return false;
        }
        true
    }

    // Only a routed /ask owns a live stream. Dropping the reply stops
    // sampling immediately, even if another invocation starts on the next frame.
    fn follow_reply(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.history.scroll_to_bottom();
        self.live = Some(LiveReply {
            prompt,
            message: None,
            approval: None,
            stopping: false,
            quit_when_done: false,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    if this
                        .update(cx, |app, cx| {
                            let Some(live) = &mut app.live else { return };
                            if live.stopping {
                                app.shown.cancel_agent();
                            }
                            // A permission request can arrive without a text delta.
                            let approval = app.shown.agent_approval().map(|request| request.id);
                            if live.approval != approval {
                                live.approval = approval;
                                cx.notify();
                            }
                            if let Some(part) = app.shown.streaming()
                                && live.message.as_ref() != Some(&part)
                            {
                                live.message = Some(part);
                                // A reader who scrolled up should stay there.
                                if app.history.max_offset().y + app.history.offset().y
                                    <= gpui_kit::px(12.)
                                {
                                    app.history.scroll_to_bottom();
                                }
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        });
    }

    fn request(
        &mut self,
        submission: Option<Submission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut desk) = self.session.take() else {
            // Never let an idle poll swallow Enter. A changed observation
            // invalidates this queued intent before it can be interpreted.
            if submission.is_some() {
                self.queued = submission;
            }
            return;
        };
        let focus = self.shown.focus;
        desk.focus = focus;
        if let Some(sent) = &submission
            && sent.transcript
            && sent.text.split_whitespace().next() == Some("/ask")
        {
            // The input is replaced by progress and approval controls. Keep
            // Escape, paging and quit bound to the visible conversation.
            window.focus(&self.focus, cx);
            self.follow_reply(sent.text.clone(), cx);
        }
        let follow_move = self.page == Page::Board
            && self.nav.mode == Mode::Day
            && submission
                .as_ref()
                .is_some_and(|s| s.source == Source::Form && s.text.starts_with("/quick time "));
        let reconnect = submission.is_none() && std::mem::take(&mut self.reconnect);
        cx.spawn_in(window, async move |this, cx| {
            let (mut desk, submission, result, transcript, move_error) = cx
                .background_spawn(async move {
                    // Keep desktop feedback out of the Scope conversation, including
                    // on failure and when its 100-message transcript is already full.
                    let transcript = submission
                        .as_ref()
                        .filter(|s| {
                            !s.transcript
                                && matches!(
                                    s.source,
                                    Source::Button
                                        | Source::Form
                                        | Source::Slots(_)
                                        | Source::Shift(..)
                                )
                        })
                        .map(|_| std::mem::take(&mut desk.messages));
                    let result = match &submission {
                        None if reconnect => desk.reconnect(),
                        None => desk.poll_workspace(),
                        Some(Submission {
                            source: Source::Slots(ids),
                            text,
                            ..
                        }) => desk.propose_slots(ids, text).map(|_| true),
                        Some(Submission {
                            source: Source::Shift(ids, days),
                            ..
                        }) => desk.propose_shift(ids, *days).map(|_| true),
                        Some(Submission {
                            source: Source::Travel(_, to),
                            ..
                        }) => to.load(&mut desk),
                        Some(Submission {
                            source: Source::OpenPlan(id),
                            ..
                        }) => desk.select_plan(*id).map(|_| true),
                        Some(Submission {
                            source: Source::Button,
                            text,
                            ..
                        }) if text.starts_with("/day ") => {
                            let d = text.trim_start_matches("/day ");
                            if d == "today" {
                                desk.set_day(None).map(|_| true)
                            } else {
                                d.parse()
                                    .map_err(anyhow::Error::from)
                                    .and_then(|d| desk.set_day(Some(d)))
                                    .map(|_| true)
                            }
                        }
                        Some(cmd) if !cmd.transcript => {
                            desk.send_ephemeral(&cmd.text).map(|_| true)
                        }
                        Some(cmd) => desk.send(&cmd.text).map(|_| true),
                    };
                    // Follow the date of the acknowledged block only. A failed
                    // read must never turn a successful save into a retry.
                    let mut move_error = None;
                    if follow_move
                        && matches!(result, Ok(true))
                        && !desk.confirm
                        && let Some(block) = desk
                            .view
                            .rows
                            .iter()
                            .find(|r| Some(r.item.id) == focus)
                            .and_then(|r| r.item.block)
                    {
                        let date = block.start.with_timezone(&desk.zone).date_naive();
                        if date != desk.view.date
                            && let Err(error) = desk.set_day(Some(date))
                        {
                            move_error = Some(format!("已保存到 {date}，打开该日期失败。{error}"));
                        }
                    }
                    (desk, submission, result, transcript, move_error)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let changed = matches!(result, Ok(true));
                let live = app.live.take();
                if live.as_ref().is_some_and(|reply| reply.quit_when_done) {
                    cx.quit();
                    return;
                }
                let reading_earlier = live.is_some()
                    && app.history.max_offset().y + app.history.offset().y > gpui_kit::px(12.);
                let mut destination = None;
                let refresh = submission.is_none();
                let mut travel = None;
                if let Some(sent) = submission {
                    app.sending = false;
                    app.error = result.err().map(|e| format!("{e:#}")).or(move_error);
                    let interrupted = live.is_some()
                        && desk.retry_prompt().as_deref() == Some(sent.text.trim())
                        && desk.messages != app.shown.messages;
                    if interrupted {
                        // The persisted reply already shows the failure and the
                        // composer offers recovery. Avoid a second error banner.
                        app.error = None;
                    }
                    if let Some(entered) = &sent.entered
                        && (changed || interrupted)
                        && app.input.read(cx).value().as_str() == entered
                    {
                        app.input.update(cx, |s, cx| s.set_value("", window, cx));
                        app.draft = None;
                    }
                    if sent.source == Source::Chat || sent.text.starts_with("/agent ") {
                        app.chat_share = None;
                    }
                    if live.is_some() && app.page == Page::Chat {
                        app.input.update(cx, |s, cx| s.focus(window, cx));
                    }
                    if matches!(sent.source, Source::Form | Source::Slots(_)) && changed {
                        app.form = None;
                        if app.page != Page::Chat {
                            window.focus(&app.focus, cx);
                        }
                    }
                    if !changed {
                        app.trail.origin = None;
                    }
                    if sent.source != Source::Chat && changed {
                        if sent.text.starts_with("/add ") && app.page == Page::Board {
                            app.nav.compact_details =
                                window.viewport_size().width < gpui_kit::px(780.);
                        }
                        if let Source::Travel(back, to) = sent.source {
                            travel = Some((back, app.location(), *to));
                        } else {
                            let before = app.location();
                            destination = app.after_submit(&sent, &desk);
                            let followed = follow_move
                                && destination.is_none()
                                && desk.view.date != app.shown.view.date;
                            if followed {
                                app.nav.retain_selection = true;
                                app.nav.day_scroll = ScrollHandle::new();
                            }
                            if followed || destination.is_some_and(|p| p != app.page) {
                                app.trail.origin.get_or_insert(before);
                            }
                        }
                    } else if changed && !reading_earlier {
                        app.history.scroll_to_bottom();
                    }
                } else {
                    let offline = result.err().map(|e| format!("{e:#}"));
                    if !reconnect && !changed && offline == app.offline && app.queued.is_none() {
                        app.session = Some(desk);
                        return;
                    }
                    app.offline = offline;
                    if let Some(queued) = app.queued.take() {
                        if !changed && app.offline.is_none() {
                            app.session = Some(desk);
                            app.request(Some(queued), window, cx);
                            return;
                        }
                        app.sending = false;
                        app.trail.origin = None;
                        app.error = Some("工作区已变化或离线，请核对后重新发送。".into());
                    }
                    if app.shown.focus != focus
                        && let Some(id) = app.shown.focus
                        && desk.view.rows.iter().any(|r| r.item.id == id)
                    {
                        desk.focus = Some(id);
                    }
                }
                if let Some(history) = transcript {
                    desk.messages = history;
                }
                if app.palette.is_some()
                    && (app.shown.view.cursor != desk.view.cursor
                        || app.shown.view.date != desk.view.date
                        || app.offline.is_some())
                {
                    app.dismiss_palette(window, cx);
                    app.error = Some("工作区已变化，请核对后重新选择操作。".into());
                }
                if app.nav.shift.is_some()
                    && (app.shown.view.cursor != desk.view.cursor
                        || app.shown.view.date != desk.view.date
                        || app.offline.is_some())
                {
                    app.nav.clear_marks();
                    app.error = Some("工作区或日期已变化，请重新选择改期事项。".into());
                }
                app.reconcile_navigation(&mut desk, travel.is_some(), refresh);
                if !app.sending
                    && app.page == Page::Board
                    && destination.is_none()
                    && desk.plan.as_ref().is_some_and(|p| {
                        p.status == PlanStatus::Draft
                            && app.shown.plan.as_ref().map(|old| old.id) != Some(p.id)
                    })
                {
                    app.notice = Some("收到共享计划，打开「审阅」核对差异。".into());
                }
                if !reading_earlier
                    && app.shown.messages.last().map(|m| &m.text)
                        != desk.messages.last().map(|m| &m.text)
                {
                    app.history.scroll_to_bottom();
                }
                if refresh
                    && app.shown.confirm
                    && !desk.confirm
                    && app.error.is_none()
                    && destination.is_none()
                {
                    app.notice = desk
                        .messages
                        .last()
                        .filter(|m| !m.user)
                        .map(|m| m.text.clone());
                }
                if app.shown.scope != desk.scope
                    || app.shown.conversation_id() != desk.conversation_id()
                {
                    app.swap_drafts(&desk, window, cx);
                }
                if app.shown.agent_name() != desk.agent_name() {
                    let hint = if desk.agent_name() == "local" {
                        "写下想法…"
                    } else {
                        "输入问题…"
                    };
                    app.input
                        .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
                }
                if app.nav.multi
                    && app.shown.scope == desk.scope
                    && destination == Some(Page::Board)
                    && let Some(&id) = app.nav.marked.last()
                {
                    desk.focus = Some(id);
                }
                app.shown = desk.clone();
                app.session = Some(desk);
                let load = app.room.load;
                if let Some((back, old, to)) = travel {
                    app.arrive(back, old, to, window, cx);
                } else if let Some(page) = destination {
                    app.activate(page, window, cx);
                    if page == Page::Board && app.page == page {
                        app.finish_room_jump(window, cx);
                    }
                }
                if (changed || reconnect)
                    && load == app.room.load
                    && (app.page == Page::Scopes
                        || (matches!(app.page, Page::Board | Page::Review)
                            && app.nav.mode == Mode::Canvas))
                {
                    app.refresh_room(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::{
        planning::{DayPlan, PlanStatus},
        workspace::{Cursor, Scope, service::View},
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
        assert!(original.unwrap().stale(&desk, &text));
        assert_eq!(drafts.exchange(a, b, "".into(), None).0, "第二条");
        assert!(drafts.0.is_empty());
    }

    #[test]
    fn schedule_form_binds_local_clocks_to_the_selected_day() {
        let day = desk().view.date;
        let zone = chrono_tz::Asia::Shanghai;
        assert_eq!(
            schedule_value("09:30", "11:15", day, zone).unwrap(),
            "2026-12-19T09:30 11:15"
        );
        assert!(schedule_value("09:30", "08:00", day, zone).is_err());
        assert_eq!(
            schedule_value("23:30", "2026-12-20 00:15", day, zone).unwrap(),
            "2026-12-19T23:30 2026-12-20T00:15"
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
        assert!(!draft.stale(&desk, "/done"));
        let mut changed = desk.clone();
        changed.focus = Some(Id::from_u128(6));
        assert!(draft.stale(&changed, "  /done"));
        assert!(!draft.stale(&changed, "记录今天的进度"));
        assert!(!draft.stale(&changed, "/ask 无附件"));
        assert!(draft.stale(&changed, "/ask --focus 分享"));
        let mut recipient = DraftContext::new(&desk);
        recipient.agent = "opencode".to_owned();
        assert!(recipient.stale(&desk, "/ask 未发送的草稿"));
        changed = desk.clone();
        changed.plan.as_mut().unwrap().proof = "new revision".into();
        assert!(draft.stale(&changed, "/toggle 1"));
        changed = desk.clone();
        std::sync::Arc::make_mut(&mut changed.view).date = desk.view.date.succ_opt().unwrap();
        assert!(draft.stale(&changed, "/time 2026-12-19T15:00 16:00"));
    }
}
