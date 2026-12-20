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
        access::{Attribution, Identity, Right, User},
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

fn fixture<F>(
    exchanges: usize,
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
                    identity: identity(),
                    workspace: WorkspaceKind::SingleRoot,
                    build: "fixture".into(),
                    operations: vec![Capability::Daily, Capability::Board, Capability::Receipt],
                }))),
                (
                    _,
                    Command::Scoped {
                        scope: ROOT,
                        operation,
                    },
                ) => match *operation {
                    Command::Whoami => Some(Reply::Identity(identity())),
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
