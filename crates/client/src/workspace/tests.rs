use super::*;
use std::{fs, os::unix::net::UnixListener};

fn owner_context(base: &Cursor) -> crate::session::Context {
    crate::session::Context {
        root: crate::RootId(base.root),
        epoch: crate::EpochId(base.epoch),
        user: crate::UserId(Id::from_u128(42)),
        session: None,
        scope: ScopeId(base.root),
    }
}

fn fixture(root: &Path, open: Option<terminal::Open>) -> Workspace {
    Workspace {
        root: root.to_owned(),
        scope: None,
        route: Route::Pending {
            socket: root.join("daemon.sock"),
            access: Access::local("cli"),
            open,
        },
    }
}

#[test]
fn failed_handshake_cannot_switch_to_local_after_the_listener_disappears() -> Result<()> {
    let home = tempfile::tempdir()?;
    let socket = home.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket)?;
    let mut workspace = fixture(home.path(), Some(|_| panic!("crossed ownership boundary")));
    // The listener is reachable but has no local owner credential.
    let error = workspace.head().unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::MissingDaemonCredential)
    ));
    drop(listener);
    fs::remove_file(socket)?;
    assert!(workspace.head().is_err());
    Ok(())
}

#[test]
fn only_an_explicit_local_owner_can_handle_a_missing_listener() -> Result<()> {
    let home = tempfile::tempdir()?;
    let mut online = fixture(home.path(), None);
    assert_eq!(
        online.head().unwrap_err().to_string(),
        "workspace daemon unavailable"
    );
    let mut offline = fixture(home.path(), Some(|_| bail!("local owner selected")));
    assert_eq!(
        offline.head().unwrap_err().to_string(),
        "local owner selected"
    );
    Ok(())
}

#[test]
fn preview_never_displays_a_receipt_as_a_save() -> Result<()> {
    use mcbtodo_domain::workspace::access::Attribution;
    let execute = |command: Command| -> Option<Result<Reply>> {
        let Command::Daily {
            request,
            preview: true,
            ..
        } = command
        else {
            unreachable!()
        };
        Some(Ok(Reply::Receipt(Receipt {
            actor: Some(Attribution {
                user: Id::from_u128(42),
                session: None,
                scope: request.base.root,
                grant: None,
                input: "cli".into(),
            }),
            request_id: request.request_id,
            cursor: request.base,
            commit: None,
            effect: None,
            completed: vec![],
            created: vec![],
            reopened: vec![],
            unlocked: vec![],
            events: vec![],
        })))
    };
    let request = Request {
        request_id: Id::new_v4(),
        base: Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 1,
            digest: "original".into(),
        },
        actions: vec![],
    };
    let workspace = Workspace {
        root: PathBuf::new(),
        scope: None,
        route: Route::Local(Box::new(execute), owner_context(&request.base)),
    };
    assert!(
        workspace
            .daily(request, chrono_tz::UTC, true, None)
            .is_err()
    );
    Ok(())
}

#[test]
fn uncertain_local_commit_preserves_the_exact_request_id() {
    let request = Request {
        request_id: Id::new_v4(),
        base: Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 1,
            digest: "original".into(),
        },
        actions: vec![],
    };
    let id = request.request_id.to_string();
    let mut execute: terminal::Execute = Box::new(|_| None);
    let error = terminal::local(&mut execute, Command::Apply(request)).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::OutcomeUnknown(message)) if message.contains(&id)
    ));
}
