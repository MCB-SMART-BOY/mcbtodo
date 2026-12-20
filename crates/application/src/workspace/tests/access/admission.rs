use super::*;

fn daily(request: &Request, confirm: Option<&DailyReview>) -> Command {
    Command::Daily {
        request: request.clone(),
        timezone: "UTC".into(),
        preview: false,
        confirm: confirm.map(|r| r.proof.clone()),
    }
}

fn rejected(result: Result<Reply>, expected: FailureCode) {
    let error = result.unwrap_err();
    assert_eq!(
        error.downcast_ref::<FailureCode>(),
        Some(&expected),
        "{error:#}"
    );
}

#[test]
fn capabilities_authenticate_without_conferring_a_right() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, session) = user(&mut app, "reader")?;
    let before = app.workspace.head().clone();
    let Reply::Capabilities(caps) = app.handle_as(named(session), Command::Capabilities)? else {
        panic!("expected capabilities")
    };
    assert_eq!(caps.workspace, WorkspaceKind::SingleRoot);
    assert_eq!(caps.build, env!("CARGO_PKG_VERSION"));
    assert!(caps.operations.contains(&Capability::Daily));
    assert_eq!(caps.identity.user.id, id);
    assert_eq!(caps.identity.session, Some(session));
    assert_eq!(caps.identity.scope, before.root);
    assert_eq!(caps.identity.cursor, before);
    assert!(caps.identity.rights.is_empty());
    assert_eq!(app.workspace.head(), &before);
    rejected(
        app.handle_as(named(session), Command::Head),
        FailureCode::PermissionDenied,
    );
    app.handle(Command::Admin(Admin::Close { id: session }))?;
    rejected(
        app.handle_as(named(session), Command::Capabilities),
        FailureCode::Authentication,
    );
    Ok(())
}

#[test]
fn invalid_requests_are_rejected_before_admission() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let head = app.workspace.head().clone();
    for invalid in [
        Command::Resolve {
            targets: vec!["missing".into()],
        },
        Command::Query {
            query: Query::Calendar {
                through: "2026-12-19".parse()?,
            },
            timezone: "UTC".into(),
            date: Some("2026-12-20".parse()?),
            limit: None,
        },
        plan(PlanRequest::Draft {
            source: "sdk".into(),
            edits: vec![],
        }),
        Command::AdminAt {
            base: head.clone(),
            operation: Admin::Users,
        },
        daily(&request(&app, vec![Action::Done { items: vec![C] }]), None),
    ] {
        rejected(app.handle(invalid), FailureCode::InvalidRequest);
        assert_eq!(*app.workspace.head(), head);
    }
    Ok(())
}

#[test]
fn stale_review_cannot_commit() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, session) = user(&mut app, "writer")?;
    let grant_id = grant(&mut app, id, &[Right::Read, Right::Write, Right::Decide])?;
    let original = request(&app, vec![Action::Done { items: vec![A, B] }]);
    let Reply::Review(review) = app.handle_as(named(session), daily(&original, None))? else {
        panic!("expected batch review")
    };
    assert_eq!(
        DailyReview::request_id_from_proof(&review.proof),
        Some(original.request_id)
    );
    let other_request = request(&app, original.actions.clone());
    assert!(matches!(
        app.handle_as(named(session), daily(&other_request, Some(&review)))?,
        Reply::Review(_)
    ));
    assert_eq!(&original.base, app.workspace.head());
    submit(&mut app, vec![rename(C, "Renamed")])?;
    rejected(
        app.handle_as(named(session), daily(&original, Some(&review))),
        FailureCode::Conflict,
    );
    rejected(
        app.handle(Command::Apply(original.clone())),
        FailureCode::Conflict,
    );
    let fresh = request(&app, original.actions);
    let Reply::Review(current) = app.handle_as(named(session), daily(&fresh, None))? else {
        panic!("expected batch review")
    };
    app.handle(Command::Admin(Admin::Revoke { id: grant_id }))?;
    let updated = app.workspace.head().clone();
    rejected(
        app.handle_as(named(session), daily(&fresh, Some(&current))),
        FailureCode::PermissionDenied,
    );
    assert_eq!(app.workspace.head(), &updated);
    for request_id in [
        original.request_id,
        fresh.request_id,
        other_request.request_id,
    ] {
        assert!(app.workspace.receipt(request_id)?.is_none());
    }
    Ok(())
}

#[test]
fn scoped_receipt_hides_unseen_unlocks_even_on_replay() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, session) = user(&mut app, "writer")?;
    let other = Id::new_v4();
    app.handle(Command::Admin(Admin::Open {
        id: other,
        user: id,
        verifier: "2".repeat(64),
    }))?;
    let peer = || Caller {
        session: Some((other, "2".repeat(64))),
        input: "shell".into(),
    };
    grant(&mut app, id, &[Right::Read, Right::Write])?;
    let root = app.workspace.head().root;
    let private = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: private,
                home: root,
                name: "hidden".into(),
                project: None,
            },
            Action::Move {
                id: C,
                home: private,
            },
        ],
    )?;
    submit(&mut app, vec![Action::Done { items: vec![A] }])?;
    let finish = request(&app, vec![Action::Done { items: vec![B] }]);
    let reply = app.handle_as(named(session), daily(&finish, None))?;
    let Reply::Receipt(r) = &reply else {
        panic!("expected receipt")
    };
    assert_eq!(r.actor.as_ref().unwrap().session, Some(session));
    assert!(r.unlocked.is_empty());
    assert_eq!(app.workspace.receipt(r.request_id)?.unwrap().unlocked, [C]);
    let read = Command::Receipt {
        request_id: r.request_id,
    };
    assert_eq!(app.handle_as(named(session), read.clone())?, reply);
    assert_eq!(app.handle_as(named(session), daily(&finish, None))?, reply);
    rejected(app.handle_as(peer(), read), FailureCode::ReceiptUnavailable);
    rejected(
        app.handle_as(
            peer(),
            Command::Receipt {
                request_id: Id::new_v4(),
            },
        ),
        FailureCode::ReceiptUnavailable,
    );
    assert!(app.handle_as(peer(), daily(&finish, None)).is_err());
    assert_eq!(app.workspace.head(), &r.cursor);
    Ok(())
}

#[test]
fn unchanged_daily_receipt_keeps_actor_and_request_across_reopen() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    submit(&mut app, vec![Action::Done { items: vec![A] }])?;
    let same = request(&app, vec![Action::Done { items: vec![A] }]);
    let reply = app.handle(daily(&same, None))?;
    let Reply::Receipt(r) = &reply else {
        panic!("expected receipt")
    };
    assert_eq!(r.request_id, same.request_id);
    assert_eq!(r.cursor, same.base);
    assert!(r.commit.is_none());
    assert!(
        r.actor
            .as_ref()
            .is_some_and(|a| a.session.is_none() && a.scope == same.base.root)
    );
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert_eq!(
        app.handle(Command::Receipt {
            request_id: r.request_id
        })?,
        reply
    );
    assert_eq!(app.handle(daily(&same, None))?, reply);
    assert_eq!(app.workspace.head(), &same.base);
    Ok(())
}

#[test]
fn board_resets_across_day_even_at_the_same_cursor() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, ticket) = user(&mut app, "reader")?;
    grant(&mut app, id, &[Right::Read])?;
    let today: NaiveDate = "2026-12-20".parse()?;
    submit(
        &mut app,
        vec![Action::Due {
            id: A,
            due: Some(today),
        }],
    )?;
    let head = app.workspace.head().clone();
    let command = |date, since| Command::Board {
        calendar: true,
        timezone: "UTC".into(),
        date: Some(date),
        since,
    };
    let tomorrow = today.succ_opt().unwrap();
    let Reply::Board(board) = app.handle_as(
        named(ticket),
        command(tomorrow, Some((head.clone(), today))),
    )?
    else {
        panic!("expected calendar");
    };
    assert!(board.reset);
    assert_eq!(board.view.cursor, head);
    assert!(board.view.rows.iter().any(|r| r.item.id == A && r.overdue));
    assert_eq!(
        Reply::Board(board),
        app.handle_as(named(ticket), command(tomorrow, None))?
    );
    Ok(())
}

#[test]
fn page_progress_stops_at_last_batch_and_foreign_epoch_is_refused() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, ticket) = user(&mut app, "reader")?;
    grant(&mut app, id, &[Right::Read])?;
    let start = app.workspace.head().clone();
    let first = submit(&mut app, vec![rename(A, "first")])?.cursor;
    let second = submit(&mut app, vec![rename(A, "second")])?.cursor;
    let page = |base: &Cursor| Command::Changes {
        base: base.clone(),
        limit: 1,
    };
    rejected(
        app.handle_as(named(ticket), page(&start)),
        FailureCode::PermissionDenied,
    );
    let Reply::Changes(p) = app.handle(page(&start))? else {
        panic!("expected changes");
    };
    assert_eq!(p.base, start);
    assert_eq!(p.head, second);
    let [batch] = p.batches.as_slice() else {
        panic!("expected a truncated page")
    };
    assert_eq!(batch.cursor, first);
    let Reply::Changes(next) = app.handle(page(&batch.cursor))? else {
        panic!("expected next page");
    };
    assert_eq!(next.base, first);
    assert_eq!(next.batches[0].cursor, second);
    let mut wrong = request(&app, vec![Action::Done { items: vec![A] }]);
    wrong.base.epoch = Id::new_v4();
    rejected(app.handle(daily(&wrong, None)), FailureCode::RootChanged);
    assert_eq!(app.workspace.head(), &second);
    assert!(app.workspace.receipt(wrong.request_id)?.is_none());
    Ok(())
}

#[test]
fn public_session_history_matches_across_the_memory_window_and_restart() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let base = app.workspace.head().clone();
    let (actor, id) = user(&mut app, "member")?;
    app.handle(Command::Admin(Admin::Close { id }))?;
    let show = Command::Show;
    let changes = Command::Changes { base, limit: 8 };
    let snapshot = app.handle(show.clone())?;
    let page = app.handle(changes.clone())?;
    for reply in [&snapshot, &page] {
        let wire = serde_json::to_string(reply)?;
        assert!(!wire.contains("verifier"));
        assert!(wire.contains(&actor.to_string()) && wire.contains(&id.to_string()));
        assert_eq!(serde_json::from_str::<Reply>(&wire)?, *reply);
    }
    drop(app);
    let mut cold = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert_eq!(cold.handle(show)?, snapshot);
    assert_eq!(cold.handle(changes)?, page);
    Ok(())
}
