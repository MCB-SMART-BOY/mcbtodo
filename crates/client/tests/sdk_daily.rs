//! Faults at the socket boundary. Real daemon and separate Cargo resolver:
//! cargo xtask smoke sdk
#![cfg(target_os = "linux")]

use mcbtodo_client::{
    Client, ClientError, Credentials, DailyAction, Endpoint, ItemId, Session, SubmitOutcome,
    TimeZone,
};
use mcbtodo_domain::{
    Id,
    workspace::{
        Cursor, Receipt,
        access::{Attribution, Identity, Right, UserView as User},
        service::{Capabilities, Capability, Command, Reply, WorkspaceKind},
    },
};
use mcbtodo_protocol::workspace::{Access, read_authorized, write_result};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    thread,
    time::Duration,
};

const ITEM: Id = Id::from_u128(57);
const ROOT: Id = Id::from_u128(10);
const USER: Id = Id::from_u128(11);
const SESSION: Id = Id::from_u128(12);

#[test]
fn remote_endpoint_rejects_an_unbound_ticket() {
    let ticket = tempfile::NamedTempFile::new().unwrap();
    let (bytes, _) = Access::issue(&identity().cursor, SESSION, ROOT);
    fs::write(ticket.path(), bytes).unwrap();
    let credentials = Credentials::from_file(ticket.path()).unwrap();
    assert!(!credentials.is_remote());
    assert!(matches!(
        Client::connect(Endpoint::remote(), credentials),
        Err(ClientError::InvalidRequest)
    ));
}

fn identity() -> Identity {
    Identity {
        user: User {
            id: USER,
            name: "isolated fixture".into(),
            owner: false,
        },
        session: Some(SESSION),
        scope: ROOT,
        rights: [Right::Read, Right::Write].into_iter().collect(),
        cursor: Cursor {
            root: ROOT,
            epoch: Id::from_u128(13),
            seq: 1,
            digest: "one".into(),
        },
    }
}

// The only successful write changes the head once. No request can be
// acknowledged by an unrelated session even if its ID matches.
fn receipt(id: Id, changed: bool) -> Receipt {
    let mut cursor = identity().cursor;
    if changed {
        cursor.seq += 1;
        cursor.digest = "two".into();
    }
    Receipt {
        actor: Some(Attribution {
            user: USER,
            session: Some(SESSION),
            scope: ROOT,
            grant: None,
            input: "sdk".into(),
        }),
        request_id: id,
        commit: changed.then(|| Id::from_u128(20)),
        cursor,
        completed: if changed { vec![ITEM] } else { vec![] },
        effect: None,
        created: vec![],
        reopened: vec![],
        unlocked: vec![],
        events: vec![],
    }
}

fn fixture<F>(exchanges: usize, respond: F) -> (tempfile::TempDir, Session, thread::JoinHandle<()>)
where
    F: FnMut(Command) -> Option<Reply> + Send + 'static,
{
    fixture_as(exchanges, identity(), respond)
}

fn fixture_as<F>(
    exchanges: usize,
    principal: Identity,
    mut respond: F,
) -> (tempfile::TempDir, Session, thread::JoinHandle<()>)
where
    F: FnMut(Command) -> Option<Reply> + Send + 'static,
{
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    let socket = path.join("daemon.sock");
    let ticket = path.join("private");
    let (bytes, _) = Access::issue(&identity().cursor, SESSION, ROOT);
    fs::write(&ticket, bytes).unwrap();
    fs::set_permissions(&ticket, fs::Permissions::from_mode(0o600)).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let endpoint = Endpoint::new(socket, &path).with_timeout(Duration::from_secs(2));
    let peer = thread::spawn(move || {
        for i in 0..exchanges + 2 {
            let (mut stream, _) = listener.accept().unwrap();
            let (caller, command) =
                read_authorized(&mut stream, &path, (ROOT, identity().cursor.epoch), "").unwrap();
            assert_eq!(caller.session.unwrap().0, SESSION);
            let reply = match (i, command) {
                (0, Command::Capabilities) => Some(Reply::Capabilities(Box::new(Capabilities {
                    identity: principal.clone(),
                    workspace: WorkspaceKind::SingleRoot,
                    build: "27.1.5".into(),
                    operations: vec![Capability::Daily, Capability::Board, Capability::Receipt],
                }))),
                (
                    _,
                    Command::Scoped {
                        scope: ROOT,
                        operation,
                    },
                ) => match *operation {
                    Command::Whoami => Some(Reply::Identity(principal.clone())),
                    operation => respond(operation),
                },
                _ => panic!("unexpected operation or scope"),
            };
            if let Some(reply) = reply {
                write_result(&mut stream, Ok(reply)).unwrap();
            }
        }
    });
    let session = Client::connect(endpoint, Credentials::from_file(ticket).unwrap())
        .unwrap()
        .session(None)
        .unwrap();
    (dir, session, peer)
}

#[cfg(feature = "interactive")]
#[test]
fn vault_rights_and_effects_are_independent() {
    use mcbtodo_client::vault::{Ability, Vault};
    let (_temp, session, peer) = fixture(3, |command| match command {
        Command::Daily {
            request,
            preview: false,
            ..
        } => Some(Reply::Receipt(receipt(request.request_id, true))),
        Command::Receipt { request_id } => Some(Reply::Receipt(receipt(request_id, true))),
        _ => panic!("unexpected read or retry"),
    });
    let source: &dyn Vault = &session;
    let ops = source.operations().unwrap();
    assert!(matches!(ops.catalog, Ability::Denied));
    assert!(matches!(ops.text, Ability::Denied));
    let Ability::Available(writer) = ops.daily else {
        panic!("missing writer")
    };
    let Ability::Available(recovery) = ops.reconcile else {
        panic!("missing receipt lookup")
    };
    let base = ops.workspace_cursor.as_ref().unwrap();
    let item: ItemId = ITEM.to_string().parse().unwrap();
    let work = writer
        .prepare_daily(base, TimeZone::UTC, vec![DailyAction::Complete(item)])
        .unwrap();
    let SubmitOutcome::Acknowledged(ack) = writer.submit(&work) else {
        panic!("write not confirmed")
    };
    assert_eq!(ack.id(), work.id());
    assert_eq!(recovery.reconcile(&work.pending()).unwrap().id(), work.id());
    peer.join().unwrap();
}

#[cfg(feature = "interactive")]
#[test]
fn scoped_catalog_only_reopens_the_selected_visible_revision() {
    use mcbtodo_client::vault::{Ability, Page, Position, Vault};
    use mcbtodo_domain::workspace::service::{Note, ScopeNotes};
    let mut reader = identity();
    reader.rights = [Right::Notes].into_iter().collect();
    let mut reads = 0;
    let (_temp, session, peer) = fixture_as(4, reader, move |command| {
        assert!(matches!(command, Command::ScopeNotes));
        reads += 1;
        let note = Note {
            resource: ITEM,
            link: Id::from_u128(91),
            revision: Id::from_u128(if reads == 3 { 93 } else { 92 }),
            bytes: 5,
            text: (reads != 2).then(|| "hello".into()),
        };
        Some(Reply::ScopeNotes(Box::new(ScopeNotes {
            scope_revision: 1,
            cursor: identity().cursor,
            scope: ROOT,
            name: "scope".into(),
            notes: vec![note],
            omitted: 2,
            project: None,
        })))
    });
    let ops = session.operations().unwrap();
    assert!(matches!(ops.daily, Ability::Denied));
    assert!(matches!(ops.reconcile, Ability::Denied));
    let Ability::Available(catalog) = ops.catalog else {
        panic!("missing catalog")
    };
    let page = catalog.resources(Page::default()).unwrap();
    assert!(matches!(page.position, Position::Workspace(ref c) if c.sequence() == 1));
    assert_eq!(page.omitted, 2);
    assert!(page.next.is_none());
    assert_eq!(page.resources.len(), 1);
    assert!(page.resources[0].read_text().is_err(), "budget lost");
    assert!(
        page.resources[0].read_text().is_err(),
        "new revision substituted"
    );
    peer.join().unwrap();
}

fn prepared(session: &Session) -> mcbtodo_client::PreparedDaily {
    let item: ItemId = ITEM.to_string().parse().unwrap();
    session
        .prepare_daily(
            session.identity().unwrap().cursor(),
            TimeZone::UTC,
            [DailyAction::Complete(item)],
        )
        .unwrap()
}

#[test]
fn saved_even_when_refresh_fails() {
    let (_temp, s, peer) = fixture(3, |command| match command {
        Command::Daily { request, .. } => Some(Reply::Receipt(receipt(request.request_id, true))),
        Command::Board { .. } => None,
        _ => panic!("unexpected retry"),
    });
    let write = prepared(&s);
    let SubmitOutcome::Acknowledged(saved) = s.submit(&write) else {
        panic!("lost success")
    };
    assert!(s.board(None, TimeZone::UTC).is_err());
    assert_eq!(saved.id(), write.id());
    assert!(saved.commit().is_some());
    peer.join().unwrap();
}

#[test]
fn unchanged_receipt_is_valid() {
    let (_temp, s, peer) = fixture(2, |command| {
        let Command::Daily { request, .. } = command else {
            panic!()
        };
        Some(Reply::Receipt(receipt(request.request_id, false)))
    });
    let write = prepared(&s);
    let SubmitOutcome::Acknowledged(saved) = s.submit(&write) else {
        panic!("missing acknowledgement")
    };
    assert_eq!(saved.commit(), None);
    assert_eq!(saved.cursor(), write.base());
    peer.join().unwrap();
}

#[test]
fn lost_reply_uses_original_request() {
    let mut sent = None;
    let (_temp, s, peer) = fixture(3, move |command| match command {
        Command::Daily { request, .. } => {
            assert!(sent.replace(request.request_id).is_none());
            None
        }
        Command::Receipt { request_id } => {
            assert_eq!(sent, Some(request_id));
            Some(Reply::Receipt(receipt(request_id, true)))
        }
        _ => panic!("expected one write followed by one read"),
    });
    let write = prepared(&s);
    let marker = write.pending().to_string();
    let SubmitOutcome::OutcomeUnknown { pending, .. } = s.submit(&write) else {
        panic!("expected uncertainty")
    };
    assert_eq!(pending, marker.parse().unwrap());
    let shell = marker.replace("/sdk/", "/shell/").parse().unwrap();
    assert_eq!(s.reconcile(&shell), Err(ClientError::ContextMismatch));
    assert!(
        marker
            .replace("/sdk/", "/other/")
            .parse::<mcbtodo_client::Pending>()
            .is_err()
    );
    assert_eq!(s.reconcile(&pending).unwrap().id(), write.id());
    peer.join().unwrap();
}

#[test]
fn wrong_actor_or_wrong_id_cannot_acknowledge() {
    for wrong_actor in [false, true] {
        let (_temp, s, peer) = fixture(2, move |command| {
            let Command::Daily { request, .. } = command else {
                panic!()
            };
            let mut bad = receipt(request.request_id, true);
            if wrong_actor {
                bad.actor.as_mut().unwrap().session = None;
            } else {
                bad.request_id = Id::new_v4();
            }
            Some(Reply::Receipt(bad))
        });
        let op = prepared(&s);
        assert!(
            matches!(s.submit(&op), SubmitOutcome::OutcomeUnknown { pending, .. } if pending.id() == op.id())
        );
        peer.join().unwrap();
    }
}

#[test]
fn disconnected_before_write_never_opens_the_root() {
    let (temp, s, peer) = fixture(1, |_| panic!());
    let op = prepared(&s);
    peer.join().unwrap();
    assert!(matches!(
        s.submit(&op),
        SubmitOutcome::NotSent(ClientError::Unavailable)
    ));
    assert!(!temp.path().join(".mcb").exists());
    assert!(Credentials::from_file(temp.path().join("absent")).is_err());
}

#[test]
fn missing_optional_capabilities_prevent_requests() {
    let (_dir, session, peer) = fixture(1, |_| panic!("an unadvertised method was attempted"));
    let identity = session.identity().unwrap();
    peer.join().unwrap();
    assert!(matches!(
        session.resolve(&["one"]),
        Err(ClientError::Incompatible)
    ));
    assert!(matches!(
        session.query(mcbtodo_client::Query::Next, None, TimeZone::UTC),
        Err(ClientError::Incompatible)
    ));
    assert!(matches!(
        session.changes(identity.cursor(), 1),
        Err(ClientError::Incompatible)
    ));
    assert!(matches!(
        session.plans(TimeZone::UTC),
        Err(ClientError::Incompatible)
    ));
    assert!(matches!(
        session.scope_access(),
        Err(ClientError::Incompatible)
    ));
}

#[test]
fn creation_and_rename_are_available_without_a_workbench() {
    use mcbtodo_domain::workspace::Action;
    let mut created = None;
    let (_dir, session, peer) = fixture(4, move |command| match command {
        Command::Daily { request, .. } => {
            let mut saved = receipt(request.request_id, true);
            saved.completed.clear();
            match &request.actions[..] {
                [
                    Action::Add {
                        id,
                        home,
                        title,
                        requires,
                    },
                ] => {
                    assert_eq!(*home, ROOT);
                    assert_eq!(title.len(), 4096);
                    assert!(requires.is_empty());
                    saved.created.push(*id);
                    created = Some(saved.clone());
                }
                [Action::Edit { id, title }] => {
                    assert_eq!(*id, created.as_ref().unwrap().created[0]);
                    assert_eq!(title, "edited");
                    saved.cursor.seq = request.base.seq + 1;
                }
                _ => panic!("expected one ordinary edit"),
            }
            Some(Reply::Receipt(saved))
        }
        Command::Receipt { request_id } => {
            let original = created.as_ref().unwrap();
            assert_eq!(original.request_id, request_id);
            Some(Reply::Receipt(original.clone()))
        }
        _ => panic!("unexpected exchange"),
    });
    let identity = session.identity().unwrap();
    for invalid in ["".into(), "  ".into(), "a\0b".into(), "z".repeat(4097)] {
        assert!(matches!(
            session.prepare_daily(
                identity.cursor(),
                TimeZone::UTC,
                [DailyAction::Add { title: invalid }]
            ),
            Err(ClientError::InvalidRequest)
        ));
    }
    let op = session
        .prepare_daily(
            identity.cursor(),
            TimeZone::UTC,
            [DailyAction::Add {
                title: format!("中{}", "x".repeat(4093)),
            }],
        )
        .unwrap();
    let SubmitOutcome::Acknowledged(saved) = session.submit(&op) else {
        panic!("expected created item")
    };
    assert_eq!(saved.created().len(), 1);
    assert_eq!(session.reconcile(&op.pending()).unwrap(), saved);
    let rename = session
        .prepare_daily(
            saved.cursor(),
            TimeZone::UTC,
            [DailyAction::Rename {
                item: saved.created()[0],
                title: "edited".into(),
            }],
        )
        .unwrap();
    assert!(matches!(
        session.submit(&rename),
        SubmitOutcome::Acknowledged(_)
    ));
    peer.join().unwrap();
}

fn handshake(
    build: &'static str,
    protocol: u16,
    operations: Vec<Capability>,
) -> Result<Client, ClientError> {
    handshake_with_profile(
        build,
        protocol,
        Some(mcbtodo_client::WORKSPACE_CONTRACT),
        operations,
    )
}

fn handshake_with_profile(
    build: &'static str,
    protocol: u16,
    profile: Option<&'static str>,
    operations: Vec<Capability>,
) -> Result<Client, ClientError> {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    let socket = path.join("daemon.sock");
    let ticket = path.join("private");
    let (bytes, _) = Access::issue(&identity().cursor, SESSION, ROOT);
    fs::write(&ticket, bytes).unwrap();
    fs::set_permissions(&ticket, fs::Permissions::from_mode(0o600)).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let endpoint = Endpoint::new(socket, &path).with_timeout(Duration::from_secs(2));
    let peer = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (_, command) =
            read_authorized(&mut stream, &path, (ROOT, identity().cursor.epoch), "").unwrap();
        assert!(matches!(command, Command::Capabilities));
        let reply = Reply::Capabilities(Box::new(Capabilities {
            identity: identity(),
            workspace: WorkspaceKind::SingleRoot,
            build: build.into(),
            operations,
        }));
        let mut envelope = serde_json::json!({
            "protocol_version": protocol,
            "body": { "Ok": reply },
        });
        if let Some(profile) = profile {
            envelope["workspace_contract"] = profile.into();
        }
        let body = serde_json::to_vec(&envelope).unwrap();
        stream
            .write_all(&(body.len() as u32).to_be_bytes())
            .unwrap();
        stream.write_all(&body).unwrap();
    });
    let client = Client::connect(endpoint, Credentials::from_file(ticket).unwrap());
    peer.join().unwrap();
    client
}

#[test]
fn service_build_is_diagnostic_and_cannot_override_the_contract() {
    let ipc = mcbtodo_client::WORKSPACE_IPC;
    let required = vec![Capability::Daily, Capability::Board, Capability::Receipt];
    let service = handshake("43.2.10", ipc, required.clone()).unwrap();
    assert_eq!(service.capabilities().build(), "43.2.10");
    assert_eq!(service.capabilities().protocol(), ipc);
    for wrong in [ipc - 1, ipc + 1] {
        assert!(matches!(
            handshake("43.2.10", wrong, required.clone()),
            Err(ClientError::Incompatible)
        ));
    }
    for (version, profile) in [
        (9, None),
        (11, None),
        (11, Some("segments-v2.plan-set-v1")),
        (12, Some("segments-v2.plan-set-v1.vault-v1")),
        (ipc, Some("segments-v2.plan-set-v1.vault-v1")),
        (ipc, None),
        (ipc, Some("segments-v2.plan-set-v1")),
        (ipc, Some("unknown")),
    ] {
        assert!(matches!(
            handshake_with_profile("43.2.10", version, profile, required.clone()),
            Err(ClientError::Incompatible)
        ));
    }
    for missing in &required {
        let partial = required
            .iter()
            .copied()
            .filter(|op| op != missing)
            .collect();
        assert!(matches!(
            handshake("43.2.10", ipc, partial),
            Err(ClientError::Incompatible)
        ));
    }
}

#[test]
fn creation_and_prerequisite_previews_need_a_visible_decision() {
    let (_temp, session, peer) = fixture(3, |command| {
        let Command::Daily {
            request,
            preview: true,
            ..
        } = command
        else {
            panic!("an unreviewed action must never be sent")
        };
        Some(Reply::Review(Box::new(
            mcbtodo_domain::workspace::service::DailyReview {
                request_id: request.request_id,
                base: request.base,
                changes: vec![],
                conflicts: vec![],
                schedule: None,
                proof: format!("{}.{}", request.request_id, "a".repeat(64)),
            },
        )))
    });
    let identity = session.identity().unwrap();
    for action in [
        DailyAction::Add {
            title: "new".into(),
        },
        DailyAction::Require {
            item: ITEM.to_string().parse().unwrap(),
            prerequisite: Id::new_v4().to_string().parse().unwrap(),
            present: true,
        },
    ] {
        let prepared = session
            .prepare_daily(identity.cursor(), TimeZone::UTC, [action])
            .unwrap();
        assert!(matches!(
            session.preview(&prepared),
            Err(ClientError::InvalidResponse)
        ));
    }
    peer.join().unwrap();
}

#[test]
fn member_list_is_bound_to_the_current_scope_epoch_and_account() {
    use mcbtodo_client::ScopeMember;
    let mut i = 0;
    let (_temp, session, peer) = fixture(6, move |command| {
        assert_eq!(command, Command::ScopeMembers);
        let mut cursor = identity().cursor;
        let mut scope = ROOT;
        let mut members = vec![
            ScopeMember {
                id: USER,
                name: "member".into(),
                owner: false,
                can_execute: true,
                can_review: true,
            },
            ScopeMember {
                id: Id::from_u128(50),
                name: "owner".into(),
                owner: true,
                can_execute: true,
                can_review: true,
            },
        ];
        match i {
            0 => scope = Id::new_v4(),
            1 => cursor.epoch = Id::new_v4(),
            2 => members[0].id = Id::new_v4(),
            3 => members.push(members[1].clone()),
            4 => {
                members[0].owner = true;
                members[1].owner = false;
            }
            _ => {}
        }
        i += 1;
        Some(Reply::ScopeMembers {
            cursor,
            scope,
            members,
        })
    });
    for _ in 0..4 {
        assert!(session.scope_members().is_err());
    }
    // An ordinary session can see the user's new directory entitlement.
    assert!(session.scope_members().unwrap()[0].owner);
    assert_eq!(session.scope_members().unwrap().len(), 2);
    peer.join().unwrap();
}
