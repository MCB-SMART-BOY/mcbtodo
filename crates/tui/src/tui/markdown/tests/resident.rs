//! Exercise the public daemon in an isolated home with the same terminal
//! event, projection and submission paths as the interactive client.
use super::*;
use std::process::{Child, Command, Stdio};

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
#[ignore = "requires MCB_MARKDOWN_TEST_BINARY pointing to the matching mcbtodo with Meros"]
fn daily_work_focus_reminders_and_plans_share_an_isolated_daemon() -> Result<()> {
    let (home, paths, mut state, mut vault) = connected();
    let binary =
        std::env::var_os("MCB_MARKDOWN_TEST_BINARY").context("set MCB_MARKDOWN_TEST_BINARY")?;
    let command = || {
        let mut command = Command::new(&binary);
        command
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .stdin(Stdio::null());
        command
    };
    paths.initialize()?;
    let before = paths.read_app_config_snapshot()?;
    let mut config = paths.load_config()?;
    config.timezone = Shanghai;
    paths.save_config(&before, config)?;
    let mut service = Guard(command().arg("serve").stdout(Stdio::null()).spawn()?);
    let deadline = Instant::now() + Duration::from_secs(15);
    while daemon_client::timer(&paths, TimerOperation::Status).is_err() {
        anyhow::ensure!(
            Instant::now() < deadline && service.0.try_wait()?.is_none(),
            "daemon startup failed"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let send =
        |state: &mut State, vault: &mut Workspace, key: KeyEvent| match state.handle(key, vault) {
            Action::Continue => {}
            Action::Daily(step) => state.daily(step, vault, &paths),
            Action::Workbench(step) => state.workbench(step, vault, &paths),
            Action::Markdown(step) => state.run_markdown(step, vault, &paths),
            Action::Timer(op) => state.control_timer(op, &paths),
            action => panic!("unexpected action {action:?}"),
        };
    let type_keys = |state: &mut State, vault: &mut Workspace, text: &str| {
        for c in text.chars() {
            let code = match c {
                '\n' => Enter,
                '\t' => Tab,
                '\u{1b}' => Esc,
                _ => Char(c),
            };
            send(state, vault, code.into());
        }
    };
    type_keys(&mut state, &mut vault, "A整理素材\n");
    let first = daemon_client::resolve_work(&paths, "整理素材")?.id;
    assert_eq!(state.selected_document(&vault), Some(first));
    type_keys(&mut state, &mut vault, "F提交初稿\n");
    let next = daemon_client::resolve_work(&paths, "提交初稿")?.id;
    let details = daemon_client::dependency_details(&paths, next)?;
    assert_eq!(details.prerequisites[0].id, first);
    type_keys(&mut state, &mut vault, "gd");
    assert_eq!(state.selected_document(&vault), Some(first));
    type_keys(&mut state, &mut vault, "S09:30\t10:15\n");
    assert!(
        daemon_client::dependency_details(&paths, first)?
            .blocks
            .is_empty()
    );
    type_keys(&mut state, &mut vault, "\n");
    crate::tui::calendar_tests::wait_for_calendar(&mut state, &mut vault);
    let scheduled = daemon_client::dependency_details(&paths, first)?;
    assert_eq!(
        scheduled.blocks[0].when.start().to_rfc3339(),
        "2026-12-19T09:30:00+08:00"
    );
    // Force the watch refresh into the interval between seeing the selected
    // row and submitting a command. Only the preview may resume.
    state.refresh_daemon_views(&mut vault);
    type_keys(&mut state, &mut vault, ":schedule 09:45 10:00\n");
    assert!(
        state.pending_calendar_preview.is_some(),
        "{}",
        state.message
    );
    assert!(!state.poll_calendar_preview(&mut vault, &paths));
    crate::tui::calendar_tests::wait_for_calendar(&mut state, &mut vault);
    assert!(state.poll_calendar_preview(&mut vault, &paths));
    let preview = screen(&state, &vault, 120, 24);
    assert!(preview.contains("Conflicts  1"), "{preview}");
    assert_eq!(
        daemon_client::dependency_details(&paths, first)?.blocks,
        scheduled.blocks
    );
    type_keys(&mut state, &mut vault, "\x1b");
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use pointer::Destination;
    send(&mut state, &mut vault, F(7).into());
    crate::tui::calendar_tests::wait_for_calendar(&mut state, &mut vault);
    let grid = screen(&state, &vault, 128, 40);
    assert!(grid.contains("01:30"), "{grid}");
    let event = |kind, (column, row)| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let from = state.markdown.pointer.point(Destination::Week(5, Some(1)));
    let to = state.markdown.pointer.point(Destination::Week(6, Some(2)));
    let down = event(MouseEventKind::Down(MouseButton::Left), from);
    let up = event(MouseEventKind::Up(MouseButton::Left), to);
    state.markdown_mouse(down, &vault);
    state.markdown.pointer.cancel();
    assert_eq!(state.markdown_mouse(up, &vault), Action::Continue);
    state.markdown_mouse(down, &vault);
    let Action::Daily(step) = state.markdown_mouse(up, &vault) else {
        panic!("expected drag")
    };
    let daily::Step::Drag(_, span) = &step else {
        panic!()
    };
    assert_eq!(span.start().to_rfc3339(), "2026-12-20T10:30:00+08:00");
    state.daily(step, &mut vault, &paths);
    let preview = screen(&state, &vault, 120, 24);
    assert!(
        preview.contains("2026-12-20") && preview.contains("10:30"),
        "{preview}"
    );
    assert_eq!(
        daemon_client::dependency_details(&paths, first)?.blocks,
        scheduled.blocks
    );
    type_keys(&mut state, &mut vault, "\x1b");
    assert_eq!(state.view, View::Week);
    send(
        &mut state,
        &mut vault,
        KeyEvent::new(Left, KeyModifiers::ALT),
    );
    crate::tui::calendar_tests::wait_for_calendar(&mut state, &mut vault);
    type_keys(&mut state, &mut vault, "Z11:00\t12:00\n");
    let plan = daemon_client::plans(&paths)?;
    assert_eq!(
        plan.len(),
        1,
        "{}\n{}",
        state.message,
        screen(&state, &vault, 100, 14)
    );
    type_keys(&mut state, &mut vault, "A提交初稿\n13:00\t14:00\n");
    let request =
        || daemon_client::plan(&paths, daemon_client::PlanRequest::Show { id: plan[0].id });
    assert_eq!(request()?.rows.len(), 2);
    type_keys(&mut state, &mut vault, " \n");
    send(&mut state, &mut vault, control(Enter));
    assert_eq!(
        request()?.status,
        mcbtodo_domain::planning::PlanStatus::Applied
    );
    type_keys(&mut state, &mut vault, "U");
    send(&mut state, &mut vault, control(Char('s')));
    assert_eq!(
        request()?.status,
        mcbtodo_domain::planning::PlanStatus::Undone
    );
    type_keys(&mut state, &mut vault, "b");
    state.control_timer(TimerOperation::Status, &paths);
    for status in [TimerState::Running, TimerState::Paused, TimerState::Running] {
        send(&mut state, &mut vault, control(Char('t')));
        let reply = daemon_client::timer(&paths, TimerOperation::Status)?;
        assert_eq!(reply.state, status);
        assert_eq!(reply.session.unwrap().work_unit_id, None);
    }
    send(
        &mut state,
        &mut vault,
        KeyEvent::new(Char('t'), KeyModifiers::ALT | KeyModifiers::CONTROL),
    );
    assert_eq!(
        daemon_client::timer(&paths, TimerOperation::Status)?.state,
        TimerState::Idle
    );
    prepare(&mut state, &vault);
    screen(&state, &vault, 100, 20);
    send(&mut state, &mut vault, control(Enter));
    let receipt = screen(&state, &vault, 100, 20);
    assert!(receipt.contains("已新建一次性提醒"), "{receipt}");
    assert_eq!(
        Vault::load(&paths.vault_root(), Shanghai)?
            .reminders()
            .count(),
        1
    );

    // Search remains open across external edits. Never open a different
    // occurrence just because the selected one no longer exists.
    let original_day = "2026-12-23".parse()?;
    let mut state = State::new(original_day);
    state.workspace_zone = Some(Shanghai);
    state.six_weeks = true;
    state.follow_today = true;
    let select = |state: &mut State, vault: &mut Workspace, id: Id| {
        send(state, vault, control(Char('k')));
        type_keys(state, vault, &format!("#{id}\n"));
    };
    select(&mut state, &mut vault, next);
    assert_eq!(state.selected_document(&vault), Some(next));
    assert_eq!(state.view, View::Graph);
    select(&mut state, &mut vault, first);
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day.to_string(), "2026-12-19");
    assert_eq!(state.selected_document(&vault), Some(first));
    send(
        &mut state,
        &mut vault,
        KeyEvent::new(Left, KeyModifiers::ALT),
    );
    assert_eq!(state.day, original_day);
    assert!(state.follow_today);
    assert_eq!(state.selected_document(&vault), Some(next));
    let add = || -> Result<_> {
        let receipt = daemon_client::edit(
            &paths,
            daemon_client::Edit::Schedule {
                target: first.to_string(),
                revision: Some(daemon_client::edit_target(&paths, first)?.1),
                start: "2027-01-02T00:15:00+08:00".into(),
                end: "2027-01-02T01:00:00+08:00".into(),
                replace: None,
                preview: false,
            },
        )?;
        receipt.after.context("missing new block")
    };
    let slot = add()?;
    select(&mut state, &mut vault, first);
    assert!(screen(&state, &vault, 120, 12).contains("选择时间块"));
    send(&mut state, &mut vault, Down.into());
    daemon_client::edit(
        &paths,
        daemon_client::Edit::Unschedule {
            target: first.to_string(),
            revision: Some(daemon_client::edit_target(&paths, first)?.1),
            remove: slot,
        },
    )?;
    send(&mut state, &mut vault, Enter.into());
    assert!(screen(&state, &vault, 120, 12).contains("排期已变化"));
    assert_eq!(state.view, View::Graph);
    assert_eq!(state.selected_document(&vault), Some(next));
    assert_eq!(add()?, slot);
    send(&mut state, &mut vault, Enter.into());
    send(&mut state, &mut vault, Down.into());
    send(&mut state, &mut vault, Enter.into());
    assert_eq!(state.day.to_string(), "2027-01-01");
    assert_eq!(state.view, View::Day);
    assert_eq!(
        state.selected_focus(&vault),
        Some(FocusIdentity::Calendar {
            id: first,
            kind: CalendarKind::TimeBlock,
            occurrence: Occurrence::Span(Span::DateTimeSpan(slot)),
        })
    );
    assert!(!state.follow_today);
    state.refresh_daemon_views(&mut vault);
    type_keys(&mut state, &mut vault, ":move 09:00 10:00\n");
    assert!(state.pending_calendar_preview.is_some());
    daemon_client::edit(
        &paths,
        daemon_client::Edit::Unschedule {
            target: first.to_string(),
            revision: Some(daemon_client::edit_target(&paths, first)?.1),
            remove: slot,
        },
    )?;
    crate::tui::calendar_tests::wait_for_calendar(&mut state, &mut vault);
    assert!(state.poll_calendar_preview(&mut vault, &paths));
    assert!(
        state.message.contains("selection changed"),
        "{}",
        state.message
    );
    assert!(matches!(state.overlay, Overlay::None));
    assert_eq!(
        daemon_client::dependency_details(&paths, first)?.blocks,
        scheduled.blocks
    );
    Ok(())
}
