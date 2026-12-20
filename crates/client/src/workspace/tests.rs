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

fn fixture(root: &Path, open: Option<OpenOwner>) -> Workspace {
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
fn snapshot_and_history_keep_session_metadata_without_verifiers() -> Result<()> {
    use mcbtodo_domain::workspace::{access::Session as Ticket, service::Batch};

    struct Owner {
        ticket: Ticket,
        base: Cursor,
    }
    impl LocalOwner for Owner {
        fn handle(&mut self, command: Command) -> Result<Reply> {
            let head = Cursor {
                seq: 1,
                ..self.base.clone()
            };
            match command {
                Command::Show => Ok(Reply::Show(Snapshot {
                    cursor: head,
                    sessions: vec![self.ticket.clone()],
                    users: vec![],
                    grants: vec![],
                    proposals: vec![],
                    scopes: vec![],
                    items: vec![],
                    members: vec![],
                    resources: vec![],
                    relations: vec![],
                    events: vec![],
                })),
                Command::Changes { base, .. } => Ok(Reply::Changes(Page {
                    base,
                    head: head.clone(),
                    batches: vec![Batch {
                        cursor: head,
                        changes: vec![Change::Session(self.ticket.clone())],
                    }],
                })),
                _ => unreachable!(),
            }
        }
        fn uncertain(&self) -> bool {
            false
        }
    }

    let base = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 0,
        digest: "initial".into(),
    };
    let ticket = Ticket {
        id: Id::new_v4(),
        user: Id::new_v4(),
        scope: base.root,
        closed: true,
        verifier: "private".into(),
    };
    let expected = ticket.info();
    let mut workspace = Workspace {
        root: PathBuf::new(),
        scope: None,
        route: Route::Local(
            Box::new(Owner {
                ticket,
                base: base.clone(),
            }),
            owner_context(&base),
        ),
    };
    let snapshot = workspace.show()?;
    let page = workspace.changes(base, 1)?;
    let Change::Session(history) = &page.batches[0].changes[0] else {
        panic!("lost session event")
    };
    for row in [&snapshot.sessions[0], history] {
        assert_eq!(row.info(), expected);
        assert!(row.verifier.is_empty());
    }
    Ok(())
}

#[test]
fn preview_never_displays_a_receipt_as_a_save() -> Result<()> {
    use mcbtodo_domain::workspace::access::Attribution;
    struct Owner;
    impl LocalOwner for Owner {
        fn handle(&mut self, command: Command) -> Result<Reply> {
            let Command::Daily {
                request,
                preview: true,
                ..
            } = command
            else {
                unreachable!()
            };
            Ok(Reply::Receipt(Receipt {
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
            }))
        }
        fn uncertain(&self) -> bool {
            false
        }
    }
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
        route: Route::Local(Box::new(Owner), owner_context(&request.base)),
    };
    assert!(
        workspace
            .daily(request, chrono_tz::UTC, true, None)
            .is_err()
    );
    Ok(())
}
