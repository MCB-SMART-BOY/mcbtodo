use super::*;
use crate::tui::{Command, calendar_tests::screen};
use mcbtodo_domain::{
    CalendarItem, Id, ReviewItem, WorkSummary, WorkUnitStatus, planning::PlanRow,
};

fn board() -> Workbench {
    let id = Id::from_u128(42);
    let day = "2026-12-19".parse().unwrap();
    let zone = chrono_tz::Asia::Shanghai;
    let work = WorkSummary {
        id,
        title: "复核意见".into(),
        status: WorkUnitStatus::Todo,
        project: "Project".into(),
        task: "日常".into(),
        blocked: false,
        deadline: None,
    };
    let pending = vec![ReviewItem {
        item: work.clone(),
        revision: "initial".into(),
        overdue: true,
        yesterday: true,
        unscheduled: false,
        previous: Some(input_block("2026-12-18 11:30 12:30", day, zone).unwrap()),
    }];
    let timeline = ["09:30 10:30", "13:00 14:00"]
        .into_iter()
        .map(|time| CalendarItem {
            occurrence_key: None,
            id,
            title: work.title.clone(),
            kind: CalendarKind::TimeBlock,
            busy: true,
            occurrence: Occurrence::Span(Span::DateTimeSpan(input_block(time, day, zone).unwrap())),
        })
        .collect();
    Workbench {
        date: day,
        pending,
        ready: vec![work],
        timeline,
        revisions: [(id, "initial".into())].into(),
    }
}

fn sample_plan() -> DayPlan {
    let rows = (0..2)
        .map(|i| {
            let id = Id::from_u128(42 + i);
            PlanRow {
                id,
                title: format!("工作 {}", i + 1),
                selected: i == 0,
                edit: Edit::Schedule {
                    target: id.to_string(),
                    revision: Some("rev".into()),
                    start: "2026-12-19T09:30".into(),
                    end: "10:30".into(),
                    preview: false,
                    replace: None,
                },
                before: "empty".into(),
                after: "09:30–10:30".into(),
            }
        })
        .collect();
    DayPlan {
        basis: None,
        id: Id::from_u128(1),
        status: PlanStatus::Draft,
        rows,
        source: "MCP".into(),
        proof: "reviewed".into(),
        issues: vec![],
        conflicts: vec![mcbtodo_domain::planning::PlanConflict {
            row: Some(1),
            work: Some(Id::from_u128(42)),
            hidden: false,
            detail: "与会议重叠".into(),
        }],
    }
}

fn press(panel: &mut Panel, code: KeyCode) -> Action {
    panel.key(code.into()).unwrap().unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn a_hidden_day_fetches_only_the_latest_calendar_when_the_board_closes() -> Result<()> {
    use crate::tui::{calendar_tests::wait_for_calendar, session};
    use mcbtodo_protocol::{Request, view_rows, wire};
    use std::{os::unix::net::UnixListener, time::Duration};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let day = board().date;
    let mut state = State::new(day);
    let (mut vault, _) =
        session::open_workspace(&paths.vault_root(), chrono_tz::UTC, &mut state, &paths)?;
    state.view = crate::tui::View::Day;
    state.overlay = Overlay::Workbench(Box::new(Panel::new(board(), chrono_tz::UTC)));
    assert!(!state.sync_calendar_demand(&mut vault));
    assert!(!vault.has_pending_read());
    state.refresh_external(&paths.vault_root(), &mut vault);
    assert!(!state.sync_calendar_demand(&mut vault));
    assert!(!vault.has_pending_read());

    let listener = UnixListener::bind(paths.socket_path())?;
    let peer = std::thread::spawn(move || -> Result<()> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        assert!(matches!(
            wire::read::<Request>(&mut stream)?,
            Request::Views { start, through, base: None, .. } if start == day && through == day
        ));
        let mut rows = board().timeline;
        rows[0].title = "Edited while hidden".into();
        wire::write_views(
            &mut stream,
            None,
            Id::new_v4(),
            view_rows(vec![], vec![], Some(rows)),
        )?;
        Ok(())
    });
    state.handle(KeyCode::Esc.into(), &vault);
    wait_for_calendar(&mut state, &mut vault);
    peer.join().unwrap()?;
    assert!(screen(&state, &vault, 100, 16).contains("Edited while hidden"));
    Ok(())
}

#[test]
fn workbench_shortcuts_look_up_the_same_request_and_three_lanes_fit() {
    let mut state = State::new(board().date);
    state.workspace_zone = Some(chrono_tz::Asia::Shanghai);
    let home = tempfile::tempdir().unwrap();
    let vault = Workspace::daemon(
        chrono_tz::Asia::Shanghai,
        WorkspacePaths::from_home(home.path().to_owned()),
    );
    for (key, command) in [('w', "workbench"), ('p', "plan")] {
        state.handle(KeyCode::Char(' ').into(), &vault);
        let action = state.handle(KeyCode::Char(key).into(), &vault);
        assert!(matches!(action, Action::Workbench(Step::Open { .. })));
        assert_eq!(
            action,
            state.execute(Command::parse(command).unwrap(), &vault)
        );
    }
    state.overlay = Overlay::Workbench(Box::new(Panel::new(board(), chrono_tz::Asia::Shanghai)));
    for (width, height) in [(110, 16), (64, 22)] {
        let page = screen(&state, &vault, width, height);
        for text in ["Pending", "Ready", "Timeline", "复核意见", "↔ 13:00–14:00"] {
            assert!(page.contains(text), "{page}");
        }
    }
    let tiny = screen(&state, &vault, 24, 5);
    assert!(
        tiny.contains("› 复核意见") && tiny.contains("p plans"),
        "{tiny}"
    );
    state.handle(KeyCode::BackTab.into(), &vault);
    state.handle(KeyCode::End.into(), &vault);
    let tiny = screen(&state, &vault, 24, 5);
    assert!(tiny.contains("› 13:00–14:00"), "{tiny}");
}

#[test]
fn exact_occurrence_and_observed_revision_survive_draft_input() {
    let mut panel = Panel::new(board(), chrono_tz::Asia::Shanghai);
    press(&mut panel, KeyCode::BackTab);
    press(&mut panel, KeyCode::End);
    let mut changed = board();
    changed.timeline.remove(0);
    panel.replace_board(changed);
    assert_eq!(panel.rows[2], 0);
    press(&mut panel, KeyCode::Char('m'));
    assert!(!panel.on_board());
    for ch in "14:00 15:00".chars() {
        press(&mut panel, KeyCode::Char(ch));
    }
    let Action::Workbench(Step::Send(request)) = press(&mut panel, KeyCode::Enter) else {
        panic!()
    };
    let PlanRequest::Draft { edits, .. } = *request else {
        panic!()
    };
    let [
        Edit::Schedule {
            replace: Some(old),
            start,
            revision: Some(rev),
            ..
        },
    ] = edits.as_slice()
    else {
        panic!()
    };
    assert_eq!(
        Occurrence::Span(Span::DateTimeSpan(*old)),
        board().timeline[1].occurrence
    );
    assert_eq!(start, "2026-12-19T14:00:00+08:00");
    assert_eq!(rev, "initial");
}

#[test]
fn adjusting_a_proposal_uses_its_date_and_preserves_other_choices() {
    let mut panel = Panel::new(board(), chrono_tz::Asia::Shanghai);
    let mut plan = sample_plan();
    let Edit::Schedule { start, .. } = &mut plan.rows[0].edit else {
        panic!()
    };
    *start = "2026-12-20T09:30".into();
    panel.page = Page::List;
    panel.receive(plan.clone());
    press(&mut panel, KeyCode::Char('e'));
    for ch in "11:00 11:45".chars() {
        press(&mut panel, KeyCode::Char(ch));
    }
    let Action::Workbench(Step::Send(request)) = press(&mut panel, KeyCode::Enter) else {
        panic!()
    };
    let PlanRequest::Revise { rows, proof, .. } = *request else {
        panic!()
    };
    assert_eq!(rows[1], plan.choices()[1]);
    assert_eq!(proof, plan.proof);
    let Edit::Schedule { start, end, .. } = &rows[0].edit else {
        panic!()
    };
    assert_eq!(start, "2026-12-20T11:00:00+08:00");
    assert_eq!(end, "2026-12-20T11:45:00+08:00");
}

#[test]
fn approval_is_bound_to_displayed_changes_and_undo_is_reversed() {
    let mut panel = Panel::new(board(), chrono_tz::Asia::Shanghai);
    let mut plan = sample_plan();
    panel.page = Page::List;
    panel.receive(plan.clone());
    let Action::Workbench(Step::Send(toggle)) = press(&mut panel, KeyCode::Char(' ')) else {
        panic!()
    };
    let PlanRequest::Revise { rows, proof, .. } = *toggle else {
        panic!()
    };
    assert_eq!(proof, plan.proof);
    assert!(rows.iter().all(|choice| !choice.selected));
    assert_eq!(press(&mut panel, KeyCode::Enter), Action::Continue);
    let View::Review { text, .. } = panel.project().view else {
        panic!()
    };
    assert!(text.contains("− empty") && text.contains("+ 09:30") && text.contains("与会议重叠"));
    assert!(!text.contains("工作 2"));
    panel.changed = true;
    assert_eq!(
        press(&mut panel, KeyCode::Char('y')),
        send(PlanRequest::Apply {
            id: plan.id,
            proof: plan.proof.clone()
        })
    );
    plan.status = PlanStatus::Applied;
    plan.proof = "postimage".into();
    panel.receive(plan.clone());
    assert_eq!(press(&mut panel, KeyCode::Char('u')), Action::Continue);
    let View::Review { text, .. } = panel.project().view else {
        panic!()
    };
    assert!(text.contains("+ empty") && text.contains("− 09:30"));
    assert_eq!(
        press(&mut panel, KeyCode::Char('y')),
        send(PlanRequest::Undo {
            id: plan.id,
            proof: plan.proof
        })
    );
    panel.failure = Some("stale".into());
    assert_eq!(press(&mut panel, KeyCode::Char('y')), Action::Continue);
    assert_eq!(
        press(&mut panel, KeyCode::Char('r')),
        Action::Workbench(Step::Reload)
    );
    panel.failure = None;
    let mut stale = sample_plan();
    stale
        .issues
        .push(mcbtodo_domain::planning::PlanIssueReason::RevisionChanged.at(1));
    panel.receive(stale);
    assert!(panel.key(KeyCode::Enter.into()).is_err());
}

#[test]
fn desktop_plan_confirmation_uses_the_displayed_proof_and_does_not_apply_on_repeat() {
    let mut panel = Panel::new(board(), chrono_tz::Asia::Shanghai);
    panel.receive(sample_plan());
    assert_eq!(panel.confirm_key(), Action::Continue);
    press(&mut panel, KeyCode::Char('A'));
    panel.paste("目标工作");
    assert_eq!(
        press(&mut panel, KeyCode::Enter),
        Action::Workbench(Step::AppendTarget("目标工作".into()))
    );
    press(&mut panel, KeyCode::Esc);
    press(&mut panel, KeyCode::Enter);
    assert_eq!(
        panel.confirm_key(),
        send(PlanRequest::Apply {
            id: Id::from_u128(1),
            proof: "reviewed".into()
        })
    );
    let mut key = KeyEvent::from(KeyCode::Char('y'));
    key.kind = KeyEventKind::Repeat;
    assert_eq!(panel.key(key).unwrap(), Some(Action::Continue));
}

#[test]
fn contract_markdown_rechecks_the_exact_preview_for_apply_and_undo() {
    for status in [PlanStatus::Draft, PlanStatus::Applied] {
        for mutate in 0..4 {
            let mut p = Panel::new(board(), chrono_tz::UTC);
            let mut plan = sample_plan();
            plan.status = status;
            p.receive(plan);
            p.confirm().unwrap();
            let changed = p.plan.as_mut().unwrap();
            match mutate {
                0 => changed.id = Id::new_v4(),
                1 => changed.proof.clear(),
                2 => changed.rows[0].selected = false,
                _ => changed
                    .issues
                    .push(mcbtodo_domain::planning::PlanIssueReason::Unknown.into()),
            }
            assert_eq!(p.confirm_key(), Action::Continue);
            assert_eq!(press(&mut p, KeyCode::Char('y')), Action::Continue);
        }
    }
}
