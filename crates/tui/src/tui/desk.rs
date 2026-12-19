//! The terminal owns navigation and the composer. Desk owns the conversation,
//! plan revisions, confirmation, day and all requests to the workspace.
use std::{collections::HashMap, sync::mpsc, time::Duration};

use anyhow::{Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::desk::Desk;
use mcbtodo_domain::{Edit, Id, planning::PlanStatus};
use mcbtodo_platform::TuiTheme;

use super::{review::ReviewViewport, session, theme::Theme};

mod render;
#[cfg(test)]
mod tests;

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
        if draw {
            terminal.draw(|frame| render::draw(frame, &ui, theme))?;
            draw = false;
        }
        if event::poll(Duration::from_millis(35))? {
            match ui.handle(event::read()?) {
                Action::Quit => return Ok(()),
                Action::Send(body) => {
                    commands.send(Request {
                        version: ui.version,
                        focus: ui.focus(),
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
    focus: Option<Id>,
    body: String,
}

struct Update {
    version: u64,
    desk: Desk,
    reply: Option<String>,
    error: Option<String>,
}

// A single serial queue prevents a delayed poll from replacing a newer receipt.
// Never retry an edit after a transport failure or reinterpret a stale row number.
fn serve(mut desk: Desk, input: mpsc::Receiver<Request>, output: mpsc::Sender<Update>) {
    let mut version = 0;
    let mut offline = false;
    loop {
        let (reply, result) = match input.recv_timeout(Duration::from_millis(750)) {
            Ok(request) => {
                let result = if request.body.is_empty() {
                    desk.refresh().map(drop)
                } else if request.version != version {
                    Err(anyhow::anyhow!("工作区已更新，请核对后重试"))
                } else {
                    desk.focus = request.focus;
                    desk.send(&request.body)
                };
                (Some(request.body), result)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let change = desk.refresh();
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
    Send(String),
    Draw,
}

impl Action {
    fn send(command: &str) -> Self {
        Self::Send(command.to_owned())
    }
}

struct Ui {
    desk: Desk,
    groups: [Vec<usize>; 3],
    lane: usize,
    selected: [usize; 4],
    version: u64,
    busy: bool,
    error: Option<String>,
    offline: Option<String>,
    composer: Option<Composer>,
    chat: bool,
    drafts: HashMap<Id, Composer>,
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
            selected: [0; 4],
            version: 0,
            busy: false,
            error: None,
            offline: None,
            composer: None,
            chat: false,
            drafts: HashMap::new(),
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

    fn receive(&mut self, update: Update) {
        let previous = self.focus();
        let old_plan = self.desk.plan.as_ref().map(|p| p.id);
        let finished = update.reply.is_some();
        self.version = update.version;
        let switching = self.desk.scope != update.desk.scope;
        let board_changed = switching
            || self.desk.view.cursor != update.desk.view.cursor
            || self.desk.view.date != update.desk.view.date;
        if switching {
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
        if update.desk.messages.last().map(|m| &m.text)
            != self.desk.messages.last().map(|m| &m.text)
            && !self.chat
            && !switching
        {
            self.feedback = update
                .desk
                .messages
                .last()
                .filter(|m| !m.user)
                .map(|m| m.text.clone());
        }
        self.desk = update.desk;
        if board_changed {
            self.groups = self.desk.group_indices();
        }
        if finished {
            self.busy = false;
            self.error = update.error;
            if self.error.is_none() {
                self.composer = None;
                self.viewport = Default::default();
                let command = update
                    .reply
                    .as_deref()
                    .and_then(|msg| msg.split_whitespace().next());
                if self.desk.confirm {
                    self.chat = false;
                }
                match command {
                    Some("/plan" | "/review" | "/confirm" | "/cancel") => self.lane = PLAN,
                    Some("/due" | "/edit" | "/time" | "/toggle" | "/set" | "/clear")
                        if !self.chat =>
                    {
                        self.lane = PLAN
                    }
                    Some("/new" | "/add" | "/done" | "/day" | "/focus") => self.lane = 0,
                    Some("/help" | "/scopes") => self.open_chat(),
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
        let focus = if finished { self.desk.focus } else { previous };
        if board_changed || focus != previous {
            self.retain_focus(focus);
        }
        if switching {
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
        if self.lane < PLAN
            && let Some(lane) = containing
        {
            self.lane = lane;
        }
        if self.lane < PLAN {
            self.desk.focus = self.focus();
        }
    }

    fn open_chat(&mut self) {
        if !self.chat {
            self.chat = true;
            self.feedback = None;
            if let Some(saved) = self.drafts.remove(&self.desk.scope) {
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
            self.drafts.insert(self.desk.scope, draft);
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
            plan: self.desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        });
        Action::Draw
    }

    fn handle(&mut self, event: Event) -> Action {
        use KeyCode::*;
        if matches!(event, Event::Key(KeyEvent{code: Char('c'),modifiers,..}) if modifiers.contains(KeyModifiers::CONTROL))
        {
            return Action::Quit;
        }
        if self.busy {
            return Action::Draw;
        }
        if let Event::Paste(text) = event {
            if self.picker.is_none()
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
        if let Some(scope) = self.picker {
            let mut index = self.scope_index(scope);
            match code {
                Esc => self.picker = None,
                Enter if scope == self.desk.scope => {
                    self.picker = None;
                    self.open_chat();
                }
                Enter => return Action::Send(format!("/scope {scope}")),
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
                Esc => self.leave_chat(false),
                Char('b' | 'p') if control => self.leave_chat(code == Char('p')),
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
                Char('y') if key.kind == KeyEventKind::Press => Action::send("/confirm"),
                Esc | Char('n') => Action::send("/cancel"),
                _ => {
                    self.viewport.scroll(code);
                    Action::Draw
                }
            };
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
                Enter if input.text.trim().is_empty() && self.chat => {}
                Enter if input.text.trim().is_empty() => self.composer = None,
                Enter
                    if Desk::shares_focus(&input.text)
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
                            || self.desk.plan.as_ref().map(|p| (&p.id, &p.proof))
                                != input.plan.as_ref().map(|(id, proof)| (id, proof))) =>
                {
                    self.error = Some("工作或计划已变化，请重新选择 · Ctrl+U 清空".into());
                }
                Enter if contextual && input.version != self.version => {
                    input.version = self.version;
                    self.error = Some("输入期间工作区有更新，请核对目标后再按 Enter".into());
                }
                Enter => return Action::send(&input.text),
                _ => self.error = input.edit(key),
            }
        }
        Action::Draw
    }

    fn navigate(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        let focus = self.focus();
        let code = key.code;
        let plan = self.lane == PLAN;
        let n = self.selected[PLAN] + 1;
        match code {
            Char('/') => return self.compose("/"),
            Char('i' | 'c') => self.open_chat(),
            Char('s') => self.picker = Some(self.desk.scope),
            Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => self.open_chat(),
            Char('a') => return self.compose("/add "),
            Char('x') => return self.compose("/done"),
            Char('t' | '+') => return self.compose(format!("/time {}T", self.desk.view.date)),
            Char('d') => return self.compose("/due "),
            Char('e') if plan => {
                let mut prompt = format!("/set {n} ");
                if let Some(p) = &self.desk.plan
                    && let Some(row) = p.rows.get(n - 1)
                    && let Edit::Schedule { start, .. } = &row.edit
                {
                    let date = mcbtodo_domain::edit::parse_start(start, self.desk.zone)
                        .map_or(self.desk.view.date, |t| t.date_naive());
                    prompt.push_str(&format!("{date}T"));
                }
                return self.compose(prompt);
            }
            Char('e') => return self.compose("/edit "),
            Char(' ') if plan => return Action::Send(format!("/toggle {n}")),
            Char('u')
                if self
                    .desk
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                return Action::send("/review");
            }
            Enter if plan => return Action::send("/review"),
            Enter if self.lane < PLAN => return Action::send("/why"),
            Char('z') => return Action::send("/new"),
            Char('r') => return Action::send(""),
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
                return Action::Send(format!("/plan {}", target + 1));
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
            Esc => self.lane = 0,
            Tab | Right => self.lane = (self.lane + 1) % 4,
            BackTab | Left => self.lane = (self.lane + 3) % 4,
            _ => {
                let len = self.len(self.lane);
                super::workbench::move_cursor(&mut self.selected[self.lane], len, code);
            }
        }
        if matches!(code, Tab | BackTab | Left | Right | Esc)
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

struct Composer {
    text: String,
    cursor: usize,
    version: u64,
    focus: Option<Id>,
    target: Option<String>,
    plan: Option<(Id, String)>,
}

impl Composer {
    fn contextual(&self) -> bool {
        matches!(
            self.text.split_whitespace().next(),
            Some(
                "/done"
                    | "/ask"
                    | "/scope"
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
        if self.text.len() + text.len() > 4096 || super::daily::escaped(text) != text {
            return Some("请使用单行短文本，已忽略本次输入".into());
        }
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
        None
    }
    fn edit(&mut self, key: KeyEvent) -> Option<String> {
        use KeyCode::*;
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
