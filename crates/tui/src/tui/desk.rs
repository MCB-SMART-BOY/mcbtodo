//! The terminal owns navigation and the composer. Desk owns the conversation,
//! plan revisions, confirmation, day and all requests to the workspace.
use std::{cell::Cell, collections::HashMap, sync::mpsc, time::Duration};

use anyhow::{Context, Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::desk::{AgentApproval, AgentSelection, Desk, DeskAction, Message};
use mcbtodo_domain::{Edit, Id, planning::PlanStatus, workspace::service::Row};
use mcbtodo_platform::TuiTheme;

use super::{review::ReviewViewport, session, theme::Theme};

mod render;
#[cfg(test)]
mod tests;

const PENDING: usize = 0;
const READY: usize = 1;
const TIMELINE: usize = 2;
const PLAN: usize = 3;

/// Run the resident, single-root workspace in the foreground terminal.
pub fn run_workspace(desk: Desk, chat: bool) -> Result<()> {
    session::require_terminal()?;
    let theme = Theme::for_session(TuiTheme::Default, session::no_color_requested());
    let (mut screen, mut terminal) = session::Screen::enter()?;
    screen.set_command_paste(true)?;
    let (commands, input) = mpsc::channel();
    let (output, updates) = mpsc::channel();
    let mut ui = Ui::new(desk.clone());
    if chat {
        ui.open_chat();
    }
    std::thread::spawn(move || serve(desk, input, output));

    let mut draw = true;
    loop {
        match updates.try_recv() {
            Ok(update) => {
                ui.receive(update);
                draw = true;
            }
            Err(mpsc::TryRecvError::Disconnected) => bail!("工作区连接已关闭，请检查提交结果"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if ui.busy {
            draw |= ui.show_approval(ui.desk.agent_approval());
            if ui.chat {
                draw |= ui.show_progress(ui.desk.streaming());
            }
        }
        if draw {
            terminal.draw(|frame| render::draw(frame, &ui, theme))?;
            draw = false;
        }
        if event::poll(Duration::from_millis(35))? {
            match ui.handle(event::read()?) {
                Action::Quit => return Ok(()),
                Action::Answer { id, allow } => {
                    ui.desk.answer_agent(id, allow);
                }
                Action::Stop => {
                    ui.desk.cancel_agent();
                }
                Action::Send(body) => {
                    commands.send(Request {
                        version: ui.version,
                        focus: ui.focus(),
                        transcript: ui.agents.is_none() && (ui.chat || body.uses_transcript()),
                        body,
                    })?;
                    ui.busy = true;
                    ui.error = None;
                }
                Action::Draw => {}
            }
            draw = true;
        }
    }
}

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
    error: Option<String>,
}

// A single serial queue prevents a delayed poll from replacing a newer receipt.
// Never retry an edit after a transport failure or reinterpret a stale row number.
fn serve(mut desk: Desk, input: mpsc::Receiver<Request>, output: mpsc::Sender<Update>) {
    let mut version = 0;
    let mut offline = false;
    loop {
        let mut feedback = None;
        let (reply, result) = match input.recv_timeout(Duration::from_millis(750)) {
            Ok(request) => {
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
                    if request.transcript || request.body.changes_scope() {
                        request.body.dispatch(&mut desk, true)
                    } else {
                        // Keep board-only actions out of the local conversation.
                        let history = std::mem::take(&mut desk.messages);
                        let result = request.body.dispatch(&mut desk, false);
                        feedback = desk.messages.pop().filter(|m| !m.user).map(|m| m.text);
                        desk.messages = history;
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
        let error = result.err().map(|e| format!("{e:#}"));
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
    Quit,
    Send(Submission),
    Answer { id: u64, allow: bool },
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
            Self::Reconnect => false,
        }
    }

    fn changes_scope(&self) -> bool {
        match self {
            Self::Control(DeskAction::Scope(_)) => true,
            Self::Text(text) => text.starts_with("/scope "),
            _ => false,
        }
    }

    fn dispatch(&self, desk: &mut Desk, recorded: bool) -> Result<()> {
        match self {
            Self::Text(text) if recorded => desk.send(text),
            Self::Text(text) => desk.send_ephemeral(text),
            Self::Control(action) if recorded => desk.execute_recorded(action.clone()),
            Self::Control(action) => desk.execute(action.clone()),
            Self::Reconnect => unreachable!("connection handled before dispatch"),
        }
    }
}

struct Ui {
    desk: Desk,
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
    chat: bool,
    drafts: HashMap<(Id, Id), Composer>,
    progress: Option<Message>,
    approval: Option<AgentApproval>,
    // A key can answer only the request that was rendered in the last frame.
    visible: Cell<Option<(u64, bool)>>,
    agents: Option<(Vec<String>, usize)>,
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
        let groups = desk.group_indices();
        let lane = groups.iter().position(|g| !g.is_empty()).unwrap_or(0);
        Self {
            desk,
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
        self.groups[self.lane]
            .get(self.selected[self.lane])
            .map(|&i| self.desk.view.rows[i].item.id)
    }

    fn row(&self) -> Option<&Row> {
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
        self.approval = next;
        true
    }

    fn receive(&mut self, update: Update) {
        self.show_progress(None);
        self.show_approval(None);
        let previous = self.focus();
        let old_plan = self.desk.plan.as_ref().map(|p| p.id);
        let finished = update.reply.is_some();
        let (control, text) = match &update.reply {
            Some(Submission::Control(action)) => (Some(action), None),
            Some(Submission::Text(text)) => (None, Some(text.as_str())),
            _ => (None, None),
        };
        let reconnect = matches!(update.reply, Some(Submission::Reconnect));
        let choosing = finished && self.agents.take().is_some();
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
        self.desk = update.desk;
        if board_changed {
            self.groups = self.desk.group_indices();
        }
        if reconnect {
            self.busy = false;
            self.offline = update.error;
            if self.offline.is_none() {
                self.feedback = Some("已重新连接。请核对上次操作结果。".into());
            }
        } else if finished {
            self.busy = false;
            self.error = update.error;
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
                self.composer = None;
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
            self.offline = update.error;
        }
        if self.desk.plan.as_ref().map(|p| p.id) != old_plan {
            self.selected[PLAN] = 0;
            self.detail = false;
        }
        self.selected[PLAN] = self.selected[PLAN].min(self.len(PLAN).saturating_sub(1));
        let focus = if finished && !reconnect {
            self.desk.focus
        } else {
            previous
        };
        if board_changed || focus != previous || finished {
            self.retain_focus(focus);
        }
        self.sync_filter();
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
            self.desk.focus = self.focus();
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
            if let Some(saved) = self
                .drafts
                .remove(&(self.desk.scope, self.desk.conversation_id()))
            {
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
            self.drafts
                .insert((self.desk.scope, self.desk.conversation_id()), draft);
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
            text,
            version: self.version,
            focus,
            target,
            field: None,
            date: self.desk.view.date,
            replace: false,
            plan: self.desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        });
        Action::Draw
    }

    fn edit(&mut self, field: Field) -> Action {
        let initial = match (field, self.row()) {
            (Field::Add, _) => String::new(),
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
            (Field::Rename, Some(row)) => super::daily::escaped(&row.item.title),
            (Field::Due, Some(row)) => row.item.due.map(|d| d.to_string()).unwrap_or_default(),
            (Field::Time, Some(row)) => row
                .item
                .block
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
        self.compose(initial);
        if let Some(input) = &mut self.composer {
            input.field = Some(field);
            input.replace = !input.text.is_empty() && !matches!(field, Field::Plan(_));
        }
        Action::Draw
    }

    fn handle(&mut self, event: Event) -> Action {
        match self.action(event) {
            Action::Send(body) if self.offline.is_some() && body != Submission::Reconnect => {
                Action::Draw
            }
            action => action,
        }
    }

    fn action(&mut self, event: Event) -> Action {
        use KeyCode::*;
        if matches!(event, Event::Key(KeyEvent{code: Char('c'),modifiers,..}) if modifiers.contains(KeyModifiers::CONTROL))
        {
            if self.busy && self.desk.agent_running() {
                return Action::Stop;
            }
            return Action::Quit;
        }
        if self.busy {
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
        if let Event::Paste(text) = event {
            if self.picker.is_none()
                && self.agents.is_none()
                && let Some(composer) = &mut self.composer
            {
                self.error = composer.insert(&text);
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
        if let Some((choices, current)) = &mut self.agents {
            match code {
                Esc | F(2) => self.agents = None,
                Enter if self.offline.is_none() && key.kind == KeyEventKind::Press => {
                    return Action::control(DeskAction::Agent(AgentSelection::Select(
                        choices[*current].clone(),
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
            match code {
                F(2) if self.offline.is_none() => {
                    let choices = self.desk.agent_choices();
                    let current = choices
                        .iter()
                        .position(|s| s == self.desk.agent_name())
                        .unwrap_or(0);
                    self.agents = Some((choices, current));
                }
                Esc => self.leave_chat(false),
                Char('b' | 'p') if control => self.leave_chat(code == Char('p')),
                Char('n') if control => return Action::control(DeskAction::NewChat(String::new())),
                Char('r')
                    if control && self.composer.as_ref().is_some_and(|c| c.text.is_empty()) =>
                {
                    if let Some(prompt) = self.desk.retry_prompt() {
                        return self.compose(prompt);
                    }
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
                Esc | Char('?') | Char('v') => {
                    self.help = false;
                    self.detail = false;
                }
                _ => self.viewport.scroll(code),
            }
            return Action::Draw;
        }
        if self.desk.confirm {
            return match code {
                Char('y') if key.kind == KeyEventKind::Press => {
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
        self.navigate(key)
    }

    fn scope_index(&self, scope: Id) -> usize {
        self.desk
            .scopes
            .iter()
            .position(|s| s.id == scope)
            .unwrap_or(0)
    }

    fn input(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        let focus = self.focus();
        if let Some(input) = &mut self.composer {
            let contextual = input.contextual();
            match key.code {
                Esc => self.composer = None,
                Enter if key.kind != KeyEventKind::Press => {}
                Enter if input.text.trim().is_empty() && self.chat => {}
                Enter if input.text.trim().is_empty() && input.field.is_some() => {
                    self.error = Some("请输入内容，或按 Esc 取消".into())
                }
                Enter if input.text.trim().is_empty() => self.composer = None,
                Enter
                    if (input.field == Some(Field::Time)
                        || (input.field.is_none()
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
                    Ok(action) => return action,
                    Err(error) => self.error = Some(error.to_string()),
                },
                Tab if input.field == Some(Field::Time) => self.error = input.insert(" "),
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
            F(4) if !plan => self.inspect = !self.inspect,
            PageUp | PageDown if !plan => {
                let date = self.desk.view.date;
                if let Some(date) = if code == PageUp {
                    date.pred_opt()
                } else {
                    date.succ_opt()
                } {
                    return Action::control(DeskAction::Day(Some(date)));
                }
            }
            Char('g') if !plan => return Action::control(DeskAction::Day(None)),
            Char('/') => return self.compose("/"),
            Char('i' | 'c') => self.open_chat(),
            Char('s') => self.picker = Some(self.desk.scope),
            Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => self.open_chat(),
            Char(_)
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {}
            Char('a' | 'x' | 't' | 'm' | '+' | 'd' | 'e' | 'n' | 'u')
                if !plan && !self.desk.can_write_work() =>
            {
                self.error = Some("当前范围缺少 write 权限，不能直接创建或完成工作。".into());
            }
            Char('a') if !plan => return self.edit(Field::Add),
            Char('n') if !plan && self.row().is_none_or(|r| r.item.block.is_none()) => {
                self.error = Some("所选工作没有可取消的安排。".into());
            }
            Char('x') if !plan && self.row().is_some_and(|r| !r.ready) => {
                return Action::control(DeskAction::Why);
            }
            Char('x' | 'n') if !plan && key.kind == KeyEventKind::Press && focus.is_some() => {
                return Action::control(if code == Char('x') {
                    DeskAction::Done
                } else {
                    DeskAction::Unschedule
                });
            }
            Char('t' | 'm' | '+') if !plan => return self.edit(Field::Time),
            Char('d') if !plan => return self.edit(Field::Due),
            Char('e') if plan => return self.edit(Field::Plan(self.selected[PLAN])),
            Char('e') => return self.edit(Field::Rename),
            Char(' ') if plan => return Action::control(DeskAction::Toggle(self.selected[PLAN])),
            Char('u') if !plan && key.kind == KeyEventKind::Press => {
                if self.desk.can_undo() {
                    return Action::control(DeskAction::Undo);
                }
                self.error = Some("此范围没有可撤回的单项操作。按 p 查看共享计划。".into());
            }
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
            Char('?') => {
                self.help = true;
                self.viewport = Default::default();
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
        if matches!(
            code,
            Tab | BackTab | Left | Right | Esc | Char('1' | '2' | '3')
        ) && self.lane < PLAN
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
    Rename,
    Due,
    Time,
    Plan(usize),
}

struct Composer {
    text: String,
    cursor: usize,
    version: u64,
    focus: Option<Id>,
    target: Option<String>,
    plan: Option<(Id, String)>,
    field: Option<Field>,
    date: chrono::NaiveDate,
    replace: bool,
}

impl Composer {
    fn send(&self, desk: &Desk) -> Result<Action> {
        let value = self.text.trim();
        Ok(Action::control(match self.field {
            None => return Ok(Action::text(&self.text)),
            Some(Field::Add) => DeskAction::Add(value.into()),
            Some(Field::Rename) => DeskAction::Rename(value.into()),
            Some(Field::Due) if value == "-" => DeskAction::Due(None),
            Some(Field::Due) => DeskAction::Due(Some(value.parse()?)),
            Some(Field::Time) => DeskAction::schedule(value)?,
            Some(Field::Plan(row)) => {
                DeskAction::plan_row(desk.plan.as_ref().context("没有这份计划")?, row, value)?
            }
        }))
    }

    fn contextual(&self) -> bool {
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
