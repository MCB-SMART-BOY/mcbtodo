use super::*;
use crate::{Client, Endpoint};
use mcbtodo_domain::{
    WorkItemStatus,
    workspace::{Cursor, Event, Receipt, WorkItem, access::Attribution},
};
use mcbtodo_protocol::workspace::{read_authorized, write_result};
use std::{
    fs,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    thread,
};

const ROOT: Id = Id::from_u128(1);
const EPOCH: Id = Id::from_u128(2);
const USER: Id = Id::from_u128(3);
const A: Id = Id::from_u128(4);
const B: Id = Id::from_u128(5);

fn cursor(seq: u64) -> Cursor {
    Cursor {
        root: ROOT,
        epoch: EPOCH,
        seq,
        digest: format!("cursor-{seq}"),
    }
}

fn identity(seq: u64) -> Identity {
    Identity {
        cursor: cursor(seq),
        scope: ROOT,
        session: None,
        user: User {
            id: USER,
            name: "test".into(),
            owner: true,
        },
        rights: Right::ALL.into(),
    }
}

fn board(seq: u64) -> View {
    let rows = [A, B]
        .map(|id| Row {
            item: WorkItem {
                extra_blocks: vec![],
                execution: Default::default(),
                id,
                title: if id == A { "A" } else { "B" }.into(),
                home: ROOT,
                rev: seq,
                status: if seq == 2 && id == A {
                    WorkItemStatus::Completed
                } else {
                    WorkItemStatus::Todo
                },
                due: None,
                block: None,
                inbox: false,
            },
            ready: seq == 1 && id == A || seq == 2 && id == B,
            blocked_by: vec![],
            requires: vec![],
            dependents: vec![],
            outside_blockers: None,
            today: false,
            yesterday: false,
            overdue: false,
            unscheduled: true,
        })
        .into();
    View {
        cursor: cursor(seq),
        rows,
        timezone: "UTC".into(),
        date: "2026-12-19".parse().unwrap(),
    }
}

fn ack(request_id: Id) -> Reply {
    Reply::Receipt(Receipt {
        actor: Some(Attribution {
            user: USER,
            session: None,
            scope: ROOT,
            grant: None,
            input: "sdk".into(),
        }),
        request_id,
        cursor: cursor(2),
        effect: None,
        commit: Some(Id::new_v4()),
        completed: vec![A],
        reopened: vec![],
        unlocked: vec![B],
        created: vec![],
        events: vec![Event {
            item: A,
            home: ROOT,
            rev: 2,
            seq: 2,
            id: Id::new_v4(),
            ordinal: 0,
            at_micros: 0,
            before_status: WorkItemStatus::Todo,
            status: WorkItemStatus::Completed,
        }],
    })
}

fn desk(paths: &WorkspacePaths) -> Result<Desk> {
    desk_with_timeout(paths, std::time::Duration::from_secs(2))
}

fn desk_with_timeout(paths: &WorkspacePaths, timeout: std::time::Duration) -> Result<Desk> {
    let mut desk = Desk::from_view(
        paths.socket_path(),
        paths.data_dir(),
        chrono_tz::UTC,
        None,
        board(1),
    );
    desk.frontend = Frontend::Desktop;
    desk.paths = Some(paths.clone());
    desk.user = Some(identity(1).user);
    desk.sdk = Some(Client::from_capabilities(
        Endpoint::new(paths.socket_path(), paths.data_dir()).with_timeout(timeout),
        desk.access.clone(),
        "sdk",
        Capabilities {
            identity: identity(1),
            build: "42.1.0".into(),
            workspace: WorkspaceKind::SingleRoot,
            operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
        },
    )?);
    desk.restore_writes();
    Ok(desk)
}

#[test]
fn reopen_does_not_offer_an_undo_but_an_acknowledged_undo_allows_redo() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    paths.prepare_state()?;
    let mut window = desk(&paths)?;
    let Reply::Receipt(done) = ack(Id::new_v4()) else {
        unreachable!()
    };
    let commit = done.commit.unwrap();
    window.record_direct(Action::Done { items: vec![A] }, commit, &done, None);
    window.view = Arc::new(board(2));
    assert!(window.can_undo());
    let mut undo = window.clone();
    let prior = window.history();
    let mut reopened = done;
    reopened.request_id = Id::new_v4();
    reopened.completed.clear();
    reopened.unlocked.clear();
    reopened.reopened.push(A);
    reopened.events[0].before_status = WorkItemStatus::Completed;
    reopened.events[0].status = WorkItemStatus::Todo;
    reopened.events[0].rev = 3;
    reopened.events[0].seq = 3;
    reopened.cursor = cursor(3);
    reopened.commit = Some(Id::new_v4());
    window.record_direct(
        Action::Reopen { items: vec![A] },
        reopened.commit.unwrap(),
        &reopened,
        None,
    );
    window.view = Arc::new(board(3));
    assert_eq!(window.history(), prior);
    assert!(!window.can_undo());

    // The same transition, when requested as Undo, moves the existing
    // completion to the redo stack only after the original receipt arrives.
    let session = undo.sdk_session()?;
    let pending = Pending {
        context: session.context,
        input: "sdk",
        id: RequestId(reopened.request_id),
    };
    undo.dispatch_write(
        pending,
        Some((Action::Undo { commit }, Some(Direction::Undo))),
        || SubmitOutcome::OutcomeUnknown {
            pending,
            reason: ClientError::Unavailable,
        },
    )?;
    assert_eq!(undo.history(), prior);
    undo.accept_reconciled(pending, session.validate_receipt(pending.id, reopened)?);
    assert!(undo.can_redo());
    assert_eq!(undo.redo_label(), Some("完成 · A"));
    Ok(())
}

#[test]
fn scoped_changes_cut_redo_only_on_this_windows_confirmed_commit() -> Result<()> {
    use mcbtodo_domain::workspace::{Previous, access::Effect};

    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    paths.prepare_state()?;
    let mut original = desk(&paths)?;
    original.record_step(Action::Done { items: vec![A] }, A, (A, 1), None, None);
    original.record_step(
        Action::Undo { commit: A },
        B,
        (A, 2),
        None,
        Some(Direction::Undo),
    );
    assert!(original.can_redo());
    let mut stale = original.clone();
    stale.view = Arc::new(board(4));
    assert!(!stale.can_redo());
    let session = original.sdk_session()?;
    let pending = Pending {
        context: session.context,
        input: "sdk",
        id: RequestId(Id::new_v4()),
    };
    let Reply::Receipt(mut raw) = ack(pending.id.0) else {
        unreachable!()
    };
    raw.completed.clear();
    raw.events.clear();
    raw.unlocked.clear();
    raw.effect = Some(Effect::Direct {
        item: B,
        revision: 2,
        previous: Previous::Inbox(true),
    });
    let receipt = || session.validate_receipt(pending.id, raw.clone()).unwrap();

    let mut rejected = original.clone();
    assert!(
        rejected
            .dispatch_write(pending, None, || SubmitOutcome::Rejected(
                ClientError::PermissionDenied
            ))
            .is_err()
    );
    assert!(rejected.can_redo());

    let mut unchanged = original.clone();
    let no_change = Receipt {
        commit: None,
        effect: None,
        cursor: cursor(1),
        ..raw.clone()
    };
    let noop = session.validate_receipt(pending.id, no_change)?;
    unchanged.dispatch_write(pending, None, || SubmitOutcome::Acknowledged(noop))?;
    assert!(unchanged.can_redo());

    let mut local = original.clone();
    local.dispatch_write(pending, None, || SubmitOutcome::Acknowledged(receipt()))?;
    assert!(local.history().is_empty());

    let mut disconnected = original.clone();
    disconnected.dispatch_write(pending, None, || SubmitOutcome::OutcomeUnknown {
        pending,
        reason: ClientError::Unavailable,
    })?;
    assert!(disconnected.can_redo());
    // A second window may pick up the same persisted marker, without the
    // original window's in-memory intent.
    original.restore_writes();
    assert_eq!(original.pending_write(), Some(pending));
    original.accept_reconciled(pending, receipt());
    assert!(original.can_redo());
    disconnected.accept_reconciled(pending, receipt());
    assert!(disconnected.history().is_empty());
    Ok(())
}

#[test]
fn saved_then_refresh_failed_never_repeats_the_write() -> Result<()> {
    run(false, false, false)
}

#[test]
fn lost_reply_checks_one_receipt_and_restores_history() -> Result<()> {
    run(true, false, false)
}

#[test]
fn restart_recovers_the_receipt_without_reconstructing_the_action() -> Result<()> {
    run(true, true, false)
}

#[test]
fn create_committed_then_refresh_failed_only_reads() -> Result<()> {
    run(false, false, true)
}

#[test]
fn lost_create_response_restores_focus_and_undo() -> Result<()> {
    run(true, false, true)
}

#[test]
fn lost_create_response_reconciles_after_reopen_without_replay() -> Result<()> {
    run(true, true, true)
}

fn service(
    paths: &WorkspacePaths,
) -> Result<impl Fn() -> Result<(UnixStream, String, Command)> + use<>> {
    paths.prepare_state()?;
    let socket = paths.socket_path();
    let cookie = socket.with_extension("owner");
    fs::write(&cookie, "test")?;
    fs::set_permissions(cookie, fs::Permissions::from_mode(0o600))?;
    let listener = UnixListener::bind(socket)?;
    let root = paths.data_dir().canonicalize()?;
    Ok(move || {
        let (mut stream, _) = listener.accept()?;
        let (caller, cmd) = read_authorized(&mut stream, &root, (ROOT, EPOCH), "test")?;
        let Command::Scoped {
            scope: ROOT,
            operation,
        } = cmd
        else {
            panic!("wrong scope")
        };
        Ok((stream, caller.input, *operation))
    })
}

fn run(lost: bool, restart: bool, add: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (mut stream, input, operation) = check()?;
        assert_eq!(input, "sdk");
        let Command::Daily {
            request,
            preview: false,
            confirm: None,
            ..
        } = operation
        else {
            panic!("expected daily write")
        };
        assert_eq!(request.base, cursor(1));
        let mut view = board(2);
        let reply = if add {
            let [
                Action::Add {
                    id,
                    title,
                    home: ROOT,
                    requires,
                },
            ] = request.actions.as_slice()
            else {
                panic!("expected Add")
            };
            assert_eq!(title, "C");
            assert!(requires.is_empty());
            let mut row = view.rows[0].clone();
            row.item.id = *id;
            row.item.title = title.to_owned();
            row.item.status = WorkItemStatus::Todo;
            row.item.rev = 1;
            view.rows.push(row);
            let Reply::Receipt(mut r) = ack(request.request_id) else {
                unreachable!()
            };
            r.completed.clear();
            r.unlocked.clear();
            r.events.clear();
            r.created.push(*id);
            r.effect = Some(mcbtodo_domain::workspace::access::Effect::Direct {
                item: *id,
                revision: 1,
                previous: mcbtodo_domain::workspace::Previous::Absent {
                    home: ROOT,
                    dependencies: vec![],
                },
            });
            Reply::Receipt(r)
        } else {
            assert_eq!(request.actions, vec![Action::Done { items: vec![A] }]);
            ack(request.request_id)
        };
        if lost {
            drop(stream);
            let (mut stream, input, operation) = check()?;
            assert_eq!(input, "sdk");
            assert_eq!(
                operation,
                Command::Receipt {
                    request_id: request.request_id
                }
            );
            write_result(&mut stream, Ok(reply))?;
        } else {
            write_result(&mut stream, Ok(reply))?;
            assert!(matches!(check()?.2, Command::Board { .. }));
        }
        let (mut stream, _, operation) = check()?;
        assert!(matches!(operation, Command::Board { .. }));
        write_result(
            &mut stream,
            Ok(Reply::Board(Box::new(BoardUpdate {
                view,
                reset: true,
                scopes: None,
                plans: None,
                removed: vec![],
            }))),
        )?;
        Ok(())
    });
    let mut window = desk(&paths)?;
    let other = window.independent_view();
    assert!(window.complete(A, &cursor(0)).is_err());
    if add {
        window.execute(DeskAction::Add("C".into()))?;
    } else if lost {
        window.send_ephemeral("/done")?;
    } else {
        window.complete(A, &cursor(1))?;
    }
    assert_eq!(window.pending_write().is_some(), lost);
    assert_eq!(window.write_needs_refresh(), !lost);
    assert!(window.complete(A, &cursor(1)).is_err());
    assert!(other.pending_write().is_none());
    assert!(!other.write_needs_refresh());
    if restart {
        let marker = window.pending_write();
        drop(window);
        window = desk(&paths)?;
        assert_eq!(window.pending_write(), marker);
    }
    let pending = window.pending_write();
    assert_eq!(window.last_acknowledged_write().is_some(), !lost);
    assert!(window.poll_workspace()?);
    assert_eq!(window.write_status(), WriteStatus::Ready);
    if let Some(marker) = pending {
        assert_eq!(window.last_acknowledged_write(), Some(marker.id()));
    }
    assert!(window.pending_write().is_none());
    assert!(!window.write_needs_refresh());
    assert_eq!(window.can_undo(), !restart);
    assert_eq!(window.view.cursor, cursor(2));
    assert_eq!(other.view.cursor, cursor(1));
    if add {
        assert_eq!(window.write_notice(), Some("已添加工作。"));
        if !restart {
            assert_eq!(window.focus_title(), Some("C"));
            assert_eq!(window.undo_label(), Some("新建 · C"));
        }
    } else {
        assert!(window.write_notice().unwrap().contains("解锁 1 项工作 · B"));
    }
    assert!(desk(&paths)?.pending_write().is_none());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn missing_receipt_requires_manual_review_and_the_other_window_observes_retirement() -> Result<()> {
    use mcbtodo_protocol::workspace::Failure;
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    paths.prepare_state()?;
    let socket = paths.socket_path();
    let cookie = socket.with_extension("owner");
    fs::write(&cookie, "test")?;
    fs::set_permissions(cookie, fs::Permissions::from_mode(0o600))?;
    let listener = UnixListener::bind(socket)?;
    let root = paths.data_dir().canonicalize()?;
    let pending = crate::Pending {
        input: "sdk",
        id: crate::RequestId(Id::new_v4()),
        context: desk(&paths)?.sdk_session()?.context,
    };
    Frontend::Desktop.remember(&paths, &pending)?;
    let mut original = desk(&paths)?;
    let mut concurrent = desk(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        use FailureCode::{PermissionDenied, ReceiptUnavailable};
        for failure in [
            Some(ReceiptUnavailable),
            None, // background poll
            None,
            Some(PermissionDenied), // credentials lost during review
            None,
            Some(ReceiptUnavailable), // explicit retirement
            Some(ReceiptUnavailable),
            None, // other window
        ] {
            let (mut stream, _) = listener.accept()?;
            let (_, cmd) = read_authorized(&mut stream, &root, (ROOT, EPOCH), "test")?;
            let Command::Scoped {
                scope: ROOT,
                operation,
            } = cmd
            else {
                panic!("wrong scope")
            };
            let reply = if let Some(code) = failure {
                let request_id = pending.id().0;
                assert_eq!(*operation, Command::Receipt { request_id });
                Err(Failure::rejected(code, Some(request_id)))
            } else {
                assert!(matches!(*operation, Command::Board { .. }));
                Ok(Reply::Board(Box::new(BoardUpdate {
                    view: board(1),
                    reset: false,
                    scopes: None,
                    plans: None,
                    removed: vec![],
                })))
            };
            write_result(&mut stream, reply)?;
        }
        Ok(())
    });
    original.poll_workspace()?;
    assert_eq!(original.pending_write(), Some(pending));
    let stale = crate::Pending {
        id: crate::RequestId(Id::new_v4()),
        ..pending
    };
    assert!(original.dismiss_write(stale).is_err());
    let error = original.dismiss_write(pending).unwrap_err();
    assert_eq!(
        error.downcast_ref::<crate::ClientError>(),
        Some(&crate::ClientError::PermissionDenied)
    );
    assert_eq!(original.pending_write(), Some(pending));
    assert_eq!(Frontend::Desktop.load(&paths, pending.context)?, [pending]);
    original.dismiss_write(pending)?;
    assert_eq!(original.last_acknowledged_write(), None);
    assert!(original.pending_write().is_none());
    assert!(concurrent.poll_workspace()?);
    assert!(concurrent.pending_write().is_none());
    assert!(Frontend::Desktop.load(&paths, pending.context)?.is_empty());
    peer.join().unwrap()?;
    Ok(())
}

fn ordinary_desk(paths: &WorkspacePaths, session: Id) -> Result<Desk> {
    let mut desk = desk(paths)?;
    let ticket = tempfile::NamedTempFile::new()?;
    let (bytes, _) = Access::issue(&cursor(1), session, ROOT);
    fs::write(ticket.path(), bytes)?;
    desk.access = Access::from_file(ticket.path(), "sdk")?;
    let mut identity = identity(1);
    identity.user.owner = false;
    identity.rights = Right::ORDINARY.into();
    identity.session = Some(session);
    desk.user = Some(identity.user.clone());
    desk.sdk = Some(Client::from_capabilities(
        Endpoint::new(paths.socket_path(), paths.data_dir()),
        desk.access.clone(),
        "sdk",
        Capabilities {
            identity,
            build: "42.1.0".into(),
            workspace: WorkspaceKind::SingleRoot,
            operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
        },
    )?);
    desk.restore_writes();
    Ok(desk)
}

#[test]
fn identity_refresh_cannot_promote_an_ordinary_ticket() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let id = Id::new_v4();
    let session = ordinary_desk(&paths, id)?.sdk_session()?;
    let mut refreshed = identity(2);
    refreshed.session = Some(id);
    refreshed.user.owner = false;
    refreshed.rights = [Right::Read].into();
    session.check_identity(&refreshed)?;
    refreshed.rights.insert(Right::Manage);
    assert_eq!(
        session.check_identity(&refreshed),
        Err(crate::ClientError::ContextMismatch)
    );
    refreshed.user.owner = true;
    assert_eq!(
        session.check_identity(&refreshed),
        Err(crate::ClientError::ContextMismatch)
    );
    Ok(())
}

#[test]
fn two_tickets_for_one_user_never_share_pending_lookups() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let open = |session| ordinary_desk(&paths, session);
    let alpha = open(Id::new_v4())?;
    let pending = crate::Pending {
        input: "sdk",
        id: crate::RequestId(Id::new_v4()),
        context: alpha.sdk_session()?.context,
    };
    Frontend::Desktop.remember(&paths, &pending)?;
    let beta = open(Id::new_v4())?;
    assert_eq!(beta.user_id(), alpha.user_id());
    assert_ne!(beta.session_id(), alpha.session_id());
    assert_eq!(beta.pending_write(), None);
    assert_eq!(
        beta.sdk_session()?.reconcile(&pending),
        Err(crate::ClientError::ContextMismatch)
    );
    assert_eq!(
        open(alpha.session_id().unwrap())?.pending_write(),
        Some(pending)
    );
    Ok(())
}

fn refreshed((mut stream, _, operation): (UnixStream, String, Command)) -> Result<()> {
    assert!(matches!(operation, Command::Board { .. }));
    write_result(
        &mut stream,
        Ok(Reply::Board(Box::new(BoardUpdate {
            view: board(2),
            reset: true,
            scopes: None,
            plans: None,
            removed: vec![],
        }))),
    )?;
    Ok(())
}

#[test]
fn applied_plan_survives_a_failed_read_and_cannot_be_repeated() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let mut window = desk(&paths)?;
    let mut plan = DayPlan {
        basis: None,
        id: Id::new_v4(),
        source: "review".into(),
        status: PlanStatus::Draft,
        proof: "seen".into(),
        rows: vec![],
        conflicts: vec![],
        issues: vec![],
    };
    window.plan = Some(plan.clone());
    let peer = thread::spawn(move || -> Result<()> {
        let (mut stream, input, operation) = check()?;
        assert_eq!(input, "sdk");
        assert!(
            matches!(operation, Command::Plan {request:PlanRequest::Apply {id,proof}, ..} if id == plan.id && proof == "seen")
        );
        plan.status = PlanStatus::Applied;
        write_result(
            &mut stream,
            Ok(Reply::Plan(PlanResponse::Plan(Box::new(plan)))),
        )?;
        assert!(matches!(check()?.2, Command::Board { .. }));
        refreshed(check()?)
    });
    window.execute(DeskAction::Review)?;
    window.execute(DeskAction::Confirm)?;
    assert_eq!(window.write_status(), WriteStatus::SavedAwaitingRefresh);
    assert_eq!(window.plan.as_ref().unwrap().status, PlanStatus::Applied);
    assert!(window.execute(DeskAction::Add("blocked".into())).is_err());
    assert!(window.poll_workspace()?);
    assert_eq!(window.write_status(), WriteStatus::Ready);
    assert!(window.can_undo());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn uncertain_management_edit_recovers_on_restart_by_reading_only() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (stream, input, operation) = check()?;
        assert_eq!(input, "sdk");
        let Command::Manage {
            request_id,
            edit: Management::RenameScope { id: ROOT, .. },
            ..
        } = operation
        else {
            panic!("expected scoped management write")
        };
        drop(stream);
        let (mut stream, _, operation) = check()?;
        assert_eq!(operation, Command::Receipt { request_id });
        let Reply::Receipt(mut receipt) = ack(request_id) else {
            unreachable!()
        };
        receipt.completed.clear();
        receipt.unlocked.clear();
        receipt.events.clear();
        write_result(&mut stream, Ok(Reply::Receipt(receipt)))?;
        refreshed(check()?)
    });
    let mut window = desk(&paths)?;
    window.rename_scope(cursor(1), ROOT, "Test".into())?;
    let pending = window.pending_write().unwrap();
    let mut reopened = desk(&paths)?;
    assert_eq!(reopened.pending_write(), Some(pending));
    assert!(reopened.poll_workspace()?);
    assert_eq!(reopened.last_acknowledged_write(), Some(pending.id()));
    assert_eq!(reopened.write_notice(), Some("已保存。"));
    assert!(!reopened.can_undo());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn inbox_capture_is_atomic_and_recovery_only_checks_the_original_receipt() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (stream, _, operation) = check()?;
        let Command::Daily {
            request,
            preview: false,
            confirm: None,
            ..
        } = operation
        else {
            panic!("expected a single daily request")
        };
        assert_eq!(request.base, cursor(1));
        assert!(matches!(request.actions.as_slice(),
            [Action::Add { id, home: ROOT, title, requires },
             Action::Inbox { id: captured, present: true }]
            if id == captured && title == "现场笔记" && requires.is_empty()
        ));
        let Action::Add { id: work, .. } = request.actions[0] else {
            unreachable!()
        };
        drop(stream);
        let (mut stream, _, operation) = check()?;
        assert_eq!(
            operation,
            Command::Receipt {
                request_id: request.request_id
            }
        );
        let Reply::Receipt(mut receipt) = ack(request.request_id) else {
            unreachable!()
        };
        receipt.completed.clear();
        receipt.unlocked.clear();
        receipt.events.clear();
        receipt.created.push(work);
        write_result(&mut stream, Ok(Reply::Receipt(receipt.clone())))?;
        for _ in 0..2 {
            let (mut stream, _, operation) = check()?;
            assert_eq!(
                operation,
                Command::Receipt {
                    request_id: request.request_id
                }
            );
            write_result(&mut stream, Ok(Reply::Receipt(receipt.clone())))?;
        }
        refreshed(check()?)
    });
    let mut window = desk(&paths)?;
    assert!(window.capture_inbox(ROOT, &cursor(1), "  ").is_err());
    assert!(window.capture_inbox(A, &cursor(1), "wrong scope").is_err());
    assert!(
        window
            .capture_inbox_checked(ROOT, &cursor(1), "must not send", |_, _| anyhow::bail!(
                "private ledger failed"
            ))
            .is_err()
    );
    assert_eq!(window.write_status(), WriteStatus::Ready);
    let mut record = None;
    window.capture_inbox_checked(ROOT, &cursor(1), " 现场笔记 ", |id, token| {
        record = Some((id, token));
        Ok(())
    })?;
    let (work, token) = record.unwrap();
    let pending = window.pending_write().unwrap();
    assert!(window.capture_inbox(ROOT, &cursor(1), "again").is_err());
    let mut reopened = desk(&paths)?;
    assert_eq!(reopened.pending_write(), Some(pending));
    assert_eq!(token, pending);
    assert!(reopened.reconcile_inbox(&token, A).is_err());
    reopened.reconcile_inbox(&token, work)?;
    assert!(reopened.poll_workspace()?);
    assert_eq!(reopened.last_acknowledged_write(), Some(pending.id()));
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn filing_preserves_the_item_id_and_checks_scope_cursor_and_write_right() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (mut stream, _, operation) = check()?;
        let Command::Daily {
            request,
            preview: false,
            confirm: None,
            ..
        } = operation
        else {
            panic!("expected filing to use the daily route")
        };
        assert_eq!(request.base, cursor(1));
        assert_eq!(
            request.actions,
            [Action::Inbox {
                id: B,
                present: false
            }]
        );
        let Reply::Receipt(mut receipt) = ack(request.request_id) else {
            unreachable!()
        };
        receipt.completed.clear();
        receipt.unlocked.clear();
        receipt.events.clear();
        write_result(&mut stream, Ok(Reply::Receipt(receipt)))?;
        refreshed(check()?)
    });
    let mut window = desk(&paths)?;
    assert!(window.file_inbox(ROOT, &cursor(2), B).is_err());
    assert!(window.file_inbox(A, &cursor(1), B).is_err());
    window.rights.remove(&Right::Write);
    assert!(window.file_inbox(ROOT, &cursor(1), B).is_err());
    window.rights.insert(Right::Write);
    window.file_inbox(ROOT, &cursor(1), B)?;
    assert_eq!(window.write_status(), WriteStatus::Ready);
    assert_eq!(window.focus, Some(B));
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn scheduling_an_inbox_entry_never_submits_a_partial_or_duplicate_write() -> Result<()> {
    use mcbtodo_domain::workspace::TimeBlock;

    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let conflict = TimeBlock {
        start: "2026-12-21T08:00:00Z".parse()?,
        end: "2026-12-21T09:00:00Z".parse()?,
    };
    let free = TimeBlock {
        start: conflict.end,
        end: "2026-12-21T10:00:00Z".parse()?,
    };
    let peer = thread::spawn(move || -> Result<()> {
        let read = |block| -> Result<_> {
            let (stream, _, operation) = check()?;
            let Command::Daily {
                request,
                preview: false,
                confirm: None,
                ..
            } = operation
            else {
                panic!("expected one scoped inbox-and-time request")
            };
            assert_eq!(request.base, cursor(1));
            assert_eq!(
                request.actions,
                [
                    Action::Inbox {
                        id: B,
                        present: false
                    },
                    Action::Schedule {
                        id: B,
                        block: Some(block)
                    },
                ]
            );
            Ok((stream, request.request_id))
        };
        let (mut stream, first) = read(conflict)?;
        write_result(
            &mut stream,
            Ok(Reply::Review(Box::new(DailyReview {
                request_id: first,
                base: cursor(1),
                changes: vec!["inbox true → false".into(), "schedule".into()],
                conflicts: vec!["其他范围已占用".into()],
                proof: format!("{first}.{}", "a".repeat(64)),
                schedule: None,
            }))),
        )?;
        let (stream, request_id) = read(free)?;
        assert_ne!(first, request_id);
        drop(stream);
        let (mut stream, _, operation) = check()?;
        assert_eq!(operation, Command::Receipt { request_id });
        let Reply::Receipt(mut receipt) = ack(request_id) else {
            unreachable!()
        };
        receipt.completed.clear();
        receipt.unlocked.clear();
        receipt.events.clear();
        write_result(&mut stream, Ok(Reply::Receipt(receipt)))?;
        let (mut stream, _, operation) = check()?;
        assert!(matches!(operation, Command::Board { .. }));
        let mut view = board(2);
        view.rows
            .iter_mut()
            .find(|r| r.item.id == B)
            .unwrap()
            .item
            .block = Some(free);
        write_result(
            &mut stream,
            Ok(Reply::Board(Box::new(BoardUpdate {
                view,
                reset: true,
                scopes: None,
                plans: None,
                removed: vec![],
            }))),
        )?;
        Ok(())
    });
    let mut window = desk(&paths)?;
    Arc::make_mut(&mut window.view)
        .rows
        .retain(|r| r.item.id != B);
    assert!(window.schedule_inbox(ROOT, &cursor(2), B, free).is_err());
    let collision = window
        .schedule_inbox(ROOT, &cursor(1), B, conflict)
        .unwrap_err();
    assert!(collision.to_string().contains("收件未转换"));
    assert_eq!(window.write_status(), WriteStatus::Ready);
    assert_eq!(window.view.cursor, cursor(1));
    assert!(window.plan.is_none());
    window.schedule_inbox(ROOT, &cursor(1), B, free)?;
    let pending = window.pending_write().unwrap();
    assert!(window.schedule_inbox(ROOT, &cursor(1), B, free).is_err());
    window.poll_workspace()?;
    assert_eq!(window.last_acknowledged_write(), Some(pending.id()));
    assert_eq!(window.write_status(), WriteStatus::Ready);
    assert_eq!(
        window
            .view
            .rows
            .iter()
            .find(|r| r.item.id == B)
            .unwrap()
            .item
            .block,
        Some(free)
    );
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn shell_restart_checks_its_own_receipt_and_skips_a_duplicate_command() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (stream, input, operation) = check()?;
        assert_eq!(input, "shell");
        let Command::Daily { request, .. } = operation else {
            panic!("expected daily write")
        };
        drop(stream);
        let (mut stream, input, operation) = check()?;
        assert_eq!(input, "shell");
        assert_eq!(
            operation,
            Command::Receipt {
                request_id: request.request_id
            }
        );
        let Reply::Receipt(mut receipt) = ack(request.request_id) else {
            unreachable!()
        };
        receipt.actor.as_mut().unwrap().input = "shell".into();
        write_result(&mut stream, Ok(Reply::Receipt(receipt)))?;
        refreshed(check()?)
    });
    let shell = || -> Result<Desk> {
        let mut window = desk(&paths)?;
        window.frontend = Frontend::Shell;
        window.sdk = window.sdk.map(|client| client.with_input("shell"));
        window.restore_writes();
        Ok(window)
    };
    let mut window = shell()?;
    window.send_ephemeral("/done")?;
    let pending = window.pending_write().unwrap();
    assert!(desk(&paths)?.pending_write().is_none());
    let mut reopened = shell()?;
    assert_eq!(reopened.pending_write(), Some(pending));
    assert!(
        reopened
            .send_line("/done")
            .unwrap_err()
            .to_string()
            .contains("没有执行")
    );
    assert_eq!(reopened.last_acknowledged_write(), Some(pending.id()));
    assert_eq!(reopened.write_status(), WriteStatus::Ready);
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn direct_workbench_rejects_relative_device_home_before_connecting() {
    let paths = WorkspacePaths::from_home(PathBuf::from("relative"));
    let result = Desk::open(&paths, PathBuf::from("/workspace"), chrono_tz::UTC, None);
    assert!(matches!(
        result
            .err()
            .as_ref()
            .and_then(|err| err.downcast_ref::<crate::ClientError>()),
        Some(crate::ClientError::InvalidRequest)
    ));
}

#[test]
fn lost_plan_confirmation_requires_a_fresh_review_and_never_fabricates_a_receipt() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let mut window = desk(&paths)?;
    let id = Id::new_v4();
    let mut plan = DayPlan {
        basis: None,
        id,
        source: "review".into(),
        status: PlanStatus::Draft,
        proof: "seen".into(),
        rows: vec![],
        conflicts: vec![],
        issues: vec![],
    };
    window.plan = Some(plan.clone());
    let peer = thread::spawn(move || -> Result<()> {
        let (stream, input, operation) = check()?;
        assert_eq!(input, "sdk");
        assert!(
            matches!(operation, Command::Plan { request: PlanRequest::Apply { id: key, .. }, .. } if key == id)
        );
        drop(stream);
        let (mut stream, _, operation) = check()?;
        assert!(matches!(operation, Command::Board { .. }));
        write_result(
            &mut stream,
            Ok(Reply::Board(Box::new(BoardUpdate {
                view: board(2),
                reset: false,
                scopes: None,
                plans: None,
                removed: vec![],
            }))),
        )?;
        let (mut stream, _, request) = check()?;
        assert!(
            matches!(request, Command::Plan { request: PlanRequest::Show { id: key }, .. } if key == id)
        );
        plan.status = PlanStatus::Applied;
        plan.proof = "changed".into();
        write_result(
            &mut stream,
            Ok(Reply::Plan(PlanResponse::Plan(Box::new(plan)))),
        )?;
        Ok(())
    });
    window.execute(DeskAction::Review)?;
    let err = window.execute(DeskAction::Confirm).unwrap_err();
    assert_eq!(err.downcast_ref::<UnconfirmedPlan>().unwrap().id, Some(id));
    let evidence = err.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(evidence.recovery(), Some(OperationEffect::Plan));
    assert_eq!(evidence.plan_id, Some(id));
    assert_eq!(evidence.request_id, None);
    assert!(!window.confirm);
    assert!(window.execute(DeskAction::Confirm).is_err());
    assert!(window.poll_workspace()?);
    assert_eq!(window.plan.as_ref().unwrap().status, PlanStatus::Applied);
    assert!(window.last_acknowledged_write().is_none());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn rename_does_not_repeat_after_a_dropped_reply_or_failed_refresh() -> Result<()> {
    edit_failures(
        DeskAction::Rename("Updated".into()),
        Action::Edit {
            id: A,
            title: "Updated".into(),
        },
        "已更新标题。",
    )
}

#[test]
fn scheduling_recovers_the_exact_block_after_delivery_or_refresh_loss() -> Result<()> {
    edit_failures(
        DeskAction::Schedule {
            start: "09:00".into(),
            end: "10:00".into(),
        },
        Action::Schedule {
            id: A,
            block: Some(mcbtodo_domain::workspace::TimeBlock {
                start: "2026-12-19T09:00:00Z".parse()?,
                end: "2026-12-19T10:00:00Z".parse()?,
            }),
        },
        "已更新安排。",
    )
}

#[test]
fn due_date_is_reconciled_once_after_delivery_or_refresh_loss() -> Result<()> {
    let due = Some("2026-12-20".parse()?);
    edit_failures(
        DeskAction::Due(due),
        Action::Due { id: A, due },
        "已设置截止日期。",
    )
}

#[test]
fn undo_only_moves_history_after_acknowledgement_even_when_refresh_fails() -> Result<()> {
    edit_failures(
        DeskAction::Undo,
        Action::Undo {
            commit: Id::new_v4(),
        },
        "已撤回。",
    )
}

fn edit_failures(input: DeskAction, action: Action, notice: &str) -> Result<()> {
    use mcbtodo_domain::workspace::{Previous, access::Effect};
    let undo = matches!(action, Action::Undo { .. });
    for lost in [true, false] {
        let temp = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(temp.path().to_owned());
        paths.prepare_state()?;
        let mut window = desk(&paths)?;
        if let Action::Undo { commit } = action {
            // Seed the acknowledged step in this window only. The wire
            // operation must target this exact commit, not a second rename.
            window.record_step(
                Action::Edit {
                    id: A,
                    title: "A".into(),
                },
                commit,
                (A, 1),
                None,
                None,
            );
        }
        let original = window.history();
        // No listener means no delivery. It must leave no recovery record.
        let err = window.execute(input.clone()).unwrap_err();
        assert_eq!(
            err.downcast_ref::<crate::ClientError>(),
            Some(&crate::ClientError::Unavailable)
        );
        assert_eq!(window.history(), original);
        assert_eq!(window.write_status(), WriteStatus::Ready);
        assert_eq!(window.last_acknowledged_write(), None);
        assert!(desk(&paths)?.pending_write().is_none());

        let mut view = board(1);
        view.cursor = cursor(2);
        let row = &mut view.rows[0];
        row.item.rev = 2;
        let previous = match &action {
            Action::Edit { title, .. } => {
                row.item.title.clone_from(title);
                Some(Previous::Title("A".into()))
            }
            Action::Schedule { block, .. } => {
                row.item.block = *block;
                row.unscheduled = false;
                Some(Previous::Block(None))
            }
            Action::Due { due, .. } => {
                row.item.due = *due;
                Some(Previous::Due(None))
            }
            Action::Undo { .. } => {
                row.item.title = "Original".into();
                None
            }
            _ => unreachable!(),
        };
        let updated = row.item.clone();
        let expected = action.clone();
        let check = service(&paths)?;
        let peer = thread::spawn(move || -> Result<Id> {
            let (mut stream, source, operation) = check()?;
            assert_eq!(source, "sdk");
            let Command::Daily {
                request,
                preview: false,
                confirm: None,
                ..
            } = operation
            else {
                panic!("expected a single ordinary edit");
            };
            assert_eq!(request.base, cursor(1));
            assert_eq!(request.actions, [expected]);
            let request_id = request.request_id;
            let Reply::Receipt(mut receipt) = ack(request_id) else {
                unreachable!()
            };
            receipt.completed.clear();
            receipt.unlocked.clear();
            receipt.events.clear();
            receipt.effect = previous.map(|previous| Effect::Direct {
                item: A,
                revision: 2,
                previous,
            });
            if lost {
                drop(stream);
                let (lookup, source, operation) = check()?;
                assert_eq!(source, "sdk");
                assert_eq!(operation, Command::Receipt { request_id });
                stream = lookup;
            }
            write_result(&mut stream, Ok(Reply::Receipt(receipt)))?;
            if !lost {
                // Drop only the board read following an acknowledged write.
                assert!(matches!(check()?.2, Command::Board { .. }));
            }
            let (mut stream, _, operation) = check()?;
            assert!(matches!(operation, Command::Board { .. }));
            write_result(
                &mut stream,
                Ok(Reply::Board(Box::new(BoardUpdate {
                    view,
                    reset: true,
                    scopes: None,
                    plans: None,
                    removed: vec![],
                }))),
            )?;
            Ok(request_id)
        });
        window.execute(input.clone())?;
        assert_eq!(window.view.cursor, cursor(1));
        assert_eq!(window.write_needs_refresh(), !lost);
        assert_eq!(window.pending_write().is_some(), lost);
        assert_eq!(window.last_acknowledged_write().is_some(), !lost);
        let recorded = window.history();
        if lost {
            assert_eq!(recorded, original);
        } else {
            assert_eq!(recorded.len(), 1);
            assert_eq!(recorded[0].undone, undo);
        }
        assert!(window.execute(input.clone()).is_err());
        assert!(window.poll_workspace()?);
        let id = peer.join().unwrap()?;
        assert_eq!(window.last_acknowledged_write(), Some(crate::RequestId(id)));
        assert_eq!(window.view.rows[0].item, updated);
        assert_eq!(window.history().len(), 1);
        assert_eq!(window.can_undo(), !undo);
        assert_eq!(window.can_redo(), undo);
        assert_eq!(window.write_notice(), Some(notice));
        assert_eq!(window.write_status(), WriteStatus::Ready);
        assert!(desk(&paths)?.pending_write().is_none());
    }
    Ok(())
}

#[test]
fn segment_suggestion_requires_the_exact_attached_interval() -> Result<()> {
    use mcbtodo_domain::workspace::TimeBlock;
    let temp = tempfile::tempdir()?;
    let mut window = desk(&WorkspacePaths::from_home(temp.path().to_owned()))?;
    let slot = |hour| TimeBlock {
        start: format!("2027-01-05T{hour:02}:00:00Z").parse().unwrap(),
        end: format!("2027-01-05T{:02}:00:00Z", hour + 1)
            .parse()
            .unwrap(),
    };
    window.focus = Some(A);
    let work = &mut Arc::make_mut(&mut window.view).rows[0].item;
    work.block = Some(slot(9));
    work.extra_blocks = vec![slot(13), slot(17)];
    let bind = |v| -> Result<Edit> { serde_json::from_value::<FocusEdit>(v)?.bind(&window) };
    let schedule =
        serde_json::json!({"action":"schedule","start":"2027-01-05T15:00","end":"16:00"});
    assert!(
        bind(schedule.clone()).is_err(),
        "must not default to the first of several segments"
    );
    assert!(bind(serde_json::json!({"action":"unschedule"})).is_err());
    for old in [slot(9), slot(13), slot(17)] {
        let mut edit = schedule.clone();
        edit["replace"] = serde_json::json!(old);
        let Edit::Schedule {
            replace: Some(replace),
            target,
            revision,
            ..
        } = bind(edit)?
        else {
            panic!("no original interval")
        };
        assert_eq!(target, A.to_string());
        assert_eq!(revision.as_ref(), Some(&window.view.cursor.digest));
        assert_eq!(
            (replace.start_utc(), replace.end_utc()),
            (old.start, old.end)
        );
        let Edit::Unschedule { remove, .. } =
            bind(serde_json::json!({"action":"unschedule","remove":old}))?
        else {
            panic!("not a removal")
        };
        assert_eq!(replace, remove);
    }
    for old in [
        slot(11),
        TimeBlock {
            start: slot(13).start,
            end: slot(14).end,
        },
    ] {
        let mut invalid = schedule.clone();
        invalid["replace"] = serde_json::json!(old);
        assert!(bind(invalid).is_err());
        assert!(bind(serde_json::json!({"action":"unschedule","remove":old})).is_err());
    }
    Ok(())
}

#[test]
fn segment_suggestion_typed_schedule_respects_active_draft() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let mut window = desk(&paths)?;
    window.execute(DeskAction::NewPlan)?;
    let check = service(&paths)?;
    let peer = thread::spawn(move || -> Result<_> {
        let (_, _, op) = check()?;
        Ok(op)
    });
    // Drop the reply. Even in this case the only outgoing request may be a draft.
    let outcome = window.execute(DeskAction::Schedule {
        start: "09:00".into(),
        end: "10:00".into(),
    });
    let sent = peer.join().unwrap()?;
    assert!(
        matches!(
            sent,
            Command::Plan {
                request: PlanRequest::Draft { .. },
                ..
            }
        ),
        "{sent:?}"
    );
    assert!(outcome.is_err());
    assert_eq!(window.write_status(), WriteStatus::Ready);
    Ok(())
}

#[test]
fn timed_out_write_keeps_one_original_lookup_across_restart() -> Result<()> {
    use std::{sync::mpsc, time::Duration};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let check = service(&paths)?;
    let mut window = desk_with_timeout(&paths, Duration::from_millis(160))?;
    let (release, wait) = mpsc::channel();
    let peer = thread::spawn(move || -> Result<Id> {
        let (
            lost,
            _,
            Command::Daily {
                request,
                preview: false,
                ..
            },
        ) = check()?
        else {
            panic!("expected one write")
        };
        // Hold the connection past the client's real deadline, never respond.
        wait.recv_timeout(Duration::from_secs(5))?;
        drop(lost);
        let id = request.request_id;
        let (mut stream, _, operation) = check()?;
        assert_eq!(operation, Command::Receipt { request_id: id });
        write_result(&mut stream, Ok(ack(id)))?;
        Ok(id)
    });
    window.complete(A, &cursor(1))?;
    let pending = window.pending_write().context("pending receipt")?;
    assert_eq!(window.pending_reason(), Some(ClientError::Timeout));
    assert!(window.complete(A, &cursor(1)).is_err());
    release.send(())?;
    let mut reopened = desk(&paths)?;
    assert_eq!(reopened.pending_write(), Some(pending));
    assert_eq!(reopened.pending_reason(), None);
    assert!(reopened.reconcile_write()?);
    assert_eq!(peer.join().unwrap()?, pending.id().0);
    assert_eq!(reopened.last_acknowledged_write(), Some(pending.id()));
    assert_eq!(reopened.pending_reason(), None);
    assert!(reopened.write_needs_refresh());
    Ok(())
}

#[test]
fn desk_and_workspace_keep_definite_rejections_separate_from_unrelated_replies() -> Result<()> {
    use mcbtodo_protocol::workspace::Failure;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let check = service(&paths)?;
    let mut window = desk(&paths)?;
    let peer = thread::spawn(move || -> Result<()> {
        let (
            mut stream,
            _,
            Command::Plan {
                request: PlanRequest::Apply { id: A, .. },
                ..
            },
        ) = check()?
        else {
            panic!()
        };
        write_result(
            &mut stream,
            Err(Failure::rejected(FailureCode::Conflict, None)
                .with_reason(FailureReason::StalePlanProof)),
        )?;
        for index in 0..3 {
            let (
                mut stream,
                _,
                Command::Daily {
                    request,
                    preview: false,
                    ..
                },
            ) = check()?
            else {
                panic!("unexpected retry")
            };
            let id = request.request_id;
            let response = match index {
                0 => Failure::rejected(FailureCode::Conflict, Some(id))
                    .with_reason(FailureReason::StaleVersion),
                1 => Failure::rejected(FailureCode::Conflict, Some(B))
                    .with_reason(FailureReason::StaleVersion),
                _ => Failure::unknown(FailureCode::ReplyTooLarge, Some(id)),
            };
            write_result(&mut stream, Err(response))?;
        }
        Ok(())
    });
    let session = window.sdk_session()?;
    let error = session
        .workspace()
        .plan(
            chrono_tz::UTC,
            PlanRequest::Apply {
                id: A,
                proof: "private".into(),
            },
        )
        .unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(
        (failure.phase, failure.code, failure.reason),
        (
            Phase::Rejected,
            Some(FailureCode::Conflict),
            Some(FailureReason::StalePlanProof)
        )
    );
    assert_eq!(
        (failure.plan_id, failure.scope, failure.recovery()),
        (Some(A), Some(ROOT), None)
    );
    assert!(!format!("{error:?}").contains("private"));
    let err = window.complete(A, &cursor(1)).unwrap_err();
    let denied = err.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(denied.phase, Phase::Rejected);
    assert_eq!(denied.reason, Some(FailureReason::StaleVersion));
    assert!(denied.cause.is_conflict());
    assert_eq!(denied.cause.as_str(), "conflict");
    assert_eq!(err.downcast_ref::<ClientError>(), Some(&denied.cause));
    assert_eq!(window.write_status(), WriteStatus::Ready);

    let req = Request {
        request_id: A,
        base: cursor(1),
        actions: vec![Action::Done { items: vec![A] }],
    };
    let Err(error) = session.workspace().daily(req, chrono_tz::UTC, false, None) else {
        panic!()
    };
    let mismatch = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(mismatch.phase, Phase::Unknown);
    assert_eq!(mismatch.cause, ClientError::InvalidResponse);
    assert_eq!(
        (mismatch.code, mismatch.reason, mismatch.request_id),
        (None, None, Some(A))
    );
    assert_eq!(mismatch.recovery(), Some(OperationEffect::Receipt(A)));

    window.complete(A, &cursor(1))?;
    assert_eq!(window.pending_reason(), Some(ClientError::ReplyTooLarge));
    assert!(window.complete(A, &cursor(1)).is_err());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn cleanup_failure_cannot_replace_a_service_decision() -> Result<()> {
    for saved in [false, true] {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let mut window = desk(&paths)?;
        let session = window.sdk_session()?;
        let pending = Pending {
            context: session.context,
            input: "sdk",
            id: RequestId(A),
        };
        let Reply::Receipt(receipt) = ack(A) else {
            unreachable!()
        };
        let receipt = session.validate_receipt(pending.id, receipt)?;
        let outcome = window.dispatch_write(pending, None, || {
            // Damage only the synthetic lookup record after dispatch.
            let path = fs::read_dir(paths.state_dir())
                .unwrap()
                .flatten()
                .find(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("desktop-daily-")
                        && fs::read_to_string(entry.path())
                            .is_ok_and(|raw| raw.contains(&pending.to_string()))
                })
                .unwrap()
                .path();
            fs::write(path, "malformed").unwrap();
            if saved {
                SubmitOutcome::Acknowledged(receipt)
            } else {
                SubmitOutcome::Rejected(ClientError::PermissionDenied)
            }
        });
        assert!(window.write_cleanup_failed());
        assert_eq!(
            window.last_acknowledged_write(),
            saved.then_some(pending.id())
        );
        assert_eq!(window.write_needs_refresh(), saved);
        if !saved {
            let error = outcome.unwrap_err();
            let failure = error.downcast_ref::<WorkspaceError>().unwrap();
            assert_eq!(
                (failure.phase, failure.cause),
                (Phase::Rejected, ClientError::PermissionDenied)
            );
        } else {
            outcome?;
        }
        let error = window
            .dispatch_write(pending, None, || panic!("must not write"))
            .unwrap_err();
        if !saved {
            assert_eq!(
                error.downcast_ref::<WorkspaceError>().unwrap().phase,
                Phase::NotSent
            );
        }
    }
    Ok(())
}

#[cfg(feature = "native-agent")]
#[test]
fn only_a_staged_worker_result_can_rebase_after_an_unrelated_commit() -> Result<()> {
    use chrono::Utc;
    use mcbtodo_protocol::workspace::Failure;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Case {
        Manual,
        Unrelated,
        SameCursor,
        ChangedItem,
        GenericConflict,
        LostReply,
    }
    for (case, expected_writes) in [
        (Case::Manual, 1),
        (Case::Unrelated, 2),
        (Case::SameCursor, 1),
        (Case::ChangedItem, 1),
        (Case::GenericConflict, 1),
        (Case::LostReply, 1),
    ] {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let check = service(&paths)?;
        let mut window = desk(&paths)?;
        let run = Id::new_v4();
        let mut view = board(1);
        view.rows[0].item.execution.runs.push(Run {
            id: run,
            executor: Performer::Agent("test".into()),
            started_by: USER,
            assigned_by: USER,
            assignment: Default::default(),
            started: Utc::now(),
            planned: None,
            ended: None,
            ended_by: None,
            status: RunStatus::Running,
            result: String::new(),
            feedback: String::new(),
            agent_delivery: None,
            reviewed_by: None,
            reviewed_with: None,
            review_assigned_by: None,
        });
        window.view = Arc::new(view.clone());
        let staged = RunUpdate::Finish {
            item: A,
            run,
            at: Utc::now(),
            success: true,
            result: "one existing result".into(),
        };
        let expected = staged.clone();
        let peer = thread::spawn(move || -> Result<usize> {
            let mut writes = 0;
            loop {
                let (mut stream, _, command) = check()?;
                match command {
                    Command::Board { .. } => {
                        if writes > 0 && case != Case::SameCursor {
                            view.cursor = cursor(2);
                            if case == Case::ChangedItem {
                                view.rows[0].item.rev += 1;
                            }
                        }
                        write_result(
                            &mut stream,
                            Ok(Reply::Board(Box::new(BoardUpdate {
                                view: view.clone(),
                                reset: true,
                                scopes: None,
                                plans: None,
                                removed: vec![],
                            }))),
                        )?;
                    }
                    Command::Work(req) => {
                        assert_eq!(req.base, view.cursor);
                        assert_eq!(
                            req.actions,
                            [Action::Run {
                                update: expected.clone()
                            }]
                        );
                        writes += 1;
                        if case == Case::LostReply {
                            continue;
                        }
                        let mut rejected =
                            Failure::rejected(FailureCode::Conflict, Some(req.request_id));
                        if writes == 1 && case != Case::GenericConflict {
                            rejected = rejected.with_reason(FailureReason::StaleVersion);
                        }
                        write_result(&mut stream, Err(rejected))?;
                    }
                    Command::Head => {
                        write_result(&mut stream, Ok(Reply::Head(view.cursor)))?;
                        return Ok(writes);
                    }
                    _ => panic!("unexpected operation"),
                }
            }
        });
        let limit = if case == Case::Manual { 0 } else { 5 };
        assert!(window.publish_background(A, run, staged, limit).is_err());
        assert_eq!(window.pending_write().is_some(), case == Case::LostReply);
        window.sdk_session()?.workspace().head()?;
        assert_eq!(peer.join().unwrap()?, expected_writes, "{case:?}");
    }
    Ok(())
}

#[test]
fn confirmation_is_bound_to_the_reviewed_intent_even_if_the_proof_is_reused() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let mut window = desk(&paths)?;
    let plan = DayPlan {
        basis: None,
        id: Id::new_v4(),
        source: "review".into(),
        status: PlanStatus::Draft,
        proof: "same-proof".into(),
        rows: vec![PlanRow {
            id: A,
            title: "t".into(),
            selected: true,
            edit: Edit::Rename {
                target: A.to_string(),
                title: "revised".into(),
                revision: None,
            },
            before: "t".into(),
            after: "revised".into(),
        }],
        conflicts: vec![],
        issues: vec![],
    };
    for changed in 0..6 {
        window.plan = Some(plan.clone());
        window.execute(DeskAction::Review)?;
        assert!(window.can_confirm());
        let p = window.plan.as_mut().unwrap();
        p.rows[0].before = "translated".into();
        p.conflicts.push(PlanConflict {
            row: Some(1),
            work: Some(A),
            hidden: true,
            detail: "overlap".into(),
        });
        assert!(window.can_confirm());
        let p = window.plan.as_mut().unwrap();
        match changed {
            0 => p.rows[0].selected = false,
            1 => p.rows[0].id = B,
            2 => {
                p.rows[0].edit = Edit::Rename {
                    target: A.to_string(),
                    title: "other".into(),
                    revision: None,
                }
            }
            3 => {
                p.basis = Some(Box::new(PlanBasis {
                    scope: ROOT,
                    scope_revision: 2,
                    notes: vec![],
                    omitted: 0,
                }))
            }
            4 => p.status = PlanStatus::Applied,
            _ => p.issues.push(PlanIssueReason::Unknown.at(1)),
        }
        assert!(!window.can_confirm());
        let error = window.execute(DeskAction::Confirm).unwrap_err();
        let reason = if changed == 5 {
            FailureReason::PlanBlocked
        } else {
            FailureReason::StalePlanProof
        };
        assert_eq!(
            error.downcast_ref::<crate::ClientError>(),
            Some(&crate::ClientError::Reason(reason))
        );
        assert!(!window.confirm);
        assert!(window.send_ephemeral("/confirm").is_err());
    }
    Ok(())
}

#[test]
fn lost_revision_requires_an_explicit_reread_before_the_same_plan_can_change() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let check = service(&paths)?;
    let mut window = desk(&paths)?;
    let id = Id::new_v4();
    let revise = || PlanRequest::Revise {
        id,
        proof: "same".into(),
        rows: vec![],
    };
    let peer = thread::spawn(move || -> Result<()> {
        let (stream, _, cmd) = check()?;
        assert!(
            matches!(cmd, Command::Plan {request: PlanRequest::Revise {id: key, ..}, ..} if key == id)
        );
        drop(stream);
        let (mut stream, _, cmd) = check()?;
        assert!(
            matches!(cmd, Command::Plan {request: PlanRequest::Show {id: key}, ..} if key == id)
        );
        write_result(
            &mut stream,
            Ok(Reply::Plan(PlanResponse::Plan(Box::new(DayPlan {
                basis: None,
                id,
                source: "review".into(),
                status: PlanStatus::Draft,
                proof: "new".into(),
                rows: vec![],
                conflicts: vec![],
                issues: vec![],
            })))),
        )?;
        Ok(())
    });
    for _ in 0..2 {
        let err = window.change(revise()).unwrap_err();
        assert_eq!(
            err.downcast_ref::<UnconfirmedPlan>().map(|p| p.id),
            Some(Some(id))
        );
    }
    assert!(window.plan_needs_recheck(id));
    assert!(!window.plan_needs_recheck(Id::new_v4()));
    window.reset_turn_progress();
    assert!(window.plan_needs_recheck(id));
    window.select_plan(id)?;
    assert!(!window.plan_needs_recheck(id));
    peer.join().unwrap()?;
    Ok(())
}
