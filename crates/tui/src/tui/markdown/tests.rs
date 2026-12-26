use super::*;
use crate::tui::calendar_tests::screen;
use chrono_tz::Asia::Shanghai;

fn connected() -> (tempfile::TempDir, WorkspacePaths, State, Workspace) {
    let home = tempfile::tempdir().unwrap();
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut state = State::new("2026-12-19".parse().unwrap());
    state.workspace_zone = Some(Shanghai);
    let vault = Workspace::daemon(chrono_tz::UTC, paths.clone());
    (home, paths, state, vault)
}
fn control(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}
#[test]
fn timer_toggle_follows_confirmed_daemon_state_and_never_binds_selected_work() {
    let (_home, _paths, mut state, vault) = connected();
    for (status, expected) in [
        (
            TimerState::Idle,
            TimerOperation::Start { work_unit_id: None },
        ),
        (TimerState::Running, TimerOperation::Pause),
        (
            TimerState::Paused,
            TimerOperation::Start { work_unit_id: None },
        ),
        (TimerState::NeedsReview, TimerOperation::Status),
    ] {
        state.markdown.timer.receive(Ok(TimerStatus {
            state: status,
            session: None,
        }));
        assert_eq!(
            state.handle(control(Char('t')), &vault),
            Action::Timer(expected)
        );
        let op = if matches!(status, TimerState::Running | TimerState::Paused) {
            TimerOperation::Stop
        } else {
            TimerOperation::Status
        };
        assert_eq!(
            state.handle(
                KeyEvent::new(Char('t'), KeyModifiers::CONTROL | KeyModifiers::ALT),
                &vault
            ),
            Action::Timer(op)
        );
    }
    assert_eq!(
        state.handle(
            KeyEvent::new(Char('T'), KeyModifiers::CONTROL | KeyModifiers::SHIFT),
            &vault
        ),
        Action::Continue
    );
    assert!(state.markdown.light);
    let mut repeat = control(Char('t'));
    repeat.kind = KeyEventKind::Repeat;
    assert_eq!(state.handle(repeat, &vault), Action::Continue);
    state
        .markdown
        .timer
        .receive(Err(anyhow::anyhow!("offline")));
    assert_eq!(
        state.handle(control(Char('t')), &vault),
        Action::Timer(TimerOperation::Status)
    );
    let local = crate::tui::tests::fixture();
    assert_eq!(state.handle(control(Char('t')), &local), Action::Continue);
    assert_eq!(state.handle(control(Char('r')), &local), Action::Continue);
}

fn prepare(state: &mut State, vault: &Workspace) {
    assert_eq!(
        state.handle(control(Char('r')), vault),
        Action::Markdown(Step::Reminders(0))
    );
    assert_eq!(state.handle(Char('A').into(), vault), Action::Continue);
    state.paste_command("检查提醒");
    state.handle(Tab.into(), vault);
    state.paste_command("2099-09-10 18:40");
    assert_eq!(state.handle(Enter.into(), vault), Action::Continue);
}

#[test]
fn preview_is_required_and_esc_recovers_both_fields_with_workspace_offset() {
    let (_home, _paths, mut state, vault) = connected();
    prepare(&mut state, &vault);
    assert_eq!(state.handle(control(Enter), &vault), Action::Continue);
    for (w, h) in [(24, 5), (28, 6), (122, 20)] {
        let text = screen(&state, &vault, w, h);
        assert!(text.contains("复核一次性提醒"), "{text}");
    }
    let text = screen(&state, &vault, 122, 20);
    assert!(
        text.contains("Asia/Shanghai") && text.contains("2099-09-10T18:40:00+08:00"),
        "{text}"
    );
    assert_eq!(state.handle(Enter.into(), &vault), Action::Continue);
    state.handle(Esc.into(), &vault);
    let edit = screen(&state, &vault, 96, 10);
    assert!(
        edit.contains("检查提醒") && edit.contains("2099-09-10 18:40"),
        "{edit}"
    );
    state.handle(Enter.into(), &vault);
    screen(&state, &vault, 96, 10);
    assert_eq!(
        state.handle(control(Char('s')), &vault),
        Action::Markdown(Step::Submit)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn missing_reminder_receipt_keeps_id_and_never_replays() -> Result<()> {
    let (_home, paths, mut state, mut vault) = connected();
    paths.initialize()?;
    prepare(&mut state, &vault);
    screen(&state, &vault, 100, 20);
    let Action::Markdown(step) = state.handle(control(Enter), &vault) else {
        panic!()
    };
    let sent = crate::tui::creation_tests::disconnect_after_request(&paths, || {
        state.run_markdown(step, &mut vault, &paths)
    });
    let mcbtodo_protocol::Request::CreateReminder {
        reminder_id,
        title,
        target_id,
        at,
    } = sent
    else {
        panic!()
    };
    assert_eq!(title, "检查提醒");
    assert_eq!(target_id, None);
    assert_eq!(at.to_rfc3339(), "2099-09-10T18:40:00+08:00");
    for code in [Enter, Char('s')] {
        assert_eq!(state.handle(control(code), &vault), Action::Continue);
    }
    let page = screen(&state, &vault, 110, 20);
    assert!(
        page.contains("结果未知") && page.contains(&reminder_id.to_string()),
        "{page}"
    );
    Ok(())
}

#[test]
fn calendar_shortcuts_and_history_never_submit_or_move_a_date() {
    let (_home, paths, mut state, mut vault) = connected();
    let day = state.day;
    for (key, view) in [
        (KeyEvent::from(F(7)), View::Week),
        (control(Char('1')), View::Day),
        (control(Char('3')), View::Month),
        (KeyEvent::new(Left, KeyModifiers::ALT), View::Day),
        (KeyEvent::new(Right, KeyModifiers::ALT), View::Month),
    ] {
        let Action::Markdown(step) = state.handle(key, &vault) else {
            panic!()
        };
        state.run_markdown(step, &mut vault, &paths);
        assert_eq!(state.view, view);
        assert_eq!(state.day, day);
    }
}

#[cfg(target_os = "linux")]
mod resident;
