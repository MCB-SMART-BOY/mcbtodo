//! One root-bound exchange. Only an absent listener permits offline opening.
//! Apply uses the durable request identity when the client loses its reply.
mod access;
#[cfg(any(windows, target_os = "macos", target_os = "android", test))]
mod attached;
#[cfg(any(windows, target_os = "macos", target_os = "android", test))]
pub use attached::Attached;
#[cfg(all(not(target_os = "android"), any(windows, target_os = "macos", test)))]
pub use attached::serve_attached;
mod outcome;
pub(crate) mod remote;
use crate::{ProtocolError, wire};
pub use access::{Access, secret};
use mcbtodo_domain::workspace::access::Caller;
use mcbtodo_domain::{
    Id,
    workspace::{
        Cursor,
        service::{Command, Reply},
    },
};
pub use outcome::{ExchangeError, Failure, FailureCode, request_id};
pub use remote::DeadlineTcp;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};

// A 64 MiB encoded business request plus root path and transport envelope.
const LIMIT: usize = 65 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call<T> {
    access: Access,
    root: Vec<u8>,
    identity: Option<(Id, Id)>,
    operation: T,
}

pub fn write_command(
    writer: &mut impl Write,
    socket: &Path,
    root: &Path,
    command: &Command,
) -> Result<(), ProtocolError> {
    write_call(
        writer,
        root,
        None,
        Access::load("cli")?.wire(socket)?,
        command,
    )
}
fn write_call(
    writer: &mut impl Write,
    root: &Path,
    identity: Option<(Id, Id)>,
    access: Access,
    command: &Command,
) -> Result<(), ProtocolError> {
    send_call(writer, Some(root), identity, access, command)
}

fn send_call(
    writer: &mut impl Write,
    root: Option<&Path>,
    identity: Option<(Id, Id)>,
    access: Access,
    command: &Command,
) -> Result<(), ProtocolError> {
    let path = root
        .map(Path::canonicalize)
        .transpose()
        .map_err(|e| ProtocolError::Workspace(format!("resolving root: {e}")))?
        .unwrap_or_default();
    let call = Call {
        access,
        root: path.as_os_str().as_encoded_bytes().to_vec(),
        identity,
        operation: command,
    };
    wire::write_parts(writer, &call, LIMIT)
}

/// Compare to the canonical root pinned by the server. No path supplied by
/// the client is opened or resolved on the server.
pub fn read_authorized(
    reader: &mut impl Read,
    root: &Path,
    identity: (Id, Id),
    key: &str,
) -> Result<(Caller, Command), ProtocolError> {
    read_call(reader, identity, Some((root, key)))
}

/// On an authenticated TLS transport the server selects the root. Require an
/// explicit workspace identity and ticket. Local cookies are never eligible.
pub fn read_remote_authorized(
    reader: &mut impl Read,
    identity: (Id, Id),
) -> Result<(Caller, Command), ProtocolError> {
    read_call(reader, identity, None)
}

fn read_call(
    reader: &mut impl Read,
    identity: (Id, Id),
    local: Option<(&Path, &str)>,
) -> Result<(Caller, Command), ProtocolError> {
    let call: Call<Command> = wire::read_parts(reader, LIMIT)?;
    let id = request_id(&call.operation);
    let matches_root = match local {
        Some((path, _)) => {
            call.root == path.as_os_str().as_encoded_bytes()
                && call.identity.is_none_or(|expected| expected == identity)
        }
        None => call.root.is_empty() && call.identity == Some(identity),
    };
    if !matches_root {
        return Err(Failure::rejected(
            FailureCode::RootChanged,
            id,
            "workspace root or epoch changed. Reconnect explicitly",
        )
        .into());
    }
    let caller = call
        .access
        .authenticate(local.map(|(_, key)| key), identity)
        .map_err(|e| Failure::rejected(FailureCode::Authentication, id, e.to_string()))?;
    Ok((caller, call.operation))
}

pub fn write_result(
    writer: &mut impl Write,
    result: Result<Reply, Failure>,
) -> Result<(), ProtocolError> {
    write_limited_result(writer, result, LIMIT)
}

fn write_limited_result(
    writer: &mut impl Write,
    result: Result<Reply, Failure>,
    limit: usize,
) -> Result<(), ProtocolError> {
    match wire::write_parts(writer, &result, limit) {
        Err(ProtocolError::FrameSize(_)) => {
            // Encoding failed before any response bytes were sent. The owner's
            // decision may already be durable, even for a no-change receipt.
            let id = match result {
                Ok(Reply::Receipt(r)) => Some(r.request_id),
                Ok(Reply::Review(r)) => Some(r.request_id),
                Err(f) => f.request_id,
                _ => None,
            };
            let failure = Failure::unknown(
                FailureCode::ReplyTooLarge,
                id,
                "workspace reply exceeds 65 MiB",
            );
            wire::write(writer, &Err::<Reply, _>(failure))
        }
        other => other,
    }
}

pub fn request(socket: &Path, root: &Path, command: Command) -> Result<Reply, ProtocolError> {
    request_if_running(socket, root, &command)?.ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotConnected, "workspace daemon not running").into()
    })
}

/// No listener means no admission. A permission failure, wrong root, bad
/// frame, timeout or disconnect must never turn into a second submission.
pub fn request_if_running(
    socket: &Path,
    root: &Path,
    command: &Command,
) -> Result<Option<Reply>, ProtocolError> {
    request_if_running_as(socket, root, &Access::load("cli")?, command)
}
pub fn request_if_running_as(
    socket: &Path,
    root: &Path,
    access: &Access,
    command: &Command,
) -> Result<Option<Reply>, ProtocolError> {
    exchange(socket, root, None, access, command, Duration::from_secs(60))
        .map_err(|e| e.into_protocol_error(command))
}

/// Pin an interactive session across reconnects. Sequence changes are allowed,
/// replacement of the workspace at the same filesystem path is not.
pub fn request_as(
    socket: &Path,
    root: &Path,
    base: Option<&Cursor>,
    access: &Access,
    command: Command,
) -> Result<Reply, ProtocolError> {
    request_typed(
        socket,
        root,
        base,
        access,
        &command,
        Duration::from_secs(60),
    )
    .map_err(|e| e.into_protocol_error(&command))
}

/// Make one bounded exchange. No listener is a transport error. In particular,
/// a named session must never acquire local ownership after a disconnect.
pub fn request_typed(
    socket: &Path,
    root: &Path,
    base: Option<&Cursor>,
    access: &Access,
    command: &Command,
    timeout: Duration,
) -> Result<Reply, ExchangeError> {
    exchange(
        socket,
        root,
        base.map(|c| (c.root, c.epoch)),
        access,
        command,
        timeout,
    )?
    .ok_or_else(|| {
        ExchangeError::NotSent(
            io::Error::new(io::ErrorKind::NotConnected, "workspace daemon not running").into(),
        )
    })
}

fn exchange(
    socket: &Path,
    root: &Path,
    identity: Option<(Id, Id)>,
    access: &Access,
    command: &Command,
    timeout: Duration,
) -> Result<Option<Reply>, ExchangeError> {
    // Route before touching the local filesystem. A remote failure must
    // never select another workspace or permit an offline retry.
    if let Some(server) = &access.server {
        return server
            .exchange(identity, access, command, timeout)
            .map(Some);
    }
    #[cfg(any(windows, target_os = "macos", target_os = "android"))]
    {
        attached::exchange(socket, root, identity, access, command, timeout)
    }
    #[cfg(not(any(
        windows,
        target_os = "macos",
        target_os = "linux",
        target_os = "android"
    )))]
    {
        let _ = (socket, root, identity, access, command, timeout);
        Ok(None)
    }
    #[cfg(target_os = "linux")]
    {
        use ExchangeError::NotSent;
        use mcbtodo_platform::local_transport::UnixSocketTransport;
        use std::{sync::atomic::AtomicBool, time::Instant};

        // A long home may exceed sockaddr_un even when the endpoint does
        // not exist. Distinguish that from an unusable live endpoint.
        use std::os::unix::fs::FileTypeExt;
        match socket.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if !meta.file_type().is_socket() => {
                return Err(NotSent(ProtocolError::Workspace(
                    "expected a local daemon socket".into(),
                )));
            }
            Err(e) => return Err(NotSent(e.into())),
            Ok(_) => {}
        }
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| NotSent(io::Error::from(io::ErrorKind::InvalidInput).into()))?;
        let mut stream =
            match crate::client::connect(&UnixSocketTransport, socket, deadline, &cancelled) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(NotSent(e.into())),
                Ok(stream) => stream,
            };
        let credentials = access.wire(socket).map_err(NotSent)?;
        transact(&mut stream, Some(root), identity, credentials, command).map(Some)
    }
}

fn transact(
    stream: &mut (impl Read + Write),
    root: Option<&Path>,
    identity: Option<(Id, Id)>,
    credentials: Access,
    command: &Command,
) -> Result<Reply, ExchangeError> {
    use ExchangeError::{NotSent, Unknown};
    // write_parts encodes before sending. A transport failure during a
    // write or reply cannot prove whether a durable decision was made.
    send_call(stream, root, identity, credentials, command).map_err(|e| match e {
        ProtocolError::Io(_) => Unknown(e),
        other => NotSent(other),
    })?;
    let response = wire::read_parts(stream, LIMIT).map_err(Unknown)?;
    outcome::validate(command, identity, response)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::net::UnixListener};

    #[test]
    fn tls_requires_a_ticket_and_explicit_identity_even_for_a_local_peer() {
        let cursor = Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 0,
            digest: String::new(),
        };
        let identity = (cursor.root, cursor.epoch);
        let id = Id::new_v4();
        let file = tempfile::NamedTempFile::new().unwrap();
        let (ticket, verifier) = Access::issue(&cursor, id, cursor.root);
        fs::write(file.path(), ticket).unwrap();
        let access = Access::from_file(file.path(), "cli").unwrap();
        let exchange = |access: Access, pin, path: Option<&Path>| {
            let mut data = Vec::new();
            send_call(&mut data, path, pin, access, &Command::Whoami).unwrap();
            read_remote_authorized(&mut data.as_slice(), identity)
        };
        let (caller, _) = exchange(access.clone(), Some(identity), None).unwrap();
        assert_eq!(caller.session, Some((id, verifier)));
        for candidate in [Access::local("cli"), Access::local("cli").for_pipe("owner")] {
            assert!(matches!(exchange(candidate,Some(identity),None),
                Err(ProtocolError::WorkspaceFailure(e)) if e.code==FailureCode::Authentication));
        }
        for pin in [
            None,
            Some((cursor.root, Id::new_v4())),
            Some((Id::new_v4(), cursor.epoch)),
        ] {
            assert!(matches!(exchange(access.clone(),pin,None),
                Err(ProtocolError::WorkspaceFailure(e)) if e.code==FailureCode::RootChanged));
        }
        assert!(
            matches!(exchange(access,Some(identity),Some(Path::new("/"))),
            Err(ProtocolError::WorkspaceFailure(e)) if e.code==FailureCode::RootChanged)
        );
    }

    #[test]
    fn public_failures_keep_decisions_and_request_ids_without_host_diagnostics() {
        let request_id = Some(Id::new_v4());
        for failure in [
            Failure::rejected(FailureCode::PermissionDenied, request_id, "private detail"),
            Failure::unknown(FailureCode::Unavailable, request_id, "private detail"),
        ] {
            let before = serde_json::to_value(&failure).unwrap();
            let after = serde_json::to_value(failure.redacted()).unwrap();
            assert_ne!(before["detail"], after["detail"]);
            for key in ["code", "decision", "request_id"] {
                assert_eq!(before[key], after[key]);
            }
        }
    }

    #[test]
    fn only_a_missing_or_abandoned_socket_permits_offline_execution() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let probe = |socket: &Path| request_if_running(socket, root, &Command::Head);
        assert_eq!(probe(&root.join("a".repeat(150))).unwrap(), None);
        let socket = root.join("daemon.sock");
        fs::write(&socket, b"").unwrap();
        assert!(probe(&socket).is_err());
        fs::remove_file(&socket).unwrap();
        drop(UnixListener::bind(&socket).unwrap());
        assert_eq!(probe(&socket).unwrap(), None);
    }

    #[test]
    fn live_daemon_without_workspace_credential_never_receives_a_request() {
        let home = tempfile::tempdir().unwrap();
        let socket = home.path().join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let err =
            request_if_running_as(&socket, home.path(), &Access::local("cli"), &Command::Head)
                .unwrap_err();
        assert!(matches!(err, ProtocolError::MissingDaemonCredential));
        assert!(err.to_string().contains("mcbtodo-daemon"));
        let (mut peer, _) = listener.accept().unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        assert!(!socket.with_extension("owner").exists());
    }

    #[test]
    fn lost_or_unrelated_management_replies_keep_the_original_request_key() {
        use mcbtodo_domain::workspace::service::Management;
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let socket = home.path().join("daemon.sock");
        let owner = socket.with_extension("owner");
        fs::write(&owner, b"key").unwrap();
        fs::set_permissions(&owner, fs::Permissions::from_mode(0o600)).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        let base = Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 0,
            digest: String::new(),
        };
        let request_id = Id::new_v4();
        let command = Command::Scoped {
            scope: base.root,
            operation: Box::new(Command::Manage {
                request_id,
                base: base.clone(),
                edit: Management::RenameScope {
                    id: base.root,
                    name: "New".into(),
                },
            }),
        };
        for mismatch in [false, true] {
            std::thread::scope(|s| {
                let sent = s.spawn(|| {
                    request_if_running_as(&socket, home.path(), &Access::local("shell"), &command)
                });
                let (mut peer, _) = listener.accept().unwrap();
                let _: Call<Command> = wire::read_parts(&mut peer, LIMIT).unwrap();
                if mismatch {
                    write_result(&mut peer, Ok(Reply::Head(base.clone()))).unwrap();
                }
                drop(peer);
                assert!(
                    matches!(sent.join().unwrap(), Err(ProtocolError::OutcomeUnknown(msg))
                    if msg.contains(&request_id.to_string()))
                );
            });
        }
    }

    #[test]
    fn bounded_frames_fail_before_dispatch_or_partial_output() {
        let mut bytes = vec![];
        let body = "x".repeat(wire::MAX_FRAME_BYTES as usize);
        assert!(matches!(
            wire::write_parts(&mut bytes, &body, body.len()),
            Err(ProtocolError::FrameSize(_))
        ));
        assert!(bytes.is_empty());
        wire::write_parts(&mut bytes, &body, LIMIT).unwrap();
        assert!(matches!(
            wire::read_parts::<String>(&mut bytes.as_slice(), body.len()),
            Err(ProtocolError::FrameSize(_))
        ));
        bytes.pop();
        assert!(matches!(
            wire::read_parts::<String>(&mut bytes.as_slice(),LIMIT),
            Err(ProtocolError::Io(e)) if e.kind()==io::ErrorKind::UnexpectedEof
        ));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod typed_tests;
