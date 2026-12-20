use super::*;
use crate::{Client, Endpoint};
use mcbtodo_domain::{
    WorkItemStatus,
    workspace::{Cursor, Event, Receipt, WorkItem, access::Attribution},
};
use mcbtodo_protocol::workspace::{read_authorized, write_result};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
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
        Endpoint::new(paths.socket_path(), paths.data_dir()),
        desk.access.clone(),
        "sdk",
        Capabilities {
            identity: identity(1),
            build: "fixture".into(),
            workspace: WorkspaceKind::SingleRoot,
            operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
        },
    )?);
    desk.restore_completions();
    Ok(desk)
}

#[test]
fn saved_then_refresh_failed_never_repeats_the_write() -> Result<()> {
    run(false, false)
}

#[test]
fn lost_reply_checks_one_receipt_and_restores_history() -> Result<()> {
    run(true, false)
}

#[test]
fn restart_recovers_the_receipt_without_reconstructing_the_action() -> Result<()> {
    run(true, true)
}

fn run(lost: bool, restart: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    paths.prepare_state()?;
    let socket = paths.socket_path();
    let cookie = socket.with_extension("owner");
    fs::write(&cookie, "test")?;
    fs::set_permissions(cookie, fs::Permissions::from_mode(0o600))?;
    let listener = UnixListener::bind(socket)?;
    let root = paths.data_dir().canonicalize()?;
    let peer = thread::spawn(move || -> Result<()> {
        let check = || -> Result<_> {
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
        };
        let (mut stream, input, operation) = check()?;
        assert_eq!(input, "sdk");
        let Command::Daily {
            request,
            preview: false,
            confirm: None,
            ..
        } = operation
        else {
            panic!("expected completion")
        };
        assert_eq!(request.base, cursor(1));
        assert_eq!(request.actions, vec![Action::Done { items: vec![A] }]);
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
            write_result(&mut stream, Ok(ack(request.request_id)))?;
        } else {
            write_result(&mut stream, Ok(ack(request.request_id)))?;
            assert!(matches!(check()?.2, Command::Board { .. }));
        }
        let (mut stream, _, operation) = check()?;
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
    });
    let mut window = desk(&paths)?;
    let other = window.independent_view();
    assert!(window.complete(A, &cursor(0)).is_err());
    if lost {
        window.send_ephemeral("/done")?;
    } else {
        window.complete(A, &cursor(1))?;
    }
    assert_eq!(window.pending_completion().is_some(), lost);
    assert_eq!(window.completion_needs_refresh(), !lost);
    assert!(window.complete(A, &cursor(1)).is_err());
    assert!(other.pending_completion().is_none());
    assert!(!other.completion_needs_refresh());
    if restart {
        let marker = window.pending_completion();
        drop(window);
        window = desk(&paths)?;
        assert_eq!(window.pending_completion(), marker);
    }
    assert!(window.poll_workspace()?);
    assert!(window.pending_completion().is_none());
    assert!(!window.completion_needs_refresh());
    assert_eq!(window.can_undo(), !restart);
    assert_eq!(window.view.cursor, cursor(2));
    assert_eq!(other.view.cursor, cursor(1));
    assert!(
        window
            .completion_notice()
            .unwrap()
            .contains("解锁 1 项工作 · B")
    );
    assert!(desk(&paths)?.pending_completion().is_none());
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
        id: crate::RequestId(Id::new_v4()),
        context: desk(&paths)?.sdk_session()?.context,
    };
    recovery::remember(&paths, &pending)?;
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
                Err(Failure::rejected(code, Some(request_id), "private details"))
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
    assert_eq!(original.pending_completion(), Some(pending));
    let stale = crate::Pending {
        id: crate::RequestId(Id::new_v4()),
        ..pending
    };
    assert!(original.dismiss_completion(stale).is_err());
    let error = original.dismiss_completion(pending).unwrap_err();
    assert_eq!(
        error.downcast_ref::<crate::ClientError>(),
        Some(&crate::ClientError::PermissionDenied)
    );
    assert!(!error.to_string().contains("private details"));
    assert_eq!(original.pending_completion(), Some(pending));
    assert_eq!(recovery::load(&paths, pending.context)?, [pending]);
    original.dismiss_completion(pending)?;
    assert!(original.pending_completion().is_none());
    assert!(concurrent.poll_workspace()?);
    assert!(concurrent.pending_completion().is_none());
    assert!(recovery::load(&paths, pending.context)?.is_empty());
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn two_tickets_for_one_user_never_share_pending_lookups() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    let open = |session| -> Result<Desk> {
        let mut desk = desk(&paths)?;
        let ticket = tempfile::NamedTempFile::new()?;
        let (bytes, _) = Access::issue(&cursor(1), session, ROOT);
        fs::write(ticket.path(), bytes)?;
        desk.access = Access::from_file(ticket.path(), "sdk")?;
        let mut identity = identity(1);
        identity.user.owner = false;
        identity.session = Some(session);
        desk.user = Some(identity.user.clone());
        desk.sdk = Some(Client::from_capabilities(
            Endpoint::new(paths.socket_path(), paths.data_dir()),
            desk.access.clone(),
            "sdk",
            Capabilities {
                identity,
                build: "fixture".into(),
                workspace: WorkspaceKind::SingleRoot,
                operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
            },
        )?);
        desk.restore_completions();
        Ok(desk)
    };
    let alpha = open(Id::new_v4())?;
    let pending = crate::Pending {
        id: crate::RequestId(Id::new_v4()),
        context: alpha.sdk_session()?.context,
    };
    recovery::remember(&paths, &pending)?;
    let beta = open(Id::new_v4())?;
    assert_eq!(beta.user_id(), alpha.user_id());
    assert_ne!(beta.session_id(), alpha.session_id());
    assert_eq!(beta.pending_completion(), None);
    assert_eq!(
        beta.sdk_session()?.reconcile(&pending),
        Err(crate::ClientError::ContextMismatch)
    );
    assert_eq!(
        open(alpha.session_id().unwrap())?.pending_completion(),
        Some(pending)
    );
    Ok(())
}
