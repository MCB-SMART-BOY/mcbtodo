//! Daily Markdown shortcuts and device-local focus / notification state.
//! The daemon stays the sole authority. No SQLite work is started or edited.
use super::*;
use crossterm::event::KeyCode::*;
use daily::escaped;
use mcbtodo_client::daemon_client::{self, TimerState, TimerStatus};
use review::ReviewViewport;
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};
mod navigation;
pub(super) mod pointer;
mod reminders;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Controls {
    pub(super) pointer: Rc<pointer::Pointer>,
    timer: Clock,
    pub(super) light: bool,
    inbox: reminders::Inbox,
    navigation: navigation::Navigation,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Step {
    Reminders(i8),
    Submit,
    Details,
    Find(Id, Option<mcbtodo_domain::time::DateTimeSpan>),
    Locate(navigation::Visit),
}

pub(super) struct Panel<'a> {
    pub(super) heading: String,
    pub(super) tip: &'static str,
    pub(super) notice: String,
    pub(super) body: Body<'a>,
}
pub(super) enum Body<'a> {
    Text(&'a ReviewViewport, String),
    List {
        query: Option<&'a str>,
        lines: Vec<String>,
        selected: usize,
    },
    Form {
        fields: [(&'static str, &'a str); 2],
        active: usize,
    },
}

#[derive(Default)]
struct Clock {
    next: Option<Instant>,
    read: Option<Receiver<Result<TimerStatus>>>,
    status: Option<TimerStatus>,
    error: Option<String>,
}

impl Clock {
    fn receive(&mut self, result: Result<TimerStatus>) {
        self.next = Some(Instant::now() + Duration::from_secs(2));
        match result {
            Ok(status) => {
                self.status = Some(status);
                self.error = None;
            }
            Err(e) => self.error = Some(escaped(&e.to_string())),
        }
    }
    fn poll(&mut self, paths: &WorkspacePaths) -> bool {
        if let Some(read) = &self.read {
            let result = match read.try_recv() {
                Err(TryRecvError::Empty) => return false,
                Ok(status) => status,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("专注计时读取已中断")),
            };
            self.read = None;
            self.receive(result);
            return true;
        }
        if self.next.is_none_or(|at| Instant::now() >= at) {
            let (tx, rx) = mpsc::channel();
            let paths = paths.clone();
            match std::thread::Builder::new()
                .name("markdown-focus".into())
                .spawn(move || {
                    let _ = tx.send(daemon_client::timer(&paths, TimerOperation::Status));
                }) {
                Ok(_) => self.read = Some(rx),
                Err(e) => {
                    self.receive(Err(e.into()));
                    return true;
                }
            }
        }
        false
    }
    fn line(&self) -> Option<String> {
        if let Some(e) = &self.error {
            return Some(format!("专注计时不可用 · Ctrl+R 提醒收件 · {e}"));
        }
        let status = self.status.as_ref()?;
        let label = match status.state {
            TimerState::Idle => "本机专注 · 已停止",
            TimerState::Running => "本机专注 · 计时中",
            TimerState::Paused => "本机专注 · 暂停",
            TimerState::NeedsReview => "本机专注 · 待复核",
        };
        let n = status.session.as_ref().map_or(0, |s| s.elapsed_seconds);
        let keys = match status.state {
            TimerState::Idle => "Ctrl+T 开始",
            TimerState::Running => "Ctrl+T 暂停 · Ctrl+Alt+T 停止",
            TimerState::Paused => "Ctrl+T 继续 · Ctrl+Alt+T 停止",
            TimerState::NeedsReview => "请先核对计时记录",
        };
        Some(format!(
            "{label} {:02}:{:02}:{:02}   {keys}   Ctrl+R 提醒收件   F1 导航   Markdown 独立模式",
            n / 3600,
            n / 60 % 60,
            n % 60
        ))
    }
    fn operation(&self, stop: bool) -> TimerOperation {
        if self.error.is_some() {
            return TimerOperation::Status;
        }
        match (self.status.as_ref().map(|s| &s.state), stop) {
            (Some(TimerState::Running | TimerState::Paused), true) => TimerOperation::Stop,
            (Some(TimerState::Running), false) => TimerOperation::Pause,
            (Some(TimerState::Idle | TimerState::Paused), false) => {
                TimerOperation::Start { work_unit_id: None }
            }
            _ => TimerOperation::Status,
        }
    }
}

impl State {
    pub(super) fn markdown_clock(&self) -> Option<String> {
        self.markdown.timer.line()
    }
    pub(super) fn control_timer(&mut self, operation: TimerOperation, paths: &WorkspacePaths) {
        // An in-flight status read can only describe the session before the write.
        self.markdown.timer.read = None;
        let result = daemon_client::timer(paths, operation);
        self.message = match &result {
            Ok(status) => mcbtodo_client::timer_label(status),
            Err(e) => format!("Timer failed · {e:#}"),
        };
        if self.workspace_zone.is_some() {
            self.markdown.timer.receive(result);
        }
    }
    pub(super) fn poll_markdown(&mut self, paths: &WorkspacePaths) -> bool {
        if self.workspace_zone.is_none() {
            return false;
        }
        let plans = if let Overlay::Workbench(panel) = &mut self.overlay {
            panel.poll_plans(paths)
        } else {
            false
        };
        self.markdown.timer.poll(paths) | self.markdown.inbox.poll() | plans
    }
    pub(super) fn markdown_pasting(&self) -> bool {
        self.markdown.inbox.show
            || self.markdown.navigation.editing()
            || matches!(&self.overlay,Overlay::Daily(p) if p.input_open())
            || matches!(&self.overlay,Overlay::Workbench(p) if p.input_open())
    }
    pub(super) fn markdown_paste(&mut self, text: &str) -> bool {
        if self.markdown.inbox.show {
            self.markdown.inbox.paste(text);
            return true;
        }
        if let Overlay::Daily(p) = &mut self.overlay {
            p.paste_value(text);
            return true;
        }
        if let Overlay::Workbench(p) = &mut self.overlay
            && p.input_open()
        {
            p.paste(text);
            return true;
        }
        self.markdown.navigation.paste(text)
    }
    pub(super) fn markdown_panel(&self) -> Option<Panel<'_>> {
        if self.markdown.inbox.show {
            return Some(self.markdown.inbox.project(self.workspace_zone?));
        }
        if let Overlay::Daily(p) = &self.overlay {
            return p.block_picker();
        }
        self.markdown.navigation.project()
    }
    pub(super) fn markdown_key(&mut self, key: KeyEvent, vault: &Workspace) -> Option<Action> {
        let zone = self.workspace_zone?;
        if !matches!(vault, Workspace::Daemon { .. }) {
            return None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == Char('c') {
            return Some(Action::Quit);
        }
        if self.markdown.inbox.show {
            return Some(self.markdown.inbox.key(key, zone));
        }
        if self.markdown.navigation.editing() {
            return Some(self.markdown_panel_key(key));
        }
        if ctrl
            && matches!(key.code, Char('t' | 'T'))
            && key.modifiers.contains(KeyModifiers::SHIFT)
        {
            if key.kind == KeyEventKind::Press {
                self.markdown.light = !self.markdown.light;
            }
            return Some(Action::Continue);
        }
        let free = match &self.overlay {
            Overlay::None => {
                self.view != View::Workflow
                    && !self.view.uses_task_workspace()
                    && self.anchor.is_none()
                    && self.graph_selection.is_none()
            }
            Overlay::Workbench(p) => p.on_board(),
            Overlay::Resume(_) => true,
            _ => false,
        };
        if (free || matches!(self.overlay, Overlay::Inspect(_))) && key.kind == KeyEventKind::Press
        {
            if ctrl && key.code == Char('t') {
                return Some(Action::Timer(
                    self.markdown
                        .timer
                        .operation(key.modifiers.contains(KeyModifiers::ALT)),
                ));
            }
            if ctrl && key.code == Char('r') {
                self.markdown.inbox.show = true;
                return Some(Action::Markdown(Step::Reminders(0)));
            }
        }
        self.markdown_navigation(key, vault, free)
    }
    pub(super) fn run_markdown(
        &mut self,
        step: Step,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
    ) {
        if self.workspace_zone.is_none() || !matches!(vault, Workspace::Daemon { .. }) {
            return;
        }
        match step {
            Step::Reminders(direction) => self.markdown.inbox.read(paths, direction),
            Step::Submit => self.markdown.inbox.submit(paths),
            Step::Details => self.show_details(vault, paths),
            Step::Find(id, slot) => self.find_markdown(vault, paths, id, slot),
            Step::Locate(visit) => self.markdown_locate(visit, vault, paths),
        }
    }
}
