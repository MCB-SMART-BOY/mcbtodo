use super::*;
use crate::tui::{Command, calendar_tests::screen, tests::fixture};
use mcbtodo_domain::Unlocked;
use mcbtodo_protocol::ErrorCode;

fn draft(kind: Kind, value: &str) -> Draft {
    Draft {
        fields: Default::default(),
        kind,
        day: "2026-12-18".parse().unwrap(),
        timezone: chrono_tz::Asia::Shanghai,
        value: value.into(),
        target: Some(Target {
            id: Id::from_u128(7),
            title: "草稿".into(),
            revision: "at-open".into(),
            due: None,
            replace: None,
        }),
    }
}

fn panel(draft: Draft, stage: Stage) -> Panel {
    Panel {
        draft,
        stage,
        previous: Overlay::None,
        viewport: ReviewViewport::default(),
    }
}

#[test]
fn menu_and_prompt_share_the_submission_and_cancel_without_a_peer() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut vault = Workspace::daemon(chrono_tz::UTC, paths.clone());
    let mut state = State::new("2026-12-18".parse()?);
    state.workspace_zone = Some(chrono_tz::Asia::Shanghai);
    for (key, cmd, kind) in [
        ('n', "add", Kind::Add),
        ('i', "capture", Kind::Capture),
        ('x', "done", Kind::Done),
    ] {
        state.handle(KeyCode::Char(' ').into(), &vault);
        let action = state.handle(KeyCode::Char(key).into(), &vault);
        assert_eq!(action, Action::Daily(Step::Open(kind, String::new())));
        assert_eq!(action, state.execute(Command::parse(cmd).unwrap(), &vault));
    }
    state.handle(KeyCode::Char(' ').into(), &vault);
    let action = state.handle(KeyCode::Char('b').into(), &vault);
    assert_eq!(action, Action::Daily(Step::Review));
    assert_eq!(
        action,
        state.execute(Command::parse("review").unwrap(), &vault)
    );
    state.daily(Step::Open(Kind::Add, String::new()), &mut vault, &paths);
    for c in "中 A  B  开始写草稿：跨部门研究论文请审阅".chars() {
        state.handle(KeyCode::Char(c).into(), &vault);
    }
    let tiny = screen(&state, &vault, 24, 5);
    assert!(tiny.contains("请审阅▏") && tiny.contains("Esc"), "{tiny}");
    state.daily(Step::Prepare, &mut vault, &paths);
    let review = screen(&state, &vault, 108, 14);
    assert!(review.contains("中 A  B  开始写草稿"));
    assert_eq!(
        state.handle(KeyCode::Enter.into(), &vault),
        Action::Continue
    );
    assert_eq!(state.handle(KeyCode::Esc.into(), &vault), Action::Continue);
    assert!(matches!(state.overlay, Overlay::None));
    assert!(
        matches!(Command::parse("inbox A  B"),Ok(Command::Daily(Kind::Capture,v)) if v=="A  B")
    );
    assert!(matches!(
        Command::parse("inbox"),
        Ok(Command::Registered(
            crate::tui::registry::CommandId::ViewInbox
        ))
    ));
    assert!(matches!(
        Command::parse("inbox file"),
        Ok(Command::Daily(Kind::File, _))
    ));
    assert!(Command::parse("done B").is_err());
    Ok(())
}

#[test]
fn an_external_vault_never_sends_an_add_to_the_default_daemon() {
    let mut state = State::new("2026-12-18".parse().unwrap());
    assert_eq!(
        state.execute(Command::parse("add Never write").unwrap(), &fixture()),
        Action::Continue
    );
    assert!(state.message.contains("default daemon Vault"));
}

#[test]
fn daily_changes_are_explicit_and_keep_the_selected_identity() -> Result<()> {
    for (input, kind, value) in [
        ("edit 新标题  保留空格", Kind::Rename, "新标题  保留空格"),
        ("depend 起草", Kind::Depend, "起草"),
        ("undepend 起草", Kind::Undepend, "起草"),
        ("unschedule", Kind::Unschedule, ""),
        ("reopen", Kind::Reopen, ""),
        ("undo", Kind::Undo, ""),
    ] {
        assert!(matches!(Command::parse(input), Ok(Command::Daily(k, v)) if k == kind && v==value));
    }
    assert!(matches!(
        Command::parse("edit"),
        Ok(Command::Registered(crate::tui::registry::CommandId::Edit))
    ));
    for verb in ["unschedule", "undo", "reopen"] {
        assert!(Command::parse(&format!("{verb} another")).is_err());
    }
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let id = Id::from_u128(7).to_string();
    let mut form = draft(Kind::Unschedule, "");
    assert!(form.prepare(&paths).is_err());
    let span = parse_block("2026-12-18 10:00", "11:00", form.timezone).unwrap();
    form.target.as_mut().unwrap().replace = Some(span);
    assert!(
        matches!(form.prepare(&paths)?, Stage::Review(Edit::Unschedule { target, revision: Some(r),remove }, _) if target == id && r=="at-open" && remove==span)
    );
    assert!(
        matches!(draft(Kind::Rename, "新标题").prepare(&paths)?, Stage::Review(Edit::Rename {target, revision: Some(r),title}, _) if target == id && r=="at-open" && title=="新标题")
    );
    assert!(
        matches!(draft(Kind::Reopen, "").prepare(&paths)?, Stage::Review(Edit::Reopen {target, revision: Some(r)}, _) if target == id && r=="at-open")
    );
    Ok(())
}

#[test]
fn after_and_due_use_the_frozen_identity_and_revision() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let id = Id::from_u128(7).to_string();
    let after = draft(Kind::After, "发布");
    assert!(
        matches!(after.prepare(&paths)?,Stage::Review(Edit::Add{after,..},_) if after==[id.clone()])
    );
    for clear in ["clear", "--clear"] {
        let form = draft(Kind::Due, clear);
        assert!(
            matches!(form.prepare(&paths)?,Stage::Review(Edit::Due{target,revision:Some(r),date:None},_) if r=="at-open" && target==id)
        );
    }
    assert!(draft(Kind::Due, "2026-02-30").prepare(&paths).is_err());
    Ok(())
}

#[test]
fn block_identity_and_review_survive_a_dst_fold_and_reject_changed_previews() -> Result<()> {
    let mut form = draft(
        Kind::Move,
        "2026-11-01T01:30:00-04:00 2026-11-01T01:30:00-05:00",
    );
    form.timezone = chrono_tz::America::New_York;
    let next = form.block()?;
    let old = parse_block("2026-11-01 02:00", "03:00", form.timezone).unwrap();
    let target = form.target.as_mut().unwrap();
    let id = target.id;
    target.replace = Some(old);
    let block = |when| TimeBlock {
        when,
        availability: Default::default(),
    };
    let blocks = [block(next), block(old)];
    assert!(selected_span(FocusIdentity::Document(id), &blocks).is_err());
    assert_eq!(
        selected_span(FocusIdentity::Document(id), &blocks[1..])?,
        old
    );
    let occurrence = Occurrence::Span(Span::DateTimeSpan(old));
    assert!(
        selected_span(
            FocusIdentity::Calendar {
                id,
                kind: CalendarKind::Event,
                occurrence
            },
            &blocks
        )
        .is_err()
    );
    assert_eq!(
        selected_span(
            FocusIdentity::Calendar {
                id,
                kind: CalendarKind::TimeBlock,
                occurrence
            },
            &blocks
        )?,
        old
    );
    let preview = EditReceipt {
        id,
        title: "草稿".into(),
        revision: "at-open".into(),
        date: None,
        before: Some(old),
        after: Some(next),
        conflicts: vec![mcbtodo_domain::CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(12),
            title: "交流\n伪造".into(),
            kind: CalendarKind::TimeBlock,
            busy: true,
            occurrence: Occurrence::Span(Span::DateTimeSpan(next)),
        }],
        preview: true,
        changed: false,
        projection_warning: None,
        undo: None,
    };
    let Stage::Review(
        Edit::Schedule {
            start,
            end,
            replace,
            preview: false,
            revision,
            ..
        },
        text,
    ) = form.review_schedule(next, preview.clone())?
    else {
        panic!("Expected confirmation")
    };
    assert_eq!(replace, Some(old));
    assert_eq!(revision.as_deref(), Some("at-open"));
    assert_eq!(parse_block(&start, &end, form.timezone).unwrap(), next);
    assert!(text.contains("-04:00") && text.contains("-05:00"));
    assert!(text.contains("Conflicts  1") && text.contains("交流\\n伪造"));
    assert!(text.contains("block · busy") && text.contains("11-01 01:30 -04:00"));
    assert!(text.contains(&Id::from_u128(12).to_string()));
    assert!(
        form.review_schedule(
            next,
            EditReceipt {
                revision: "new".into(),
                ..preview.clone()
            }
        )
        .is_err()
    );
    assert!(
        form.review_schedule(
            next,
            EditReceipt {
                before: None,
                ..preview.clone()
            }
        )
        .is_err()
    );
    assert!(
        form.review_schedule(
            next,
            EditReceipt {
                after: Some(old),
                ..preview
            }
        )
        .is_err()
    );
    form.value = "2026-11-01 01:30 03:00".into();
    assert!(form.block().is_err());
    Ok(())
}

#[test]
fn explicit_confirmation_cannot_be_repeated_after_a_rejection_or_a_missing_reply() {
    for (error, notice) in [
        (anyhow::anyhow!("Disconnected"), "Outcome unknown"),
        (
            RemoteError {
                code: ErrorCode::OutcomeUnknown,
                message: "Lost reply".into(),
            }
            .into(),
            "Outcome unknown",
        ),
        (
            RemoteError {
                code: ErrorCode::StaleRevision,
                message: "Changed".into(),
            }
            .into(),
            "Rejected",
        ),
    ] {
        let mut p = panel(draft(Kind::Done, ""), Stage::Complete);
        let mut key = KeyEvent::from(KeyCode::Char('y'));
        assert_eq!(p.handle(key), Some(Action::Daily(Step::Confirm)));
        key.kind = KeyEventKind::Repeat;
        assert_eq!(p.handle(key), Some(Action::Continue));
        p.failed(error);
        assert!(p.project().text.contains(notice));
        assert_eq!(p.handle(KeyCode::Char('y').into()), Some(Action::Continue));
        assert_eq!(p.handle(KeyCode::Esc.into()), None);
    }
}

#[test]
fn completion_follows_only_a_real_unlock_from_the_receipt() {
    let id = Id::from_u128(100);
    let mut receipt = DoneReceipt {
        id: Id::from_u128(7),
        title: "草稿".into(),
        revision: "saved".into(),
        completed: true,
        event_id: Some(Id::from_u128(11)),
        unlocked: vec![Unlocked {
            id,
            title: "发布".into(),
        }],
        projection_warning: None,
    };
    let mut p = panel(draft(Kind::Done, ""), Stage::Unlocked(receipt.clone()));
    assert!(p.project().text.contains("→ 发布"));
    assert_eq!(
        p.handle(KeyCode::Enter.into()),
        Some(Action::Daily(Step::Follow(id)))
    );
    receipt.unlocked.clear();
    p.change(Stage::Unlocked(receipt));
    assert_eq!(p.handle(KeyCode::Enter.into()), None);
}

#[test]
fn capture_and_undo_keep_the_daily_and_native_intents_distinct() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let vault = Workspace::daemon(chrono_tz::UTC, paths);
    let mut state = State::new("2026-12-18".parse()?);
    state.workspace_zone = Some(chrono_tz::UTC);
    let prompt =
        |state: &mut State, command| state.execute(Command::parse(command).unwrap(), &vault);
    state.view = View::Graph;
    assert_eq!(
        prompt(&mut state, "capture"),
        Action::Daily(Step::Open(Kind::Capture, String::new()))
    );
    assert_eq!(
        prompt(&mut state, "undo"),
        Action::Daily(Step::Open(Kind::Undo, String::new()))
    );
    for command in ["capture", "work-item capture"] {
        state.view = View::Tasks;
        assert_eq!(prompt(&mut state, command), Action::Continue);
        assert!(matches!(state.overlay, Overlay::CreateForm(_)));
        state.overlay = Overlay::None;
    }
    for command in ["undo", "work-item undo"] {
        state.message.clear();
        assert_eq!(prompt(&mut state, command), Action::Continue);
        assert!(state.message.contains("Nothing to undo"));
    }
    Ok(())
}

#[test]
fn desktop_fields_preserve_the_chosen_segment_and_original_revision() -> Result<()> {
    let mut d = draft(Kind::Move, "");
    d.fields.desktop = true;
    let first = input_block("09:00 10:00", d.day, d.timezone)?;
    let second = input_block("23:30 2026-12-19T00:20:00+08:00", d.day, d.timezone)?;
    d.fields.choices = vec![first, second];
    let mut p = panel(d, Stage::Input);
    assert!(p.block_picker().is_some());
    p.handle(KeyCode::Down.into());
    assert_eq!(p.handle(KeyCode::Enter.into()), Some(Action::Continue));
    assert!(p.block_picker().is_none());
    assert_eq!(p.draft.block()?, second);
    p.handle(KeyCode::PageDown.into());
    let next = p.draft.block()?;
    assert_eq!(next.start() - second.start(), chrono::TimeDelta::hours(1));
    assert_eq!(next.end() - second.end(), chrono::TimeDelta::hours(1));
    let target = p.draft.target.as_ref().unwrap();
    assert_eq!(target.revision, "at-open");
    assert_eq!(target.replace, Some(second));
    Ok(())
}
#[test]
fn desktop_new_work_uses_a_task_and_multiple_prerequisites() -> Result<()> {
    let mut d = draft(Kind::Add, "新稿");
    d.target = None;
    d.fields.desktop = true;
    let mut p = panel(d, Stage::Input);
    p.handle(KeyCode::Tab.into());
    p.paste_value("前置甲，前置乙, 前置丙");
    p.handle(KeyCode::Tab.into());
    p.paste_value("归属任务");
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let Stage::Review(Edit::Add { title, to, after }, _) = p.draft.prepare(&paths)? else {
        panic!()
    };
    assert_eq!(title, "新稿");
    assert_eq!(to.as_deref(), Some("归属任务"));
    assert_eq!(after, ["前置甲", "前置乙", "前置丙"]);
    Ok(())
}

#[test]
fn only_calendar_previews_wait_and_navigation_cancels_the_wait() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut vault = Workspace::daemon(chrono_tz::UTC, paths.clone());
    let mut state = State::new("2026-12-18".parse()?);
    state.view = View::Day;
    state.workspace_zone = Some(chrono_tz::UTC);
    let span = input_block("09:00 10:00", state.day, chrono_tz::UTC)?;
    let focus = FocusIdentity::Calendar {
        id: Id::new_v4(),
        kind: CalendarKind::TimeBlock,
        occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
    };
    state.pending_calendar_focus = Some(focus);
    state.daily(Step::Confirm, &mut vault, &paths);
    assert!(state.pending_calendar_preview.is_none());
    state.daily(
        Step::Open(Kind::Move, "11:00 12:00".into()),
        &mut vault,
        &paths,
    );
    assert!(state.pending_calendar_preview.is_some());
    assert_eq!(state.handle(KeyCode::Esc.into(), &vault), Action::Continue);
    assert!(state.pending_calendar_preview.is_none());
    assert_eq!(state.view, View::Day);
    state.daily(
        Step::Open(Kind::Unschedule, String::new()),
        &mut vault,
        &paths,
    );
    assert!(state.pending_calendar_preview.is_some());
    state.set_day(state.day.succ_opt().unwrap());
    assert!(state.poll_calendar_preview(&mut vault, &paths));
    assert!(state.pending_calendar_preview.is_none());
    assert!(matches!(state.overlay, Overlay::None));
    assert!(state.message.contains("selection changed"));
    Ok(())
}

#[test]
fn contract_daily_error_does_not_render_private_diagnostics() {
    let mut p = panel(draft(Kind::Done, ""), Stage::Complete);
    p.failed(
        anyhow::Error::new(RemoteError {
            code: ErrorCode::StaleRevision,
            message: "PRIVATE_BODY".into(),
        })
        .context("PRIVATE_PATH"),
    );
    let text = p.project().text;
    assert!(
        text.contains("Rejected") && !text.contains("PRIVATE"),
        "{text}"
    );
}

#[test]
fn contract_confirmed_warnings_preserve_done_and_edit_results_without_resubmission() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut vault = Workspace::daemon(chrono_tz::UTC, paths);
    let mut state = State::new("2026-12-18".parse()?);
    let id = Id::from_u128(7);
    for (warning, label) in [
        (ProjectionWarning::Pending, "Refresh pending"),
        (ProjectionWarning::RefreshFailed, "View refresh failed"),
        (
            ProjectionWarning::StoreUnavailable,
            "View store unavailable",
        ),
        (ProjectionWarning::InvalidGraph, "Dependency view invalid"),
    ] {
        let result = DoneReceipt {
            id,
            title: "任务".into(),
            revision: "saved".into(),
            completed: true,
            event_id: Some(Id::new_v4()),
            unlocked: vec![],
            projection_warning: Some(warning),
        };
        state.overlay = Overlay::Daily(Box::new(panel(
            draft(Kind::Done, ""),
            Stage::Unlocked(result),
        )));
        let output = screen(&state, &vault, 86, 16);
        assert!(
            output.contains("Completed")
                && output.contains(label)
                && output.contains("do not resubmit"),
            "{output}"
        );
        assert_eq!(
            state.handle(KeyCode::Char('y').into(), &vault),
            Action::Continue
        );
        state.edited(
            &mut vault,
            Kind::Rename,
            EditReceipt {
                id,
                title: "任务".into(),
                revision: "saved".into(),
                undo: None,
                date: None,
                before: None,
                after: None,
                conflicts: vec![],
                preview: false,
                changed: true,
                projection_warning: Some(warning),
            },
        );
        assert!(matches!(state.overlay, Overlay::None));
        assert!(
            state.message.starts_with("Saved")
                && state.message.contains(label)
                && state.message.contains("do not resubmit")
        );
    }
    Ok(())
}
