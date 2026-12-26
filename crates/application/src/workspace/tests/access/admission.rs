use super::*;

fn daily(request: &Request, confirm: Option<&DailyReview>) -> Command {
    Command::Daily {
        request: request.clone(),
        timezone: "UTC".into(),
        preview: false,
        confirm: confirm.map(|r| r.proof.clone()),
    }
}

fn writes(request: &Request) -> [Command; 3] {
    [
        daily(request, None),
        Command::Work(request.clone()),
        Command::Apply(request.clone()),
    ]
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
fn a_read_grant_cannot_preview_writes_or_open_management_operations() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (id, session) = user(&mut app, "reader")?;
    grant(&mut app, id, &[Right::Read])?;
    let req = request(&app, vec![Action::Done { items: vec![A] }]);
    let scoped = |operation| Command::Scoped {
        scope: req.base.root,
        operation: Box::new(operation),
    };
    let preview = Command::Daily {
        request: req.clone(),
        timezone: "UTC".into(),
        preview: true,
        confirm: None,
    };
    for denied in [
        preview.clone(),
        scoped(preview.clone()),
        Command::Apply(req.clone()),
        scoped(Command::Apply(req.clone())),
        Command::Admin(Admin::Users),
        Command::Show,
        Command::Manage {
            request_id: req.request_id,
            base: req.base.clone(),
            edit: Management::Batch(vec![]),
        },
    ] {
        rejected(
            app.handle_as(named(session), denied),
            FailureCode::PermissionDenied,
        );
    }
    rejected(
        app.handle(scoped(Command::Show)),
        FailureCode::PermissionDenied,
    );
    rejected(
        app.handle(scoped(scoped(Command::Whoami))),
        FailureCode::InvalidRequest,
    );
    assert!(matches!(app.handle(scoped(preview))?, Reply::Review(_)));
    assert_eq!(*app.workspace.head(), req.base);
    assert!(app.workspace.receipt(req.request_id)?.is_none());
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

#[cfg(feature = "meros-graph")]
#[test]
fn queued_write_and_revocation_use_permissions_at_dispatch_in_fifo_order() -> Result<()> {
    for write_first in [true, false] {
        let (dir, mut app) = setup(8)?;
        let (writer, session) = user(&mut app, "writer")?;
        grant(&mut app, writer, &[Right::Read])?;
        let write_grant = grant(&mut app, writer, &[Right::Read, Right::Write])?;
        let finish = request(&app, vec![Action::Done { items: vec![A] }]);
        let mut before = app.workspace.snapshot()?;
        let manager = before.local_user.unwrap();
        let management = app
            .workspace
            .current()?
            .management_grant(manager)
            .unwrap()
            .id;
        let owner = serve(app.workspace, 8)?;

        // Hold the FIFO until both callers have submitted against the same state.
        let (release, wait) = std::sync::mpsc::sync_channel(0);
        let gate = owner.submit(move |_| wait.recv())?;
        let queue = |caller, cmd| owner.submit(move |resident| resident.handle_as(caller, cmd));
        let write = || queue(named(session), Command::Work(finish.clone()));
        let revoke = || {
            queue(
                Caller::local("cli"),
                Command::Admin(Admin::Revoke { id: write_grant }),
            )
        };
        let (written, revoked) = if write_first {
            (write()?, revoke()?)
        } else {
            let revoked = revoke()?;
            (write()?, revoked)
        };
        release.send(())?;
        gate.wait()??;
        let Reply::Grant(retired) = revoked.wait()?? else {
            panic!("expected revoked grant")
        };
        assert_eq!(retired.id, write_grant);
        assert!(retired.revoked);
        let result = written.wait()?;
        let Reply::Identity(identity) = queue(named(session), Command::Whoami)?.wait()?? else {
            panic!("expected writer identity")
        };
        assert_eq!(identity.rights, [Right::Read].into());
        let lookup = queue(
            named(session),
            Command::Receipt {
                request_id: finish.request_id,
            },
        )?
        .wait()?;
        rejected(write()?.wait()?, FailureCode::PermissionDenied);
        owner.shutdown()?;

        let db = Workspace::open(dir.path())?;
        let audit = db.audit(finish.base.seq, 3)?;
        assert_eq!(audit.len(), 1 + usize::from(write_first));
        assert_eq!(db.head().seq, finish.base.seq + audit.len() as u64);
        let withdrawal = audit.last().unwrap();
        assert_eq!(withdrawal.effect, Some(Effect::Revoked(write_grant)));
        let actor = withdrawal.actor.as_ref().unwrap();
        assert_eq!(
            (actor.user, actor.session, actor.grant),
            (manager, None, Some(management))
        );
        assert_eq!(db.head(), &withdrawal.cursor);
        if write_first {
            let Reply::Receipt(r) = result? else {
                panic!("expected write receipt")
            };
            let actor = r.actor.as_ref().unwrap();
            assert_eq!(
                (actor.user, actor.session, actor.grant),
                (writer, Some(session), Some(write_grant))
            );
            assert_eq!(r.completed, [A]);
            assert_eq!(r, audit[0]);
            assert_eq!(db.receipt(finish.request_id)?, Some(r.clone()));
            assert_eq!(lookup?, Reply::Receipt(r));
        } else {
            // The stale cursor must not mask loss of authority. Only revocation committed.
            rejected(result, FailureCode::PermissionDenied);
            rejected(lookup, FailureCode::ReceiptUnavailable);
            assert!(db.receipt(finish.request_id)?.is_none());
            before.cursor = withdrawal.cursor.clone();
            before
                .grants
                .iter_mut()
                .find(|g| g.id == write_grant)
                .unwrap()
                .revoked = true;
            assert_eq!(db.snapshot()?, before);
        }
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
    let writer = grant(&mut app, id, &[Right::Read, Right::Write])?;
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
    rejected(
        app.handle_as(peer(), read.clone()),
        FailureCode::ReceiptUnavailable,
    );
    rejected(
        app.handle_as(
            peer(),
            Command::Receipt {
                request_id: Id::new_v4(),
            },
        ),
        FailureCode::ReceiptUnavailable,
    );
    for command in writes(&finish) {
        assert_eq!(app.handle_as(named(session), command.clone())?, reply);
        rejected(
            app.handle_as(peer(), command),
            FailureCode::PermissionDenied,
        );
    }
    assert_eq!(app.workspace.head(), &r.cursor);
    grant(&mut app, id, &[Right::Read])?;
    app.handle(Command::Admin(Admin::Revoke { id: writer }))?;
    // Reading one's receipt and resubmitting the write have different rights.
    assert_eq!(app.handle_as(named(session), read)?, reply);
    for command in writes(&finish) {
        rejected(
            app.handle_as(named(session), command),
            FailureCode::PermissionDenied,
        );
    }
    Ok(())
}

#[test]
fn scoped_creation_undo_replays_after_restart_without_its_target() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let home = Id::new_v4();
    let root = app.workspace.head().root;
    submit(
        &mut app,
        vec![Action::Scope {
            id: home,
            home: root,
            name: "Project".into(),
            project: None,
        }],
    )?;
    let scoped = |operation| Command::Scoped {
        scope: home,
        operation: Box::new(operation),
    };
    let outside = request(&app, vec![rename(A, "Outside")]);
    for command in writes(&outside) {
        rejected(app.handle(scoped(command)), FailureCode::PermissionDenied);
    }
    let id = Id::new_v4();
    let add = request(
        &app,
        vec![Action::Add {
            id,
            home,
            title: "Temporary".into(),
            requires: vec![],
        }],
    );
    let Reply::Receipt(created) = app.handle(scoped(daily(&add, None)))? else {
        panic!("expected scoped creation")
    };
    let commit = created.commit.unwrap();
    let undo = request(&app, vec![Action::Undo { commit }]);
    for command in writes(&undo) {
        rejected(app.handle(command), FailureCode::PermissionDenied);
    }
    let reply = app.handle(scoped(Command::Work(undo.clone())))?;
    let Reply::Receipt(removed) = &reply else {
        panic!("expected withdrawal")
    };
    assert_eq!(removed.actor.as_ref().unwrap().scope, home);
    drop(app);

    // The client lost the acknowledgement. Its original base is now stale
    // and checking the withdrawn item as a fresh target would reject the retry.
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    let read = Command::Receipt {
        request_id: undo.request_id,
    };
    // Unscoped manager lookup retains workspace-wide audit visibility.
    assert_eq!(app.handle(read.clone())?, reply);
    rejected(
        app.handle(Command::Scoped {
            scope: root,
            operation: Box::new(read.clone()),
        }),
        FailureCode::ReceiptUnavailable,
    );
    assert_eq!(app.handle(scoped(read))?, reply);
    for command in writes(&undo) {
        rejected(app.handle(command.clone()), FailureCode::PermissionDenied);
        assert_eq!(app.handle_as(Caller::local("sdk"), scoped(command))?, reply);
    }
    let mut altered = undo.clone();
    altered.actions = vec![rename(id, "Changed")];
    for command in writes(&altered) {
        rejected(app.handle(scoped(command)), FailureCode::Conflict);
    }
    let fresh = request(&app, undo.actions);
    for command in writes(&fresh) {
        rejected(app.handle(scoped(command)), FailureCode::PermissionDenied);
    }
    assert!(app.workspace.current()?.item(id).is_none());
    assert_eq!(app.workspace.head(), &removed.cursor);
    assert_eq!(
        app.workspace.audit(undo.base.seq, 2)?,
        std::slice::from_ref(removed)
    );
    assert_eq!(app.status()?.published, 0);
    Ok(())
}

#[test]
fn an_internal_decision_is_auditable_but_has_no_interactive_replay_identity() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let req = request(&app, vec![rename(A, "Imported")]);
    let receipt = app.submit(&req)?;
    assert!(receipt.actor.is_none());
    for command in writes(&req) {
        rejected(app.handle(command), FailureCode::PermissionDenied);
    }
    assert_eq!(
        app.handle(Command::Receipt {
            request_id: req.request_id
        })?,
        Reply::Receipt(receipt)
    );
    Ok(())
}

#[test]
fn unchanged_daily_receipt_keeps_actor_and_request_across_reopen() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let actions = vec![Action::Done { items: vec![A, B] }];
    submit(&mut app, actions.clone())?;
    let same = request(&app, actions);
    let Reply::Review(review) = app.handle(daily(&same, None))? else {
        panic!("new batch needs review")
    };
    let reply = app.handle(daily(&same, Some(&review)))?;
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
    // A no-op leaves the cursor unchanged. Only an explicit preview should
    // ask for review again once the original batch is durable.
    let preview = Command::Daily {
        request: same.clone(),
        timezone: "UTC".into(),
        preview: true,
        confirm: None,
    };
    assert!(matches!(app.handle(preview)?, Reply::Review(_)));
    for command in writes(&same) {
        assert_eq!(app.handle(command)?, reply);
    }
    let mut changed = same.clone();
    changed.actions = vec![Action::Done { items: vec![A, C] }];
    for command in writes(&changed) {
        rejected(app.handle(command), FailureCode::Conflict);
    }
    assert_eq!(app.workspace.head(), &same.base);
    Ok(())
}

#[test]
fn reopening_has_no_direct_inverse_even_for_its_author() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    submit(&mut app, vec![Action::Done { items: vec![A] }])?;
    let reopen = request(&app, vec![Action::Reopen { items: vec![A] }]);
    let Reply::Receipt(r) = app.handle(Command::Work(reopen))? else {
        panic!("expected reopening")
    };
    assert!(!r.supports_undo());
    let commit = r.commit.unwrap();
    let undo = request(&app, vec![Action::Undo { commit }]);
    for command in writes(&undo) {
        rejected(app.handle(command), FailureCode::InvalidRequest);
    }
    assert_eq!(app.workspace.head(), &r.cursor);
    assert!(app.workspace.receipt(undo.request_id)?.is_none());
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
    for command in writes(&wrong) {
        rejected(app.handle(command), FailureCode::RootChanged);
    }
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
