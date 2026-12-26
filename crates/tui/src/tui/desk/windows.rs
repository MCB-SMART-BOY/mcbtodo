//! One terminal owns several independent views. A worker keeps polling its
//! own projection when a different window is visible.
use super::*;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Conversation(Id, Id, Id, Id, Id);
impl Conversation {
    fn of(desk: &Desk) -> Self {
        Self(
            desk.view.cursor.root,
            desk.view.cursor.epoch,
            desk.user_id(),
            desk.scope,
            desk.conversation_id(),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    New,
    #[cfg(target_os = "linux")]
    Choose,
    Close,
    Previous,
    Next,
    Select(usize),
}

struct Window {
    turn: Option<Conversation>,
    stop: Arc<AtomicBool>,
    ui: Ui,
    commands: mpsc::Sender<Request>,
    updates: mpsc::Receiver<Update>,
    worker: std::thread::JoinHandle<()>,
}
impl Window {
    fn start(ui: Ui) -> Self {
        let (commands, input) = mpsc::channel();
        let (output, updates) = mpsc::channel();
        let desk = ui.desk.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let token = Arc::clone(&stop);
        let worker = std::thread::spawn(move || serve_window(desk, input, output, &token));
        Self {
            turn: None,
            stop,
            ui,
            commands,
            updates,
            worker,
        }
    }
    fn process(&mut self) -> Result<bool> {
        let mut draw = false;
        loop {
            match self.updates.try_recv() {
                Ok(update) => {
                    if update.reply.is_some() {
                        self.turn = None;
                    }
                    self.ui.receive(update);
                    draw = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => bail!("工作区连接已关闭，请检查提交结果"),
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        let ui = &mut self.ui;
        draw |= library::poll(ui);
        if ui.busy && self.stop.load(Ordering::Acquire) {
            // Esc can precede registration of the SDK turn, especially
            // between a timed start and reading back its receipt.
            ui.desk.cancel_agent();
            draw |= ui.show_approval(None);
        } else if ui.busy {
            draw |= ui.show_approval(ui.desk.agent_approval());
            if ui.chat {
                draw |= ui.show_progress(ui.desk.streaming());
            }
        }
        Ok(draw)
    }

    // All windows enqueue on the same UI thread. Reserve before allowing a
    // worker to record a timed start. The SDK still owns cross-process locking.
    fn submit(all: &mut [Self], current: usize, body: Submission) -> Result<()> {
        let turn = body.turn().then(|| Conversation::of(&all[current].ui.desk));
        if turn.is_some() && all.iter().any(|window| window.turn == turn) {
            let ui = &mut all[current].ui;
            ui.error = Some("另一窗口正在使用此会话。本轮未开始、未发送。".into());
            if let Submission::Tasks(request) = body {
                items::tasks::receive(ui, Some(*request));
            }
            return Ok(());
        }
        let window = &mut all[current];
        window.turn = turn;
        window.stop.store(false, Ordering::Release);
        let ui = &mut window.ui;
        ui.start_turn(&body);
        window
            .commands
            .send(Request {
                version: ui.version,
                focus: ui.focus(),
                transcript: ui.agents.is_none() && (ui.chat || body.uses_transcript()),
                body,
            })
            .map_err(|_| anyhow::anyhow!("工作区已断开"))?;
        ui.busy = true;
        ui.error = None;
        Ok(())
    }
    fn close(self) {
        drop(self.commands);
        if !self.ui.busy {
            // Finish temporary login cleanup before the final terminal exits.
            let _ = self.worker.join();
        }
    }
}

pub(super) fn run_terminal(ui: Ui) -> Result<()> {
    session::require_terminal()?;
    let theme = Theme::workstation(session::no_color_requested());
    let (mut screen, mut terminal) = session::Screen::enter()?;
    screen.set_command_paste(true)?;
    screen.enable_mouse()?;
    let mut windows = vec![Window::start(ui)];
    let first = &mut windows[0];
    if let Some(Action::Send(body)) = accounts::startup(&mut first.ui) {
        first
            .commands
            .send(Request {
                version: 0,
                focus: first.ui.focus(),
                transcript: false,
                body,
            })
            .map_err(|_| anyhow::anyhow!("工作区服务未就绪"))?;
        first.ui.busy = true;
    }
    let mut current = 0;
    let mut polled = std::time::Instant::now();
    let mut draw = true;
    loop {
        for (i, window) in windows.iter_mut().enumerate() {
            draw |= window.process()? && current == i;
        }
        let count = windows.len();
        let window = &mut windows[current];
        let ui = &mut window.ui;
        ui.windows = (current + 1, count);
        if draw {
            terminal.draw(|frame| render::draw(frame, ui, theme.with_light_surface(ui.light)))?;
            draw = false;
        }
        let light = ui.light;
        let action = if event::poll(Duration::from_millis(35))? {
            ui.handle(event::read()?)
        } else if ui.closing.is_none() && polled.elapsed() >= Duration::from_secs(5) {
            polled = std::time::Instant::now();
            let Some(action) = items::tasks::poll(ui) else {
                continue;
            };
            action
        } else {
            continue;
        };
        match action {
            Action::Quit | Action::Window(Change::Close) => {
                windows.remove(current).close();
                if windows.is_empty() {
                    return Ok(());
                }
                current = current.min(windows.len() - 1);
                calendar::reload(&mut windows[current].ui);
                preferences::reload(&mut windows[current].ui);
            }
            #[cfg(target_os = "linux")]
            Action::Window(Change::Choose) => {
                ui.visible.set(None);
                ui.mouse.reset();
                let paths = mcbtodo_platform::WorkspacePaths::discover()?;
                let zone = ui.desk.zone;
                let date = ui.desk.pinned_date();
                if let Some(desk) = crate::tui::setup::separate(&mut terminal, &paths, zone, date)?
                {
                    let mut next = Ui::new(desk);
                    next.light = light;
                    windows.push(Window::start(next));
                    current = count;
                }
            }
            Action::Window(change) => {
                ui.visible.set(None);
                ui.mouse.reset();
                current = match change {
                    Change::New => {
                        let next = ui.fork_window();
                        windows.push(Window::start(next));
                        count
                    }
                    Change::Previous => (current + count - 1) % count,
                    Change::Next => (current + 1) % count,
                    Change::Select(n) if n < count => n,
                    _ => current,
                };
                calendar::reload(&mut windows[current].ui);
                preferences::reload(&mut windows[current].ui);
            }
            Action::Answer { id, allow } => {
                ui.desk.answer_agent(id, allow);
            }
            Action::Stop => {
                if window.turn.is_some() {
                    window.stop.store(true, Ordering::Release);
                    ui.desk.cancel_agent();
                    ui.show_approval(None);
                    ui.error =
                        Some("已请求停止。已发送的内容和已执行的操作无法撤回，请核对回执。".into());
                }
            }
            #[cfg(target_os = "linux")]
            Action::Terminal(selected) => {
                // Return the real tty to the native application. It owns all
                // keystrokes until exit. Never paste or record the composer.
                drop(screen);
                let result = ui.desk.run_agent_terminal(&selected);
                (screen, terminal) = session::Screen::enter()?;
                screen.set_command_paste(true)?;
                screen.enable_mouse()?;
                ui.error = result.err().map(|e| format!("{e:#}"));
                ui.visible.set(None);
                ui.mouse.reset();
            }
            Action::Send(body) => Window::submit(&mut windows, current, body)?,
            Action::Draw => {
                if ui.light != light {
                    let enabled = ui.light;
                    for win in &mut windows {
                        win.ui.light = enabled;
                    }
                }
            }
        }
        draw = true;
    }
}
impl Ui {
    pub(super) fn close_warning(&self) -> Option<String> {
        let count = self.drafts.len()
            + usize::from(self.composer.as_ref().is_some_and(|c| !c.text.is_empty()));
        let form = self.batch.editing()
            || self.inbox.editing()
            || items::tasks::editing(self)
            || self.accounts.show;
        let pending = self.desk.pending_write().is_some()
            || self.desk.write_needs_refresh()
            || self.inbox.frozen();
        if count == 0 && !form && !pending {
            return None;
        }
        let mut warning = "Esc 返回 · y 放弃未保存内容并关闭\n\n".to_owned();
        if count > 0 {
            warning.push_str(&format!("本窗口有 {count} 份未提交的输入或会话草稿。\n"));
        }
        if form {
            warning.push_str("当前面板中未保存的修改会丢失。\n");
        }
        if pending {
            warning.push_str("仍有写入回执待核对。关闭不会撤回已发生的写入，建议先返回核对。");
        }
        Some(warning)
    }

    pub(super) fn confirm_close(&mut self, event: Event) -> Action {
        if let Event::Key(KeyEvent {
            code,
            kind: KeyEventKind::Press,
            modifiers: KeyModifiers::NONE,
            ..
        }) = event
        {
            match code {
                KeyCode::Char('y') if !self.busy => return Action::Quit,
                KeyCode::Esc | KeyCode::Char('n') => self.closing = None,
                _ => {}
            }
        }
        Action::Draw
    }

    fn fork_window(&self) -> Self {
        let mut next = Self::new(self.desk.independent_view());
        next.light = self.light;
        next.collapsed = self.collapsed;
        next.sort = self.sort;
        if self.page.work() && self.lane != PLAN && self.page != Page::Center {
            next.page = self.page;
            next.item_filter = self.item_filter;
            next.query = self.query.clone();
            next.lane = self.lane;
            next.retain_focus(self.focus());
            next.rebuild(self.focus());
        }
        next
    }
    pub(super) fn window_key(&self, key: KeyEvent) -> Option<Action> {
        use KeyCode::*;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let change = match key.code {
            Char('n' | 'N')
                if ctrl && (!self.chat || key.modifiers.contains(KeyModifiers::SHIFT)) =>
            {
                Change::New
            }
            Char('w') if ctrl && self.composer.as_ref().is_none_or(|c| c.text.is_empty()) => {
                Change::Close
            }
            Char('1'..='9') if alt => {
                if let Char(n) = key.code {
                    Change::Select(n as usize - '1' as usize)
                } else {
                    unreachable!()
                }
            }
            Left if ctrl => Change::Previous,
            Right if ctrl => Change::Next,
            _ => return None,
        };
        Some(if key.kind == KeyEventKind::Press {
            Action::Window(change)
        } else {
            Action::Draw
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key};
    #[test]
    fn closing_a_window_never_silently_discards_a_hidden_draft() {
        use KeyCode::*;
        let mut ui = board();
        ui.open_chat();
        ui.handle(Event::Paste("未发消息".into()));
        key(&mut ui, Esc);
        assert_eq!(key(&mut ui, Char('q')), Action::Draw);
        let s = crate::tui::desk::tests::screen(&ui, 70, 10);
        assert!(s.contains("会话草稿") && !s.contains("未发消息"));
        key(&mut ui, Esc);
        ui.open_chat();
        assert_eq!(ui.composer.as_ref().unwrap().text, "未发消息");
        let interrupt = || Event::Key(KeyEvent::new(Char('c'), KeyModifiers::CONTROL));
        ui.busy = true;
        assert_eq!(ui.handle(interrupt()), Action::Draw);
        assert!(ui.closing.is_none());
        assert_eq!(
            ui.handle(Event::Key(KeyEvent::new(Right, KeyModifiers::CONTROL))),
            Action::Window(Change::Next)
        );
        ui.busy = false;
        assert_eq!(ui.handle(interrupt()), Action::Draw);
        assert_eq!(key(&mut ui, Char('y')), Action::Quit);
    }

    #[test]
    fn a_reserved_chat_cannot_be_sent_from_another_window() -> Result<()> {
        let mut ui = board();
        ui.open_chat();
        ui.compose("未发送");
        let mut all = [Window::start(Ui::new(ui.desk.clone())), Window::start(ui)];
        all[0].turn = Some(Conversation::of(&all[0].ui.desk));
        Window::submit(&mut all, 1, Submission::Text("/ask 重复".into()))?;
        let second = &all[1].ui;
        assert!(!second.busy && second.error.as_deref().unwrap().contains("另一窗口"));
        assert_eq!(second.composer.as_ref().unwrap().text, "未发送");
        for window in all {
            window.close();
        }
        Ok(())
    }

    #[test]
    fn a_queued_question_can_be_stopped_before_dispatch() {
        let mut d = board().desk;
        let before = d.messages.clone();
        let mut question = Submission::Text("/ask 取消我".into());
        let error = question
            .dispatch_cancellable(&mut d, true, &AtomicBool::new(true))
            .unwrap_err();
        assert!(error.to_string().contains("未发送"));
        assert_eq!(d.messages, before);
    }
    #[test]
    fn windows_share_facts_but_not_drafts_review_and_history() {
        let mut ui = board();
        key(&mut ui, KeyCode::F(8));
        key(&mut ui, KeyCode::Down);
        ui.open_chat();
        ui.handle(Event::Paste("本窗口草稿".into()));
        let mut next = ui.fork_window();
        assert!(next.composer.is_none() && next.back.is_empty() && next.desk.plan.is_none());
        assert_eq!(next.desk.scope, ui.desk.scope);
        assert_eq!(next.focus(), ui.focus());
        key(&mut next, KeyCode::Up);
        assert_ne!(next.focus(), ui.focus());
        next.open_chat();
        assert_eq!(next.composer.as_ref().unwrap().text, "");
        assert_eq!(ui.composer.as_ref().unwrap().text, "本窗口草稿");
    }
}
