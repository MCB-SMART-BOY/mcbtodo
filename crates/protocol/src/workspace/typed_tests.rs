use super::*;
use mcbtodo_domain::workspace::{Receipt, Request};
use std::{
    fs,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    time::Duration,
};

struct Example {
    home: tempfile::TempDir,
    listener: UnixListener,
    base: Cursor,
    id: Id,
}

impl Example {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let socket = home.path().join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let key = socket.with_extension("owner");
        fs::write(&key, "key").unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        Self {
            home,
            listener,
            base: Cursor {
                root: Id::new_v4(),
                epoch: Id::new_v4(),
                seq: 3,
                digest: "abc".into(),
            },
            id: Id::new_v4(),
        }
    }
    fn command(&self) -> Command {
        Command::Scoped {
            scope: self.base.root,
            operation: Box::new(Command::Daily {
                request: Request {
                    request_id: self.id,
                    base: self.base.clone(),
                    actions: vec![],
                },
                timezone: "UTC".into(),
                preview: false,
                confirm: None,
            }),
        }
    }
    fn receipt(&self) -> Receipt {
        Receipt {
            effect: None,
            actor: None,
            request_id: self.id,
            commit: None,
            cursor: self.base.clone(),
            created: vec![],
            completed: vec![],
            unlocked: vec![],
            reopened: vec![],
            events: vec![],
        }
    }
    fn send(&self, timeout: Duration) -> Result<Reply, ExchangeError> {
        request_typed(
            &self.home.path().join("daemon.sock"),
            self.home.path(),
            Some(&self.base),
            &Access::local("sdk"),
            &self.command(),
            timeout,
        )
    }
    fn exchange(&self, reply: impl FnOnce(&mut UnixStream)) -> Result<Reply, ExchangeError> {
        std::thread::scope(|s| {
            let sent = s.spawn(|| self.send(Duration::from_secs(2)));
            let (mut stream, _) = self.listener.accept().unwrap();
            let (_, command) = read_authorized(
                &mut stream,
                self.home.path(),
                (self.base.root, self.base.epoch),
                "key",
            )
            .unwrap();
            assert_eq!(command, self.command());
            reply(&mut stream);
            drop(stream);
            sent.join().unwrap()
        })
    }
}

#[test]
fn unknown_is_never_local_retry() {
    let test = Example::new();
    assert!(matches!(
        test.send(Duration::ZERO),
        Err(ExchangeError::NotSent(_))
    ));
    assert!(matches!(
        test.exchange(|_| {}),
        Err(ExchangeError::Unknown(_))
    ));
    let send = |result| test.exchange(|s| write_result(s, result).unwrap());
    let mut wrong = test.receipt();
    wrong.request_id = Id::new_v4();
    assert!(matches!(
        send(Ok(Reply::Receipt(wrong))),
        Err(ExchangeError::Unknown(_))
    ));
    let mut wrong = test.receipt();
    wrong.cursor.epoch = Id::new_v4();
    assert!(matches!(
        send(Ok(Reply::Receipt(wrong))),
        Err(ExchangeError::Unknown(_))
    ));
    assert_eq!(
        send(Ok(Reply::Receipt(test.receipt()))).unwrap(),
        Reply::Receipt(test.receipt())
    );
    let fail = |id| send(Err(Failure::rejected(FailureCode::Conflict, id, "test")));
    assert!(
        matches!(fail(Some(test.id)), Err(ExchangeError::Rejected(f)) if f.code == FailureCode::Conflict && f.request_id == Some(test.id))
    );
    assert!(matches!(fail(None), Err(ExchangeError::Unknown(_))));
    assert!(matches!(
        fail(Some(Id::new_v4())),
        Err(ExchangeError::Unknown(_))
    ));
}

#[test]
fn oversized_reply_cannot_claim_rejection() {
    let test = Example::new();
    let got = test.exchange(|s| {
        write_limited_result(s, Ok(Reply::Receipt(test.receipt())), 32).unwrap();
    });
    assert!(
        matches!(got, Err(ExchangeError::Unknown(ProtocolError::WorkspaceFailure(f))) if f.code == FailureCode::ReplyTooLarge && f.request_id == Some(test.id))
    );
}

#[test]
fn wrong_generation_and_bad_credentials_are_pre_dispatch_rejections() {
    let test = Example::new();
    for (expected, epoch, key) in [
        (FailureCode::RootChanged, Id::new_v4(), "key"),
        (
            FailureCode::Authentication,
            test.base.epoch,
            "not-the-owner",
        ),
    ] {
        std::thread::scope(|s| {
            let sent = s.spawn(|| test.send(Duration::from_secs(2)));
            let (mut stream, _) = test.listener.accept().unwrap();
            let err = read_authorized(&mut stream, test.home.path(), (test.base.root, epoch), key)
                .err()
                .unwrap();
            write_result(&mut stream, Err(Failure::admission(err))).unwrap();
            assert!(
                matches!(sent.join().unwrap(), Err(ExchangeError::Rejected(f)) if f.code == expected && f.request_id == Some(test.id))
            );
        });
    }
}

#[test]
fn old_envelope_is_rejected_before_decoding_an_incompatible_body() {
    let bytes = br#"{"protocol_version":2,"body":{"Err":"legacy"}}"#;
    let mut old = (bytes.len() as u32).to_be_bytes().to_vec();
    old.extend_from_slice(bytes);
    assert!(matches!(
        wire::read_parts::<Call<Command>>(&mut old.as_slice(), LIMIT),
        Err(ProtocolError::UnsupportedVersion(2))
    ));
    let test = Example::new();
    assert!(matches!(
        test.exchange(|s| s.write_all(&old).unwrap()),
        Err(ExchangeError::Unknown(ProtocolError::UnsupportedVersion(2)))
    ));
    assert_eq!(crate::worker::WORKER_PROTOCOL_VERSION, 2);
}

#[test]
fn named_credentials_never_fall_back_to_owner() {
    let test = Example::new();
    let ticket = test.home.path().join("ticket");
    assert!(Access::from_file(&ticket, "sdk").is_err());
    let (raw, _) = Access::issue(&test.base, test.id, test.base.root);
    fs::write(&ticket, &raw).unwrap();
    fs::set_permissions(&ticket, fs::Permissions::from_mode(0o600)).unwrap();
    let access = Access::from_file(&ticket, "sdk").unwrap();
    assert_eq!(access.session_id(), Some(test.id));
    assert_eq!(access.scope(), Some(test.base.root));
    fs::write(&ticket, b"not a session").unwrap();
    assert!(Access::from_file(&ticket, "sdk").is_err());
}

#[test]
fn request_timeout_after_the_frame_is_written_preserves_uncertainty() {
    let test = Example::new();
    // The local listener queues the request but sends no response.
    assert!(matches!(
        test.send(Duration::from_millis(250)),
        Err(ExchangeError::Unknown(ProtocolError::Io(e))) if e.kind() == io::ErrorKind::TimedOut
    ));
    test.listener.set_nonblocking(true).unwrap();
    let (mut stream, _) = test.listener.accept().unwrap();
    let (_, command) = read_authorized(
        &mut stream,
        test.home.path(),
        (test.base.root, test.base.epoch),
        "key",
    )
    .unwrap();
    assert_eq!(command, test.command());
    assert!(matches!(test.listener.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
}

#[test]
fn missing_admin_or_preview_replies_do_not_misreport_reads_as_writes() {
    use mcbtodo_domain::workspace::access::Admin;
    let attempt = |cmd: &Command| {
        ExchangeError::Unknown(ProtocolError::Workspace("lost".into())).into_protocol_error(cmd)
    };
    assert!(matches!(
        attempt(&Command::Admin(Admin::ScopeAccess)),
        ProtocolError::Workspace(_)
    ));
    assert!(matches!(
        attempt(&Command::Admin(Admin::AddUser {
            name: "demo".into()
        })),
        ProtocolError::OutcomeUnknown(_)
    ));
    let Command::Scoped { operation, .. } = Example::new().command() else {
        unreachable!()
    };
    let Command::Daily {
        request, timezone, ..
    } = *operation
    else {
        unreachable!()
    };
    let preview = Command::Daily {
        request,
        timezone,
        preview: true,
        confirm: None,
    };
    assert!(matches!(attempt(&preview), ProtocolError::Workspace(_)));
}
