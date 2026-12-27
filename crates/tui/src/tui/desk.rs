//! The terminal owns navigation and the composer. Desk owns the conversation,
//! plan revisions, confirmation, day and all requests to the workspace.
use std::sync::atomic::{AtomicBool, Ordering};
use std::{cell::Cell, collections::HashMap, sync::mpsc, time::Duration};

use anyhow::{Context, Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::desk::{
    AgentApproval, AgentProgram, AgentSelection, Desk, DeskAction, Message, QuestionProgress,
};
use mcbtodo_domain::{Edit, Id, planning::PlanStatus, workspace::service::Row};
#[cfg(test)]
use mcbtodo_platform::TuiTheme;

use super::{
    review::{ReviewViewport, ReviewedPlan},
    session,
    theme::Theme,
};

mod accounts;
mod attachments;
mod batch;
mod calendar;
mod canvas;
mod chats;
mod connections;
mod inbox;
mod items;
mod library;
mod navigation;
pub(super) mod notice;
mod palette;
mod pointer;
mod preferences;
mod render;
mod search;
mod windows;
use navigation::{Filter, Page, PendingDay, Visit};
#[cfg(test)]
mod tests;

const PENDING: usize = 0;
const READY: usize = 1;
const TIMELINE: usize = 2;
const PLAN: usize = 3;

/// Run the resident, single-root workspace in the foreground terminal.
pub fn run_workspace(desk: Desk, chat: bool) -> Result<()> {
    run_workspace_with_options(desk, chat, super::TuiStart::Default.into())
}

/// Open the week containing the workspace date, including when it is pinned.
pub fn run_week(desk: Desk) -> Result<()> {
    run_workspace_with_options(
        desk,
        false,
        super::TuiOptions {
            agenda: true,
            ..super::TuiStart::Default.into()
        },
    )
}

/// Run SQLite with a session-only appearance and an explicit initial page.
pub fn run_workspace_with_options(
    desk: Desk,
    chat: bool,
    options: super::TuiOptions,
) -> Result<()> {
    run_terminal(opening(desk, chat, options))
}

fn opening(desk: Desk, chat: bool, options: super::TuiOptions) -> Ui {
    let mut ui = Ui::new(desk);
    if let Some(light) = options.light {
        ui.light = light;
    }
    if chat {
        ui.open_chat();
    } else if options.agenda {
        ui.page = Page::Week;
        ui.rebuild(None);
    } else if options.start == super::TuiStart::Review {
        ui.page = Page::Items;
        ui.item_filter = Filter::Morning;
        ui.rebuild(None);
    }
    ui
}

#[cfg(test)]
#[test]
fn launch_applies_calendar_morning_and_transient_theme_overrides() {
    let desk = tests::board().desk;
    let review = opening(
        desk.clone(),
        false,
        super::TuiOptions {
            start: super::TuiStart::Review,
            light: Some(true),
            agenda: false,
        },
    );
    assert_eq!(review.page, Page::Items);
    assert_eq!(review.item_filter, Filter::Morning);
    assert!(review.light);
    assert!(review.items.iter().all(|&i| {
        let row = &review.desk.view.rows[i];
        row.overdue || row.unscheduled
    }));
    let week = opening(
        desk.clone(),
        false,
        super::TuiOptions {
            agenda: true,
            light: Some(false),
            start: super::TuiStart::Default,
        },
    );
    assert_eq!(week.page, Page::Week);
    assert!(!week.light);
    assert_eq!(week.desk.view.date, desk.view.date);
    let default = opening(desk, false, super::TuiStart::Default.into());
    assert_eq!(default.page, Page::Today);
    assert_eq!(default.item_filter, Filter::All);
}

use windows::run_terminal;

struct Request {
    version: u64,
    transcript: bool,
    focus: Option<Id>,
    body: Submission,
}

struct Update {
    feedback: Option<String>,
    version: u64,
    desk: Desk,
    reply: Option<Submission>,
    error: Option<anyhow::Error>,
}

// A single serial queue prevents a delayed poll from replacing a newer receipt.
// Never retry an edit after a transport failure or reinterpret a stale row number.
#[cfg(test)]
fn serve(desk: Desk, input: mpsc::Receiver<Request>, output: mpsc::Sender<Update>) {
    serve_window(desk, input, output, &AtomicBool::new(false))
}

fn serve_window(
    mut desk: Desk,
    input: mpsc::Receiver<Request>,
    output: mpsc::Sender<Update>,
    stop: &AtomicBool,
) {
    let mut accounts = accounts::Origin::default();
    let mut version = 0;
    let mut offline = false;
    loop {
        let mut feedback = None;
        let (reply, result) = match input.recv_timeout(Duration::from_millis(750)) {
            Ok(mut request) => {
                // Even a cancelled or stale request must have its own evidence.
                // The serial worker returns this Desk with exactly this request.
                if request.body.turn() {
                    desk.reset_turn_progress();
                }
                let result = if request.body == Submission::Reconnect {
                    #[cfg(target_os = "linux")]
                    let result = desk.reconnect();
                    #[cfg(not(target_os = "linux"))]
                    let result = desk.refresh();
                    offline = result.is_err();
                    result.map(drop)
                } else if request.version != version {
                    Err(anyhow::anyhow!("工作区已更新，请核对后重试"))
                } else {
                    desk.focus = request.focus;
                    if let Submission::Accounts(admin) = &mut request.body {
                        admin.run(&mut desk, &mut accounts)
                    } else if request.transcript || request.body.changes_scope() {
                        request.body.dispatch_cancellable(&mut desk, true, stop)
                    } else {
                        // Keep board-only actions out of the local conversation.
                        let result = desk.with_feedback(|desk| {
                            request.body.dispatch_cancellable(desk, false, stop)
                        });
                        feedback = desk.take_feedback();
                        result
                    }
                };
                (Some(request.body), result)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let change = desk.poll_workspace();
                if offline == change.is_err() && !matches!(change, Ok(true)) {
                    continue;
                }
                offline = change.is_err();
                (None, change.map(drop))
            }
        };
        version += 1;
        let error = result.err();
        if output
            .send(Update {
                feedback,
                version,
                desk: desk.clone(),
                reply,
                error,
            })
            .is_err()
        {
            break;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    #[cfg(target_os = "linux")]
    Terminal(AgentProgram),
    Window(windows::Change),
    Quit,
    Send(Submission),
    Answer {
        id: u64,
        allow: bool,
    },
    Stop,
    Draw,
}

impl Action {
    fn control(action: DeskAction) -> Self {
        Self::Send(Submission::Control(action))
    }

    fn text(text: &str) -> Self {
        Self::Send(Submission::Text(text.to_owned()))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Submission {
    Text(String),
    Control(DeskAction),
    Library(Box<library::Request>),
    Accounts(Box<accounts::Request>),
    Connections(Box<connections::Request>),
    Calendar(Box<calendar::Members>),
    Attach(Box<attachments::Request>),
    Activity(Box<items::activity::Request>),
    Inbox(Box<inbox::Request>),
    Placement(Box<calendar::Placement>),
    Segment(Box<calendar::segments::Edit>),
    Tasks(Box<items::tasks::Request>),
    Search(Box<search::Request>),
    Batch(Box<batch::Request>),
    Reconnect,
}

impl Submission {
    fn uses_transcript(&self) -> bool {
        use DeskAction::*;
        match self {
            Self::Control(action) => matches!(
                action,
                NewChat(_)
                    | Switch(_)
                    | ChatTitle(_)
                    | Sessions
                    | Help
                    | Scopes
                    | NewPlan
                    | Ask { .. }
                    | Agent(_)
            ),
            Self::Text(text) => matches!(
                text.split_whitespace().next(),
                Some(
                    "/chat-new"
                        | "/switch"
                        | "/chat-title"
                        | "/sessions"
                        | "/help"
                        | "/scopes"
                        | "/new"
                        | "/ask"
                        | "/agent"
                )
            ),
            Self::Tasks(request) => request.foreground(),
            Self::Attach(request) => request.sending(),
            Self::Accounts(_)
            | Self::Connections(_)
            | Self::Calendar(_)
            | Self::Activity(_)
            | Self::Search(_)
            | Self::Batch(_)
            | Self::Library(_)
            | Self::Inbox(_)
            | Self::Placement(_)
            | Self::Segment(_)
            | Self::Reconnect => false,
        }
    }

    fn changes_scope(&self) -> bool {
        match self {
            Self::Control(DeskAction::Scope(_)) => true,
            Self::Tasks(request) => request.changes_scope(),
            Self::Text(text) => text.split_whitespace().next() == Some("/scope"),
            _ => false,
        }
    }

    fn turn(&self) -> bool {
        match self {
            Self::Tasks(request) => request.foreground(),
            Self::Attach(request) => request.sending(),
            Self::Text(_) | Self::Control(DeskAction::Ask { .. }) => true,
            _ => false,
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    fn dispatch(&mut self, desk: &mut Desk, recorded: bool) -> Result<()> {
        self.dispatch_cancellable(desk, recorded, &AtomicBool::new(false))
    }

    fn dispatch_cancellable(
        &mut self,
        desk: &mut Desk,
        recorded: bool,
        stop: &AtomicBool,
    ) -> Result<()> {
        if self.turn() && stop.load(Ordering::Acquire) {
            bail!("本轮已取消，未发送");
        }
        match self {
            Self::Text(text) if recorded => desk.send(text),
            Self::Text(text) => desk.send_ephemeral(text),
            Self::Control(action) if recorded => desk.execute_recorded(action.clone()),
            Self::Control(action) => desk.execute(action.clone()),
            Self::Connections(request) => request.run(desk),
            Self::Calendar(request) => request.run(desk),
            Self::Attach(request) => request.run(desk, stop),
            Self::Activity(request) => request.run(desk),
            Self::Library(request) => request.run(desk),
            Self::Inbox(request) => request.run(desk),
            Self::Tasks(request) => request.run_cancellable(desk, stop),
            Self::Search(request) => request.run(desk),
            Self::Batch(request) => request.run(desk),
            Self::Placement(request) => request.run(desk),
            Self::Segment(request) => request.run(desk),
            Self::Accounts(_) => unreachable!("bound to the current window owner"),
            Self::Reconnect => unreachable!("connection handled before dispatch"),
        }
    }
}

struct Ui {
    desk: Desk,
    reviewed: ReviewedPlan,
    closing: Option<String>,
    plan_warning: Option<mcbtodo_client::desk::UnconfirmedPlan>,
    page: Page,
    items: Vec<usize>,
    day_count: usize,
    item_index: usize,
    item_filter: Filter,
    query: String,
    successors: bool,
    neighbor: usize,
    canvas: canvas::Camera,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    restoring: Option<PendingDay>,
    palette: Option<palette::Picker>,
    search: Option<search::Search>,
    chats: chats::Chats,
    preferences: preferences::Preferences,
    pointer: pointer::Pointer,
    sort: navigation::Sort,
    comparing: bool,
    library: library::Library,
    inbox: inbox::Inbox,
    windows: (usize, usize),
    accounts: accounts::Panel,
    connections: connections::Connections,
    attachments: attachments::Attachments,
    activity: Option<items::activity::Activity>,
    documents: search::Documents,
    tasks: items::tasks::State,
    mouse: calendar::Mouse,
    segment: Option<calendar::segments::Selection>,
    batch: batch::Batch,
    collapsed: bool,
    light: bool,
    hide_details: bool,
    wide: Cell<bool>,
    prefix: bool,
    history_index: usize,
    run_index: usize,
    run_scroll: usize,
    run_window: Cell<(usize, usize)>,
    groups: [Vec<usize>; 3],
    lane: usize,
    filter: usize,
    inspect: bool,
    selected: [usize; 4],
    version: u64,
    busy: bool,
    error: Option<String>,
    offline: Option<String>,
    composer: Option<Composer>,
    sent: Option<Composer>,
    recovery: Option<attachments::Recovery>,
    approval_pages: ReviewViewport,
    chat: bool,
    drafts: HashMap<(Id, Id, Id), Composer>,
    progress: Option<Message>,
    approval: Option<AgentApproval>,
    // A key can answer only the request that was rendered in the last frame.
    visible: Cell<Option<(u64, bool)>>,
    agents: Option<(Vec<AgentProgram>, usize)>,
    picker: Option<Id>,
    chat_scroll: usize,
    transcript: render::Transcript,
    feedback: Option<String>,
    viewport: ReviewViewport,
    help: bool,
    detail: bool,
}

impl Ui {
    fn new(desk: Desk) -> Self {
        let groups = Self::daily_groups(&desk);
        let lane = groups.iter().position(|g| !g.is_empty()).unwrap_or(0);
        let mouse = calendar::Mouse::new(&desk);
        let preferences = preferences::Preferences::load(&desk);
        let light = preferences.light().unwrap_or_default();
        Self {
            desk,
            reviewed: ReviewedPlan::default(),
            closing: None,
            plan_warning: None,
            page: Page::Today,
            items: Vec::new(),
            day_count: 0,
            item_index: 0,
            item_filter: Filter::All,
            query: String::new(),
            successors: false,
            neighbor: 0,
            canvas: Default::default(),
            back: Vec::new(),
            forward: Vec::new(),
            restoring: None,
            palette: None,
            search: None,
            chats: Default::default(),
            preferences,
            pointer: Default::default(),
            sort: Default::default(),
            comparing: false,
            library: Default::default(),
            inbox: Default::default(),
            windows: (1, 1),
            accounts: Default::default(),
            connections: Default::default(),
            attachments: Default::default(),
            activity: None,
            documents: Default::default(),
            tasks: Default::default(),
            mouse,
            segment: None,
            batch: Default::default(),
            collapsed: false,
            light,
            hide_details: false,
            wide: Cell::default(),
            prefix: false,
            history_index: 0,
            run_index: 0,
            run_scroll: 0,
            run_window: Cell::default(),
            groups,
            lane,
            filter: lane.min(READY),
            inspect: false,
            selected: [0; 4],
            version: 0,
            busy: false,
            error: None,
            offline: None,
            composer: None,
            sent: None,
            recovery: None,
            approval_pages: Default::default(),
            chat: false,
            drafts: HashMap::new(),
            progress: None,
            approval: None,
            visible: Cell::new(None),
            agents: None,
            picker: None,
            chat_scroll: 0,
            transcript: Default::default(),
            feedback: None,
            viewport: Default::default(),
            help: false,
            detail: false,
        }
    }

    fn focus(&self) -> Option<Id> {
        if self.lane == PLAN
            && let Some(p) = &self.desk.plan
        {
            return p.rows.get(self.selected[PLAN]).map(|r| r.id);
        }
        if self.lane >= PLAN {
            return self.desk.focus;
        }
        self.row().map(|row| row.item.id)
    }

    fn row(&self) -> Option<&Row> {
        if self.page == Page::Center && self.lane != PLAN && items::tasks::agents(self) {
            return None;
        }
        if self.lane != PLAN && self.page != Page::Today {
            return self
                .items
                .get(self.item_index)
                .and_then(|&i| self.desk.view.rows.get(i));
        }
        self.groups
            .get(self.lane)?
            .get(self.selected[self.lane])
            .map(|&i| &self.desk.view.rows[i])
    }

    fn show_progress(&mut self, next: Option<Message>) -> bool {
        if self.progress == next {
            return false;
        }
        self.progress = next;
        self.transcript = Default::default();
        true
    }

    fn show_approval(&mut self, next: Option<AgentApproval>) -> bool {
        if self.approval == next {
            return false;
        }
        self.visible.set(None);
        self.approval_pages = Default::default();
        self.approval = next;
        true
    }

    fn receive(&mut self, update: Update) {
        let created = calendar::created_slot(self, &update);
        if self.desk.user_id() != update.desk.user_id()
            || self.desk.session_id() != update.desk.session_id()
        {
            // Identity switches invalidate all projections, focus, review and
            // editor state. Unsent chats are restored only to their author.
            let mut next = Self::new(update.desk);
            next.version = update.version;
            next.drafts = std::mem::take(&mut self.drafts);
            next.collapsed = self.collapsed;
            next.light = self.light;
            next.windows = self.windows;
            next.accounts.return_allowed = self.accounts.return_allowed || self.desk.is_owner();
            next.feedback = Some(format!(
                "已切换至 {} · {}",
                super::daily::escaped(next.desk.user_name()),
                next.desk.scope_label()
            ));
            *self = next;
            return;
        }
        self.show_progress(None);
        self.show_approval(None);
        let previous = self.focus();
        let inbox_request = matches!(update.reply, Some(Submission::Inbox(_)));
        let search_focus = self.palette.as_ref().and_then(|p| p.focus(self));
        let relative = self.relative();
        let previous_run = self
            .row()
            .and_then(|r| r.item.execution.runs.iter().rev().nth(self.run_index))
            .map(|run| run.id);
        let old_plan = self.desk.plan.as_ref().map(|p| p.id);
        let finished = update.reply.is_some();
        let uncertain_plan = update.error.as_ref().and_then(notice::uncertain_plan);
        let progress = if update.reply.as_ref().is_some_and(Submission::turn) {
            update.desk.question_progress()
        } else {
            QuestionProgress::NotSent
        };
        let error = update.error.as_ref().map(|e| notice::question(e, progress));
        let sent = if finished { self.sent.take() } else { None };
        if progress != QuestionProgress::NotSent {
            self.recovery = match (&sent, &update.reply) {
                (Some(old), _) if progress == QuestionProgress::Unknown => {
                    attachments::Recovery::from_input(&self.desk, &old.text)
                }
                (_, Some(Submission::Tasks(request))) if progress == QuestionProgress::Unknown => {
                    request
                        .question()
                        .and_then(|s| attachments::Recovery::from_input(&self.desk, s))
                }
                _ => None,
            };
        }
        let (control, text) = match &update.reply {
            Some(Submission::Control(action)) => (Some(action), None),
            Some(Submission::Text(text)) => (None, Some(text.as_str())),
            _ => (None, None),
        };
        let reconnect = matches!(update.reply, Some(Submission::Reconnect));
        let choosing = finished
            && (self.agents.take().is_some()
                || matches!(update.reply, Some(Submission::Connections(_)))
                || matches!(update.reply, Some(Submission::Attach(ref a)) if !a.sending())
                || (self.chat
                    && matches!(
                        control,
                        Some(DeskAction::Agent(_) | DeskAction::ChatTitle(_))
                    )));
        let previous_version = self.version;
        self.version = update.version;
        let switching = self.desk.scope != update.desk.scope;
        let thread_changed = self.desk.conversation_id() != update.desk.conversation_id();
        if thread_changed && !switching && self.chat {
            if self
                .composer
                .as_ref()
                .is_some_and(|c| c.text.trim() != text.unwrap_or(""))
            {
                self.leave_chat(false);
            }
            self.chat = false;
        }
        let board_changed = switching
            || self.desk.view.cursor != update.desk.view.cursor
            || self.desk.view.date != update.desk.view.date;
        if switching {
            self.activity = None;
            self.documents = Default::default();
            self.agents = None;
            if self.chat && self.picker.is_some() {
                self.leave_chat(false);
            }
            self.error = None;
            self.picker = None;
            self.chat = false;
            self.chat_scroll = 0;
            self.feedback = None;
            self.lane = 0;
            self.selected = [0; 4];
        }
        if !reconnect
            && (finished
                || update.desk.messages.last().map(|m| &m.text)
                    != self.desk.messages.last().map(|m| &m.text))
            && !self.chat
            && !switching
        {
            self.feedback = update.feedback.or_else(|| {
                if progress != QuestionProgress::NotSent {
                    return update.desk.question_reply().map(|reply| reply.text.clone());
                }
                if finished
                    && !update
                        .reply
                        .as_ref()
                        .is_some_and(Submission::uses_transcript)
                {
                    return None;
                }
                update
                    .desk
                    .messages
                    .last()
                    .filter(|m| !m.user)
                    .map(|m| m.text.clone())
            });
            if (control == Some(&DeskAction::Done) || text == Some("/done"))
                && let (Some(row), Some(text)) = (self.row(), &self.feedback)
            {
                self.feedback = Some(format!("{} · {text}", row.item.title));
            }
        }
        if !finished && self.desk.write_status() != update.desk.write_status() {
            self.feedback = update.desk.write_notice().map(str::to_owned);
        }
        if switching || !update.desk.confirm {
            self.reviewed = ReviewedPlan::default();
        } else if !self.desk.confirm
            && finished
            && error.is_none()
            && let Some(plan) = &update.desk.plan
        {
            self.reviewed = ReviewedPlan::open(plan);
        }
        self.desk = update.desk;
        if switching {
            self.reset_navigation();
            self.plan_warning = None;
        }
        if switching || thread_changed {
            self.attachments = Default::default();
            self.recovery = None;
            preferences::reload(self);
        }
        if board_changed {
            self.groups = Self::daily_groups(&self.desk);
            if let Some(mut picker) = self.palette.take() {
                picker.retain(self, search_focus);
                self.palette = Some(picker);
            }
        }
        if reconnect {
            self.busy = false;
            self.offline = error;
            if self.offline.is_none() {
                self.feedback = Some("已重新连接。请核对上次操作结果。".into());
            }
        } else if finished {
            self.busy = false;
            self.error = error;
            if uncertain_plan.is_some() {
                self.plan_warning = uncertain_plan;
            } else if self.error.is_none()
                && (matches!(control, Some(DeskAction::Plan(_) | DeskAction::PlanAt(_)))
                    || text.is_some_and(|s| s.split_whitespace().next() == Some("/plan")))
                && self.plan_unresolved()
            {
                self.plan_warning = None;
            }
            if choosing || self.error.is_some() {
                // Choosing a program or stopping a reply changes our local
                // generation, not the work. Keep any earlier stale draft stale.
                if !board_changed
                    && !thread_changed
                    && (choosing || text.is_some_and(|s| s.trim_start().starts_with("/ask ")))
                    && let Some(input) = &mut self.composer
                    && input.version == previous_version
                {
                    input.version = self.version;
                }
            } else {
                if !inbox_request && sent.is_none() {
                    self.composer = None;
                }
                self.viewport = Default::default();
                let command = text.and_then(|msg| msg.split_whitespace().next());
                if self.desk.confirm {
                    self.chat = false;
                    self.inspect = false;
                    self.lane = PLAN;
                }
                use DeskAction::*;
                match (control, command) {
                    (Some(Plan(_) | PlanAt(_) | Review | Confirm | Cancel), _)
                    | (_, Some("/plan" | "/review" | "/confirm" | "/cancel")) => self.lane = PLAN,
                    (Some(Toggle(_) | Set { .. } | SetSchedule { .. } | SetDue { .. }), _)
                    | (_, Some("/toggle" | "/set"))
                        if !self.chat =>
                    {
                        self.lane = PLAN
                    }
                    (Some(Schedule { .. }), _) if !self.desk.confirm => self.lane = TIMELINE,
                    (_, Some("/quick"))
                        if text.is_some_and(|s| s.starts_with("/quick time "))
                            && !self.desk.confirm =>
                    {
                        self.lane = TIMELINE
                    }
                    (_, Some("/quick")) if text == Some("/quick unschedule") => self.lane = PENDING,
                    (Some(Day(_) | Add(_) | Unschedule | Focus(_)), _)
                    | (_, Some("/day" | "/add" | "/unschedule" | "/focus")) => self.lane = PENDING,
                    (Some(NewPlan | Help | Scopes), _)
                    | (_, Some("/new" | "/help" | "/scopes")) => self.open_chat(),
                    _ => {}
                }
                self.chat_scroll = 0;
            }
        } else {
            self.offline = error;
        }
        if self.desk.plan.as_ref().map(|p| p.id) != old_plan {
            self.comparing = false;
            self.selected[PLAN] = 0;
            self.detail = false;
        }
        if let Some(old) = sent {
            let unsent = progress == QuestionProgress::NotSent
                && uncertain_plan.is_none()
                && !switching
                && !thread_changed
                && self.error.is_some();
            if unsent && self.composer.as_ref().is_none_or(|d| d.text.is_empty()) {
                self.composer = Some(old);
            } else {
                if unsent {
                    self.recovery = attachments::Recovery::from_input(&self.desk, &old.text);
                }
                // The next draft has never been sent and may not inherit attachments.
                self.attachments = Default::default();
            }
        }
        self.selected[PLAN] = self.selected[PLAN].min(self.len(PLAN).saturating_sub(1));
        let focus = if finished && !reconnect {
            self.desk.focus
        } else {
            previous
        };
        if board_changed || focus != previous || finished {
            self.retain_focus(focus);
            if self.page != Page::Today {
                if self.page == Page::Items
                    && self.error.is_none()
                    && (matches!(
                        control,
                        Some(
                            DeskAction::Add(_)
                                | DeskAction::Focus(_)
                                | DeskAction::Undo
                                | DeskAction::Redo
                                | DeskAction::Rename(_)
                        )
                    ) || matches!(
                        text.and_then(|s| s.split_whitespace().next()),
                        Some("/add" | "/focus" | "/undo" | "/redo")
                    ))
                {
                    self.reveal_item(focus);
                }
                self.rebuild(focus);
                self.keep_relative(relative);
                if self.page == Page::Center && !items::tasks::agents(self) {
                    let index = self.row().and_then(|r| {
                        r.item
                            .execution
                            .runs
                            .iter()
                            .rev()
                            .position(|run| Some(run.id) == previous_run)
                    });
                    self.run_index = index.unwrap_or(0);
                    if index.is_none() {
                        self.run_scroll = 0;
                    }
                }
            }
        }
        self.sync_filter();
        if finished
            && let Some(target) = self.restoring.take()
            && matches!(control, Some(DeskAction::Day(_)))
            && self.error.is_none()
        {
            self.finish_day(target);
        }
        if matches!(control, Some(DeskAction::Day(_))) {
            calendar::day_reply(self, self.error.is_none());
        }
        let mut tasks_reply = None;
        let mut search_reply = None;
        let mut library_reply = None;
        match update.reply {
            Some(Submission::Accounts(request)) => accounts::receive(self, *request),
            Some(Submission::Connections(request)) => connections::receive(self, *request),
            Some(Submission::Calendar(request)) => calendar::receive(self, *request),
            Some(Submission::Attach(request)) => attachments::receive(self, *request),
            Some(Submission::Activity(request)) => items::activity::receive(self, *request),
            Some(Submission::Tasks(request)) => tasks_reply = Some(*request),
            Some(Submission::Search(request)) => search_reply = Some(*request),
            Some(Submission::Batch(_)) if self.error.is_none() => {
                self.batch = Default::default();
                self.lane = PLAN;
                self.inspect = false;
                self.selected[PLAN] = 0;
            }
            Some(Submission::Library(request)) => library_reply = Some(*request),
            Some(Submission::Inbox(request)) => self.accept_inbox(*request),
            _ => {}
        }
        self.reconcile_inbox();
        library::receive(self, library_reply);
        if switching || thread_changed {
            self.open_chat();
        } else if self.chat
            && self
                .composer
                .as_ref()
                .is_none_or(|input| input.text.is_empty())
        {
            self.compose("");
        }
        items::tasks::receive(self, tasks_reply);
        search::receive(self, search_reply);
        if let Some(slot) = created {
            calendar::offer_created(self, slot);
        }
    }

    fn retain_focus(&mut self, focus: Option<Id>) {
        let mut containing = None;
        for (lane, ids) in self.groups.iter().enumerate() {
            if let Some(i) = ids
                .iter()
                .position(|&i| Some(self.desk.view.rows[i].item.id) == focus)
            {
                self.selected[lane] = i;
                if containing.is_none() || lane == self.lane {
                    containing = Some(lane);
                }
            } else {
                self.selected[lane] = self.selected[lane].min(ids.len().saturating_sub(1));
            }
        }
        if self.lane < PLAN {
            if let Some(lane) = containing {
                self.lane = lane;
            } else if self.len(self.lane) == 0 {
                self.lane = self
                    .groups
                    .iter()
                    .position(|g| !g.is_empty())
                    .unwrap_or(PENDING);
            }
            if self.page == Page::Today {
                self.desk.focus = self.focus();
            }
        }
    }

    fn sync_filter(&mut self) {
        if self.lane < TIMELINE {
            self.filter = self.lane;
        }
    }

    fn open_chat(&mut self) {
        if !self.chat {
            self.inspect = false;
            self.chat = true;
            self.feedback = None;
            if let Some(saved) = self.drafts.remove(&(
                self.desk.user_id(),
                self.desk.scope,
                self.desk.conversation_id(),
            )) {
                if saved.contextual() {
                    self.composer = Some(saved);
                } else {
                    self.compose(saved.text);
                    if let Some(input) = &mut self.composer {
                        input.cursor = saved.cursor;
                    }
                }
            } else {
                self.compose("");
            }
        }
    }

    fn leave_chat(&mut self, plans: bool) {
        self.chat = false;
        if let Some(draft) = self.composer.take().filter(|input| !input.text.is_empty()) {
            self.drafts.insert(
                (
                    self.desk.user_id(),
                    self.desk.scope,
                    self.desk.conversation_id(),
                ),
                draft,
            );
        }
        if plans {
            self.lane = PLAN;
        }
    }

    fn len(&self, lane: usize) -> usize {
        if lane == PLAN {
            self.desk.plan.as_ref().map_or(0, |plan| plan.rows.len())
        } else {
            self.groups[lane].len()
        }
    }

    fn compose(&mut self, text: impl Into<String>) -> Action {
        let text = text.into();
        let focus = self.focus();
        let target = self
            .desk
            .view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == focus)
            .map(|r| super::daily::escaped(&r.item.title));
        self.composer = Some(Composer {
            cursor: text.len(),
            recalled_for: None,
            text,
            version: self.version,
            focus,
            target,
            field: None,
            segment: None,
            date: self.desk.view.date,
            replace: false,
            plan: self.desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        });
        Action::Draw
    }

    fn edit(&mut self, field: Field) -> Action {
        let initial = match (field, self.row()) {
            (
                Field::Add | Field::AddAt(_) | Field::Capture | Field::File(_) | Field::FileAt(_),
                _,
            ) => String::new(),
            (Field::Plan(row), _) => {
                match self
                    .desk
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.rows.get(row))
                    .map(|r| &r.edit)
                {
                    Some(Edit::Schedule { start, .. }) => {
                        let date = mcbtodo_domain::edit::parse_start(start, self.desk.zone)
                            .map_or(self.desk.view.date, |t| t.date_naive());
                        format!("{date}T")
                    }
                    _ => String::new(),
                }
            }
            (_, None) => {
                self.error = Some("请先选择工作".into());
                return Action::Draw;
            }
            (Field::Append, Some(_)) => String::new(),
            (Field::Rename, Some(row)) => super::daily::escaped(&row.item.title),
            (Field::Due, Some(row)) => row.item.due.map(|d| d.to_string()).unwrap_or_default(),
            (Field::Time, Some(row)) => calendar::segments::selected(self, row)
                .and_then(|block| {
                    let start = block.start.with_timezone(&self.desk.zone);
                    let end = block.end.with_timezone(&self.desk.zone);
                    // Only offer a round-trippable value on this day. A carried-over
                    // block needs a new explicit time, not an accidental Enter.
                    if start.date_naive() != self.desk.view.date
                        || end.date_naive() != self.desk.view.date
                    {
                        return None;
                    }
                    let from = start.format("%R").to_string();
                    let to = end.format("%R").to_string();
                    let parsed = mcbtodo_domain::edit::parse_block(
                        &format!("{}T{from}", self.desk.view.date),
                        &to,
                        self.desk.zone,
                    )
                    .ok()?;
                    (parsed.start_utc() == block.start && parsed.end_utc() == block.end)
                        .then(|| format!("{from} {to}"))
                })
                .unwrap_or_default(),
        };
        let segment = if matches!(field, Field::Time | Field::Append) {
            calendar::segments::Selection::for_editor(self, field == Field::Append)
        } else {
            None
        };
        self.compose(initial);
        if let Some(input) = &mut self.composer {
            input.field = Some(field);
            input.segment = segment;
            input.replace = !input.text.is_empty() && !matches!(field, Field::Plan(_));
        }
        Action::Draw
    }

    fn handle(&mut self, event: Event) -> Action {
        if self.closing.is_some() {
            return self.confirm_close(event);
        }
        let action = self.action(event);
        let discards = match &action {
            Action::Quit | Action::Window(windows::Change::Close) => true,
            Action::Send(Submission::Accounts(r)) => r.changes_identity(),
            Action::Send(body) => body.changes_scope(),
            _ => false,
        };
        if discards && self.connections.unsaved() {
            self.error = Some("请先保存连接，或按 Esc 核对放弃修改".into());
            return Action::Draw;
        }
        if discards && self.library.unsaved() {
            self.error = Some("先保存或放弃文档草稿（J/L 页按 D 继续）".into());
            return Action::Draw;
        }
        if matches!(
            action,
            Action::Quit | Action::Window(windows::Change::Close)
        ) && let Some(warning) = self.close_warning()
        {
            self.closing = Some(warning);
            return Action::Draw;
        }
        match action {
            Action::Send(body)
                if self.offline.is_some()
                    && body != Submission::Reconnect
                    && !matches!(&body,Submission::Accounts(r) if r.returning()) =>
            {
                Action::Draw
            }
            action => action,
        }
    }

    fn action(&mut self, event: Event) -> Action {
        use KeyCode::*;
        if matches!(event, Event::Key(KeyEvent{code: Char('c'),modifiers,..}) if modifiers.contains(KeyModifiers::CONTROL))
        {
            if self.busy
                && (self.sent.is_some() || self.desk.agent_running() || self.approval.is_some())
            {
                return Action::Stop;
            }
            if self.busy {
                self.error = Some("正在处理，请等回执再关闭。可按 Esc 请求停止提问。".into());
                return Action::Draw;
            }
            return Action::Quit;
        }
        if self.search.is_some() {
            return search::input(self, event);
        }
        if self.busy {
            if let Event::Key(key) = event
                && let Some(
                    action @ Action::Window(
                        windows::Change::Previous
                        | windows::Change::Next
                        | windows::Change::Select(_),
                    ),
                ) = self.window_key(key)
            {
                return action;
            }
            if self.approval.is_none() && self.sent.is_some() && self.chat {
                return self.edit_next(event);
            }
            if let Event::Key(KeyEvent {
                kind: KeyEventKind::Press,
                modifiers: KeyModifiers::NONE,
                code,
                ..
            }) = event
            {
                if code == Esc {
                    self.visible.set(None);
                    return Action::Stop;
                }
                if matches!(code, PageDown | PageUp | Down | Up) && self.approval.is_some() {
                    self.visible.set(None);
                    self.approval_pages.scroll(code);
                    return Action::Draw;
                }
                if let Some((id, complete)) = self.visible.get()
                    && (code == Char('n') || (complete && code == Char('y')))
                {
                    self.visible.set(None);
                    return Action::Answer {
                        id,
                        allow: code == Char('y'),
                    };
                }
            }
            return Action::Draw;
        }
        if matches!(event, Event::Resize(..)) {
            self.mouse.reset();
            self.pointer.reset();
        }
        if self.batch.editing() {
            return batch::input(self, event);
        }
        if calendar::setting_open(self) {
            return calendar::setting_input(self, event);
        }
        if self.preferences.open() {
            return preferences::input(self, event);
        }
        if self.chats.open() {
            return chats::input(self, event);
        }
        if self.connections.open() {
            return connections::input(self, event);
        }
        if self.attachments.open() {
            return attachments::input(self, event);
        }
        if self.activity.is_some() {
            return items::activity::input(self, event);
        }
        if self.inbox.editing() {
            return inbox::input(self, event);
        }
        if self.accounts.show {
            return accounts::input(self, event);
        }
        if items::tasks::editing(self) {
            return items::tasks::input(self, event);
        }
        if self.palette.is_some() {
            return self.pick(event);
        }
        if self.library.editing() && !matches!(event, Event::Key(KeyEvent { code: F(5), .. })) {
            return library::input(self, event);
        }
        if self.inbox_frozen() && matches!(event, Event::Paste(_)) {
            return Action::Draw;
        }
        if let Event::Mouse(mouse) = event {
            if self.picker.is_none()
                && self.agents.is_none()
                && !self.help
                && !self.detail
                && !self.desk.confirm
                && !self.chat
                && self.composer.is_none()
            {
                if !self.mouse.active()
                    && let Some(action) = pointer::event(self, mouse)
                {
                    return action;
                }
                if self.lane != PLAN && self.page.calendar() && !self.inspect {
                    return calendar::mouse(self, mouse);
                }
            }
            return Action::Draw;
        }
        if let Event::Paste(text) = event {
            if self.picker.is_none()
                && !matches!(
                    self.composer.as_ref().and_then(|c| c.field),
                    Some(Field::File(_))
                )
                && self.agents.is_none()
                && let Some(composer) = &mut self.composer
            {
                self.error = if self.chat {
                    composer.insert_message(&text.replace("\r\n", "\n"))
                } else {
                    composer.insert(&text)
                };
            }
            return Action::Draw;
        }
        let Event::Key(key) = event else {
            return Action::Draw;
        };
        if key.kind == KeyEventKind::Release {
            return Action::Draw;
        }
        let code = key.code;
        self.error = None;
        if self.mouse.active()
            && let Some(action) = calendar::key(self, key)
        {
            return action;
        }
        if self.agents.is_none()
            && self.picker.is_none()
            && !self.help
            && !self.detail
            && !self.desk.confirm
            && (self.chat || self.composer.is_none())
            && let Some(action) = self.window_key(key)
        {
            return action;
        }
        if let Some((choices, current)) = &mut self.agents {
            match code {
                Esc | F(2) => self.agents = None,
                Enter if self.offline.is_none() && key.kind == KeyEventKind::Press => {
                    let choice = &choices[*current];
                    #[cfg(target_os = "linux")]
                    if choice.protocol == "tui" {
                        let action = Action::Terminal(choice.clone());
                        self.agents = None;
                        return action;
                    }
                    return Action::control(DeskAction::Agent(AgentSelection::Select(
                        choice.name.clone(),
                    )));
                }
                _ => super::workbench::move_cursor(current, choices.len(), code),
            }
            return Action::Draw;
        }
        if code == F(5) {
            return Action::Send(Submission::Reconnect);
        }
        if let Some(scope) = self.picker {
            let mut index = self.scope_index(scope);
            if code == Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) && !self.chat {
                self.picker = None;
                return self.open(Page::Library);
            }
            match code {
                Esc => self.picker = None,
                Enter if scope == self.desk.scope => {
                    self.picker = None;
                    self.open_chat();
                }
                Enter => return Action::control(DeskAction::Scope(scope)),
                _ => {
                    super::workbench::move_cursor(&mut index, self.desk.scopes.len(), code);
                    self.picker = self.desk.scopes.get(index).map(|s| s.id);
                }
            }
            return Action::Draw;
        }
        if self.chat {
            let control = key.modifiers.contains(KeyModifiers::CONTROL);
            if (code == Enter || control && matches!(code, Char('t' | 'g')))
                && self
                    .composer
                    .as_ref()
                    .and_then(|c| c.recalled_for.as_deref())
                    .is_some_and(|to| *to != attachments::Recipient::of(&self.desk))
            {
                self.error =
                    Some("接收方已变化，未发送。请切回原会话和程序，或按 Ctrl+U 清空".into());
                return Action::Draw;
            }
            match code {
                Tab => {
                    if let Some(input) = &mut self.composer
                        && let Some(command) = chats::completion(&input.text)
                    {
                        input.text = command.into();
                        input.cursor = input.text.len();
                    }
                }
                F(1) | F(3) | F(4) | F(6) => return chats::open(self, code),
                Char('o') if control => return chats::open(self, F(1)),
                F(7) => return preferences::open(self),
                F(8) => return connections::open(self),
                F(9) | F(10) | F(11) | F(12) => return attachments::open(self, code),
                Char('x') if control => self.attachments = Default::default(),
                Char('t') if control => return attachments::timed(self),
                Char('g') if control => {
                    self.leave_chat(false);
                    return items::tasks::chat_background(self);
                }
                Char('@') if self.composer.as_ref().is_some_and(|c| c.text.is_empty()) => {
                    return attachments::open(self, F(9));
                }
                Enter
                    if key.modifiers.contains(KeyModifiers::SHIFT)
                        || (self.preferences.ctrl_enter() && !control) =>
                {
                    if let Some(draft) = &mut self.composer {
                        self.error = draft.insert_message("\n");
                    }
                }
                Char('j') if control => {
                    if let Some(draft) = &mut self.composer {
                        self.error = draft.insert_message("\n");
                    }
                }
                Char('d') if control && self.preferences.ctrl_enter() => {
                    return self.input(KeyEvent::new(Enter, KeyModifiers::CONTROL));
                }
                Char('m' | 'M') if control && key.modifiers.contains(KeyModifiers::SHIFT) => {
                    return chats::open(self, code);
                }
                F(2) if self.offline.is_none() => {
                    let mut choices = self.desk.agent_programs().unwrap_or_else(|e| {
                        self.error = Some(e.to_string());
                        vec![]
                    });
                    if !self.desk.is_owner() || self.desk.session_id().is_some() {
                        choices.retain(|p| p.protocol != "tui");
                    }
                    choices.sort_by_key(|p| p.protocol == "tui");
                    choices.insert(
                        0,
                        AgentProgram {
                            name: "local".into(),
                            protocol: String::new(),
                            program: Default::default(),
                        },
                    );
                    let current = choices
                        .iter()
                        .position(|p| p.name == self.desk.agent_name())
                        .unwrap_or(0);
                    self.agents = Some((choices, current));
                }
                Esc => self.leave_chat(false),
                Char('b') if control => {
                    self.leave_chat(false);
                    self.open(Page::Today);
                }
                Char('p') if control => self.leave_chat(true),
                Char('n') if control => return Action::control(DeskAction::NewChat(String::new())),
                Char('r')
                    if control && self.composer.as_ref().is_some_and(|c| c.text.is_empty()) =>
                {
                    return attachments::recover(self);
                }
                Char('s') if control => self.picker = Some(self.desk.scope),
                PageUp | Up => {
                    self.chat_scroll = self
                        .chat_scroll
                        .saturating_add(if code == PageUp { 8 } else { 1 })
                        .min(self.transcript.max_scroll())
                }
                PageDown | Down => {
                    self.chat_scroll =
                        self.chat_scroll
                            .saturating_sub(if code == PageDown { 8 } else { 1 })
                }
                End if control => self.chat_scroll = 0,
                Home if control => self.chat_scroll = self.transcript.max_scroll(),
                Char('l') if control => self.chat_scroll = 0,
                Char('u') if control => return self.compose(""),
                _ => return self.input(key),
            }
            return Action::Draw;
        }
        if self.composer.is_some() {
            return self.input(key);
        }
        if code == Char('q') {
            return Action::Quit;
        }
        if self.help || self.detail {
            match code {
                Esc | Char('?') | Char('v') | Char('w') => {
                    self.help = false;
                    self.detail = false;
                    self.comparing = false;
                    self.viewport = Default::default();
                }
                _ => self.viewport.scroll(code),
            }
            return Action::Draw;
        }
        if self.desk.confirm {
            return match code {
                Char('w') if key.kind == KeyEventKind::Press && key.modifiers.is_empty() => {
                    self.detail = true;
                    self.comparing = true;
                    self.viewport = Default::default();
                    Action::Draw
                }
                Enter | Char('y')
                    if key.kind == KeyEventKind::Press
                        && self.can_confirm_plan()
                        && (code == Enter && key.modifiers.contains(KeyModifiers::CONTROL)
                            || code == Char('y') && key.modifiers.is_empty()) =>
                {
                    Action::control(DeskAction::Confirm)
                }
                Esc | Char('n') => Action::control(DeskAction::Cancel),
                _ => {
                    self.viewport.scroll(code);
                    Action::Draw
                }
            };
        }
        if self.inspect && matches!(code, Esc | F(4)) {
            self.inspect = false;
            return Action::Draw;
        }
        self.route(key)
    }

    fn plan_unresolved(&self) -> bool {
        self.plan_warning.is_some_and(|warning| {
            warning.id.is_none() || self.desk.plan.as_ref().map(|p| p.id) == warning.id
        }) || self
            .desk
            .plan
            .as_ref()
            .is_some_and(|p| self.desk.plan_needs_recheck(p.id))
    }

    fn can_confirm_plan(&self) -> bool {
        self.desk.can_confirm()
            && !self.plan_unresolved()
            && self.offline.is_none()
            && self
                .desk
                .plan
                .as_ref()
                .is_some_and(|plan| self.reviewed.permits(plan))
    }

    fn scope_index(&self, scope: Id) -> usize {
        self.desk
            .scopes
            .iter()
            .position(|s| s.id == scope)
            .unwrap_or(0)
    }

    fn start_turn(&mut self, body: &Submission) {
        if matches!(body, Submission::Attach(r) if r.sending())
            || matches!(body,Submission::Text(s) if s.split_whitespace().next()==Some("/ask"))
            || matches!(body, Submission::Control(DeskAction::Ask { .. }))
        {
            self.sent = self.composer.take();
            if self.chat {
                self.compose("");
            }
        }
    }

    fn edit_next(&mut self, event: Event) -> Action {
        use KeyCode::*;
        let Some(draft) = self.composer.as_mut() else {
            return Action::Draw;
        };
        self.error = match event {
            Event::Paste(text) => draft.insert_message(&text.replace("\r\n", "\n")),
            Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                Esc => return Action::Stop,
                PageUp => {
                    self.chat_scroll = self
                        .chat_scroll
                        .saturating_add(8)
                        .min(self.transcript.max_scroll());
                    None
                }
                PageDown => {
                    self.chat_scroll = self.chat_scroll.saturating_sub(8);
                    None
                }
                Enter
                    if k.modifiers.contains(KeyModifiers::SHIFT)
                        || (self.preferences.ctrl_enter()
                            && !k.modifiers.contains(KeyModifiers::CONTROL)) =>
                {
                    draft.insert_message("\n")
                }
                Enter => Some("当前回复尚未结束，下一条草稿不会自动发送".into()),
                _ => draft.edit(k),
            },
            _ => None,
        };
        Action::Draw
    }

    fn input(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        let focus = self.focus();
        if key.code == Char('y')
            && key.modifiers == KeyModifiers::CONTROL
            && key.kind == KeyEventKind::Press
            && self
                .composer
                .as_ref()
                .is_some_and(|c| matches!(c.field, Some(Field::Plan(_))))
        {
            return render::copy_plan(self);
        }
        if self.inbox_frozen() {
            if key.code == Esc {
                self.close_inbox_editor();
            } else {
                self.error = Some("正在核对收件结果 · Esc 关闭".into());
            }
            return Action::Draw;
        }
        if let Some(action) = calendar::free_key(self, key) {
            return action;
        }
        if self.chat
            && key.code == Enter
            && key.kind == KeyEventKind::Press
            && let Some(action) = attachments::submit(self)
        {
            return action;
        }
        let plan_unresolved = self.plan_unresolved();
        if let Some(input) = &mut self.composer {
            let contextual = input.contextual();
            match key.code {
                Esc => self.composer = None,
                Enter if key.kind != KeyEventKind::Press => {}
                Enter if input.text.trim().is_empty() && self.chat => {}
                Enter
                    if plan_unresolved
                        && (matches!(input.field, Some(Field::Plan(_)))
                            || input.field.is_none()
                                && matches!(
                                    input.text.split_whitespace().next(),
                                    Some("/set" | "/toggle" | "/confirm")
                                )) =>
                {
                    self.error =
                        Some("计划回执待核对，勿重发。请保留输入，按 Esc 后用 /plan 重读".into());
                }
                Enter
                    if matches!(input.field, Some(Field::File(_) | Field::FileAt(_)))
                        && !self.inbox.current(&self.desk) =>
                {
                    self.error = Some("收件已变化，请按 Esc 后用 r 重读".into());
                }
                Enter
                    if input.text.trim().is_empty()
                        && input.field.is_some()
                        && !matches!(input.field, Some(Field::File(_))) =>
                {
                    self.error = Some("请输入内容，或按 Esc 取消".into())
                }
                Enter if input.text.trim().is_empty() => self.composer = None,
                Enter
                    if (matches!(
                        input.field,
                        Some(Field::Time | Field::Append | Field::FileAt(_))
                    ) || (input.field.is_none()
                        && input.text.trim_start().starts_with("/time ")))
                        && input.date != self.desk.view.date =>
                {
                    self.error = Some("日期已变化，请按 Esc 重新安排".into());
                }
                Enter
                    if input.field.is_none()
                        && Desk::shares_focus(&input.text)
                        && input.target
                            != self
                                .desk
                                .view
                                .rows
                                .iter()
                                .find(|r| Some(r.item.id) == focus)
                                .map(|r| super::daily::escaped(&r.item.title)) =>
                {
                    self.error = Some("将分享的工作已变化，请清空后重新输入 · Ctrl+U".into());
                }
                Enter
                    if contextual
                        && (focus != input.focus
                            || matches!(input.field, None | Some(Field::Plan(_)))
                                && self.desk.plan.as_ref().map(|p| (&p.id, &p.proof))
                                    != input.plan.as_ref().map(|(id, proof)| (id, proof))) =>
                {
                    self.error = Some("工作或计划已变化，请按 Esc 重新选择".into());
                }
                Enter if contextual && input.version != self.version => {
                    input.version = self.version;
                    self.error = Some("输入期间工作区有更新，请核对目标后再按 Enter".into());
                }
                Enter => match input.send(&self.desk) {
                    Ok(Action::Send(Submission::Text(ref text)))
                        if text.split_whitespace().next() == Some("/confirm")
                            && !self.can_confirm_plan() =>
                    {
                        self.error = Some("请先重新核对计划，未提交".into());
                    }
                    Ok(action) => return action,
                    Err(error) => self.error = Some(error.to_string()),
                },
                Tab if matches!(
                    input.field,
                    Some(Field::Time | Field::Append | Field::FileAt(_))
                ) =>
                {
                    self.error = input.insert(" ")
                }
                _ if matches!(input.field, Some(Field::File(_))) => {}
                _ => self.error = input.edit(key),
            }
        }
        Action::Draw
    }

    fn navigate(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        self.feedback = None;
        let focus = self.focus();
        let code = key.code;
        let plan = self.lane == PLAN;
        match code {
            Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => self.lane = PLAN,
            Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.picker = Some(self.desk.scope)
            }
            F(4) if !plan
                && self.wide.get()
                && !matches!(self.page, Page::Center | Page::Graph) =>
            {
                self.hide_details = !self.hide_details
            }
            F(4) if !plan => self.inspect = !self.inspect,
            Char('/') => return self.compose("/"),
            Char('i' | 'c') => self.open_chat(),
            Char('s') => self.picker = Some(self.desk.scope),
            Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => self.open_chat(),
            Char(_)
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {}
            Char(',' | '.') if !plan => return calendar::segments::step(self, code == Char('.')),
            Char('t' | 'M' | 'm' | '+' | 'n')
                if !plan && !calendar::segments::can_schedule(&self.desk) =>
            {
                self.error = Some("当前范围没有排期权限。".into());
            }
            Char('a' | 'x' | 'd' | 'e') if !plan && !self.desk.can_write_work() => {
                self.error = Some("当前范围缺少 write 权限，不能直接创建或完成工作。".into());
            }
            Char('a') if !plan => return self.edit(Field::Add),
            Char('n') if !plan && self.row().is_none_or(|r| r.item.block.is_none()) => {
                self.error = Some("所选工作没有可取消的安排。".into());
            }
            Char('x') if !plan && self.row().is_some_and(|r| !r.ready) => {
                return Action::control(DeskAction::Why);
            }
            Char('n')
                if !plan
                    && key.kind == KeyEventKind::Press
                    && self.row().is_some_and(|r| !r.item.extra_blocks.is_empty()) =>
            {
                return calendar::segments::remove(self);
            }
            Char('x' | 'n') if !plan && key.kind == KeyEventKind::Press && focus.is_some() => {
                return Action::control(if code == Char('x') {
                    DeskAction::Done
                } else {
                    DeskAction::Unschedule
                });
            }
            Char('t' | 'M') if !plan => return calendar::schedule(self, code == Char('M')),
            Char('m' | '+') if !plan => return self.edit(Field::Time),
            Char('d') if !plan => return self.edit(Field::Due),
            Char('e') if plan => return self.edit(Field::Plan(self.selected[PLAN])),
            Char('e') => return self.edit(Field::Rename),
            Char(' ') if plan => return Action::control(DeskAction::Toggle(self.selected[PLAN])),
            Char('u')
                if plan
                    && key.kind == KeyEventKind::Press
                    && self
                        .desk
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                return Action::control(DeskAction::Review);
            }
            Enter if plan => return Action::control(DeskAction::Review),
            Enter if self.lane < PLAN => return Action::control(DeskAction::Why),
            Char('z') => return Action::control(DeskAction::NewPlan),
            Char('r') => return Action::Send(Submission::Reconnect),
            Char('[' | ']') if !self.desk.plans.is_empty() => {
                let plans = &self.desk.plans;
                let pos = plans.iter().position(|summary| {
                    self.desk.plan.as_ref().is_some_and(|p| p.id == summary.id)
                });
                let target = pos.map_or(0, |i| {
                    if code == Char(']') {
                        (i + 1) % plans.len()
                    } else {
                        (i + plans.len() - 1) % plans.len()
                    }
                });
                return Action::control(DeskAction::PlanAt(target));
            }
            Char('v') if self.desk.plan.is_some() => {
                self.detail = true;
                self.viewport = Default::default();
            }
            Char('p') => self.lane = PLAN,
            Char('1') => self.lane = PENDING,
            Char('2') => self.lane = READY,
            Char('3') => self.lane = TIMELINE,
            Esc => self.lane = self.filter,
            Right => self.lane = TIMELINE,
            Left => self.lane = self.filter,
            Tab => {
                self.lane = if plan {
                    self.filter
                } else {
                    (self.lane + 1) % PLAN
                }
            }
            BackTab => {
                self.lane = if plan {
                    self.filter
                } else {
                    (self.lane + 2) % PLAN
                }
            }
            _ => {
                let len = self.len(self.lane);
                super::workbench::move_cursor(&mut self.selected[self.lane], len, code);
            }
        }
        self.sync_filter();
        if self.lane == PLAN {
            self.inspect = false;
        }
        if matches!(code, Tab | BackTab | Left | Right | Esc | Char('1'..='3'))
            && self.lane < PLAN
            && let Some(i) = self.groups[self.lane]
                .iter()
                .position(|&i| Some(self.desk.view.rows[i].item.id) == focus)
        {
            self.selected[self.lane] = i;
        }
        if self.lane < PLAN {
            self.desk.focus = self.focus();
        }
        Action::Draw
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Field {
    Add,
    AddAt(mcbtodo_domain::workspace::TimeBlock),
    Capture,
    File(Id),
    FileAt(Id),
    Rename,
    Due,
    Time,
    Append,
    Plan(usize),
}

struct Composer {
    text: String,
    recalled_for: Option<Box<attachments::Recipient>>,
    cursor: usize,
    version: u64,
    focus: Option<Id>,
    target: Option<String>,
    plan: Option<(Id, String)>,
    field: Option<Field>,
    segment: Option<calendar::segments::Selection>,
    date: chrono::NaiveDate,
    replace: bool,
}

impl Composer {
    fn send(&self, desk: &Desk) -> Result<Action> {
        let value = self.text.trim();
        Ok(Action::control(match self.field {
            None => {
                anyhow::ensure!(
                    !self.text.contains('\n')
                        || !value.starts_with('/')
                        || value.split_whitespace().next() == Some("/ask"),
                    "工作台命令只接受单行输入"
                );
                return Ok(Action::text(&self.text));
            }
            Some(Field::Add | Field::AddAt(_)) => DeskAction::Add(value.into()),
            Some(field @ (Field::Capture | Field::File(_) | Field::FileAt(_))) => {
                return inbox::submit(desk, field, value);
            }
            Some(Field::Rename) => DeskAction::Rename(value.into()),
            Some(Field::Due) if value == "-" => DeskAction::Due(None),
            Some(Field::Due) => DeskAction::Due(Some(value.parse()?)),
            Some(Field::Append) => {
                return self
                    .segment
                    .as_ref()
                    .context("请重新选择工作")?
                    .schedule(desk, value);
            }
            Some(Field::Time) => {
                if let Some(segment) = &self.segment {
                    return segment.schedule(desk, value);
                }
                DeskAction::schedule(value)?
            }
            Some(Field::Plan(row)) => {
                DeskAction::plan_row(desk.plan.as_ref().context("没有这份计划")?, row, value)?
            }
        }))
    }

    fn contextual(&self) -> bool {
        if self.recalled_for.is_some() {
            return true;
        }
        if let Some(field) = self.field {
            return field != Field::Add;
        }
        matches!(
            self.text.split_whitespace().next(),
            Some(
                "/done"
                    | "/quick"
                    | "/unschedule"
                    | "/undo"
                    | "/ask"
                    | "/scope"
                    | "/switch"
                    | "/due"
                    | "/clear"
                    | "/edit"
                    | "/time"
                    | "/toggle"
                    | "/set"
                    | "/review"
                    | "/confirm"
                    | "/plan"
            )
        )
    }

    fn insert_message(&mut self, text: &str) -> Option<String> {
        if self.text.len() + text.len() > 4096
            || text
                .split('\n')
                .any(|line| super::daily::escaped(line) != line)
        {
            return Some("消息过长或含控制字符，本次输入已忽略".into());
        }
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
        None
    }
    fn insert(&mut self, text: &str) -> Option<String> {
        if text.len() > 4096
            || (!self.replace && self.text.len() + text.len() > 4096)
            || super::daily::escaped(text) != text
        {
            return Some("请使用单行短文本，已忽略本次输入".into());
        }
        if self.replace {
            self.text.clear();
            self.cursor = 0;
            self.replace = false;
        }
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
        None
    }
    fn edit(&mut self, key: KeyEvent) -> Option<String> {
        use KeyCode::*;
        if self.replace && !matches!(key.code, Char(_)) {
            self.replace = false;
            if matches!(key.code, Backspace | Delete) {
                self.text.clear();
                self.cursor = 0;
                return None;
            }
        }
        let prev = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        match key.code {
            Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.text.clear();
                self.cursor = 0;
                self.replace = false;
            }
            Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                return self.insert(ch.encode_utf8(&mut [0; 4]));
            }
            Home => self.cursor = 0,
            End => self.cursor = self.text.len(),
            Left => self.cursor = prev,
            Right => self.cursor = next,
            Backspace => {
                self.text.drain(prev..self.cursor);
                self.cursor = prev;
            }
            Delete => {
                self.text.drain(self.cursor..next);
            }
            _ => {}
        }
        None
    }
}
