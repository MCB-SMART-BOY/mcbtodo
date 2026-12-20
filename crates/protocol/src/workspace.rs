//! One root-bound exchange. Only an absent listener permits offline opening.
//! Apply uses the durable request identity when the client loses its reply.
mod access;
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
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    path::Path,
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
    let path = root
        .canonicalize()
        .map_err(|e| ProtocolError::Workspace(format!("resolving root: {e}")))?;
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
    let call = read_call(reader, root, identity)?;
    Ok((call.access.authenticate(key, identity)?, call.operation))
}
fn read_call(
    reader: &mut impl Read,
    root: &Path,
    identity: (Id, Id),
) -> Result<Call<Command>, ProtocolError> {
    let call: Call<Command> = wire::read_parts(reader, LIMIT)?;
    if call.root != root.as_os_str().as_encoded_bytes() {
        return Err(ProtocolError::Workspace(
            "daemon is serving a different root".into(),
        ));
    }
    if call.identity.is_some_and(|expected| expected != identity) {
        return Err(ProtocolError::Workspace(
            "workspace root or epoch changed. Reconnect explicitly".into(),
        ));
    }
    Ok(call)
}

pub fn write_result(
    writer: &mut impl Write,
    result: Result<Reply, String>,
) -> Result<(), ProtocolError> {
    match wire::write_parts(writer, &result, LIMIT) {
        Err(ProtocolError::FrameSize(_)) => {
            wire::write(writer, &Err::<Reply, _>("workspace reply exceeds 65 MiB"))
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
    exchange(socket, root, None, access, command)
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
    exchange(
        socket,
        root,
        base.map(|c| (c.root, c.epoch)),
        access,
        &command,
    )?
    .ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotConnected, "workspace daemon not running").into()
    })
}
fn exchange(
    socket: &Path,
    root: &Path,
    identity: Option<(Id, Id)>,
    access: &Access,
    command: &Command,
) -> Result<Option<Reply>, ProtocolError> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (socket, root, identity, access, command);
        Ok(None)
    }
    #[cfg(target_os = "linux")]
    {
        use mcbtodo_platform::local_transport::UnixSocketTransport;
        use std::{
            sync::atomic::AtomicBool,
            time::{Duration, Instant},
        };

        // A long home may exceed sockaddr_un even when the endpoint does
        // not exist. Distinguish that from an unusable live endpoint.
        use std::os::unix::fs::FileTypeExt;
        match socket.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if !meta.file_type().is_socket() => {
                return Err(ProtocolError::Workspace(
                    "expected a local daemon socket".into(),
                ));
            }
            other => {
                other?;
            }
        }
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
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
                other => other?,
            };
        let inner = match command {
            Command::Scoped { operation, .. } => operation.as_ref(),
            _ => command,
        };
        let expected = match inner {
            Command::Work(req) | Command::Apply(req) | Command::Daily { request: req, .. } => {
                Some((req.request_id, &req.base))
            }
            Command::Manage {
                request_id, base, ..
            } => Some((*request_id, base)),
            _ => None,
        };
        let unknown = |e: ProtocolError| match (expected, inner) {
            (Some((id, _)), _) => ProtocolError::OutcomeUnknown(format!(
                "{e}. Check receipt {id} or retry the identical request"
            )),
            (_, Command::Plan { request, .. })
                if !matches!(
                    request,
                    mcbtodo_domain::planning::PlanRequest::Show { .. }
                        | mcbtodo_domain::planning::PlanRequest::List
                        | mcbtodo_domain::planning::PlanRequest::Workbench { .. }
                ) =>
            {
                ProtocolError::OutcomeUnknown(format!(
                    "{e}. Check plan list and show before retrying"
                ))
            }
            (_, Command::Admin(_) | Command::AdminAt { .. }) => ProtocolError::OutcomeUnknown(
                format!("{e}. Inspect grants, users or audit before retrying"),
            ),
            _ => e,
        };
        write_call(&mut stream, root, identity, access.wire(socket)?, command).map_err(
            |e| match e {
                ProtocolError::Io(_) => unknown(e),
                other => other,
            },
        )?;
        let response: Result<Reply, String> =
            wire::read_parts(&mut stream, LIMIT).map_err(unknown)?;
        let reply = response.map_err(ProtocolError::Workspace)?;
        if let Command::Daily { request, .. } = inner
            && matches!(&reply, Reply::Review(r) if r.request_id == request.request_id && r.base == request.base)
        {
            return Ok(Some(reply));
        }
        if let Some((id, base)) = expected
            && !matches!(&reply, Reply::Receipt(r) if r.request_id == id
                && r.cursor.root == base.root && r.cursor.epoch == base.epoch)
        {
            return Err(unknown(ProtocolError::Workspace(
                "unexpected receipt".into(),
            )));
        }
        Ok(Some(reply))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::net::UnixListener};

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
