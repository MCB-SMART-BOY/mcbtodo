//! One pinned root and Meros owner for both the local socket and optional TLS.
//! Each listener has its own I/O slots, so remote traffic cannot fill local slots.
mod tls;

use crate::endpoint::Endpoint;
use anyhow::{Context, Result};
use mcbtodo_application::workspace::{Workspace, serve};
use mcbtodo_domain::workspace::access::Caller;
use mcbtodo_domain::workspace::service::{Command, Reply};
use mcbtodo_platform::{WorkspacePaths, local_transport::UnixSocketConnection};
use mcbtodo_ports::transport::{LocalConnection, LocalPeer};
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Failure, FailureCode, read_authorized, request_id, secret, write_result},
};
use rustix::net::{Shutdown, shutdown};
use std::{
    io,
    net::TcpListener,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

// Bound memory for resource bodies and large snapshots. The kernel backlog
// absorbs short connection bursts, including parallel clients of one root.
const CLIENTS: usize = 4;
const TRANSFER: Duration = Duration::from_secs(10);

pub fn run(paths: &WorkspacePaths, root: &Path, options: &crate::Serve) -> Result<()> {
    let root = root.canonicalize().context("resolving workspace root")?;
    paths.prepare_state()?;
    let key = secret();
    let mut workspace = None;
    let mut remote = None;
    // The owner credential is atomically replaced at every bind. Its inode
    // identifies this resident, even after a crash and a restart of the same
    // root. Keep the shutdown lock until the listener and socket are gone.
    let mut lifetime = None;
    let endpoint = Endpoint::bind_after(
        &paths.state_dir(),
        &paths.socket_path(),
        &paths.daemon_lock_path(),
        || {
            workspace = Some(Workspace::open(&root)?);
            remote = tls::Listener::bind(options)?;
            let path = paths.socket_path().with_extension("owner");
            paths.write_state_file(&path, key.as_bytes())?;
            if options.attached {
                lifetime = Some(Arc::new(mcbtodo_platform::private_file::read_private_file(
                    &path,
                )?));
            }
            Ok(())
        },
    )?;
    let listener = &endpoint.listener;
    listener.set_nonblocking(false)?;
    let workspace = workspace.context("missing workspace owner")?;
    let identity = (workspace.head().root, workspace.head().epoch);
    let owner = serve(workspace, 64)?;
    // The pipe also closes if the launching UI crashes. Other local
    // interactive owners can still hold this generation open. Standalone
    // and systemd services never enter this shutdown path.
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(leases) = lifetime.clone() {
        let wake = listener.try_clone()?;
        let wake_remote = remote
            .as_ref()
            .map(|tls| tls.socket.try_clone())
            .transpose()?;
        let stopping = Arc::clone(&cancel);
        thread::Builder::new()
            .name("mcbtodo-session".into())
            .spawn(move || {
                let _ = std::io::copy(&mut io::stdin().lock(), &mut io::sink());
                loop {
                    match leases.lock() {
                        Ok(()) => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            eprintln!("mcbtodo serve: waiting for interactive clients: {e}");
                            break;
                        }
                    }
                }
                drop(Stop {
                    local: &wake,
                    remote: wake_remote.as_ref(),
                    cancel: &stopping,
                });
            })?;
    }
    let dispatch = |caller, command| -> Result<_> {
        let id = request_id(&command);
        // A lost owner's response must close the connection, never send a
        // false rejection. No replacement owner is started in this process.
        let (reply, uncertain) = owner
            .submit(move |resident| -> Result<_> {
                // A queued client must not start after an earlier commit
                // lost its decision, even before the I/O pool has stopped.
                anyhow::ensure!(!resident.uncertain(), "workspace requires recovery");
                let reply = resident.handle_as(caller, command);
                Ok((reply, resident.uncertain()))
            })?
            .wait()??;
        decision(reply, uncertain, id)
    };
    let run = serve_clients(
        listener,
        remote.as_ref(),
        &root,
        identity,
        &key,
        &cancel,
        dispatch,
    );
    owner.shutdown()?;
    run
}

// A failed owner stops all clients without returning a rejection frame.
// Only typed business checks are evidence of a definitive rejection.
fn decision(
    reply: Result<Reply>,
    uncertain: bool,
    id: Option<mcbtodo_domain::Id>,
) -> Result<Result<Reply, Failure>> {
    if uncertain {
        return Err(reply
            .err()
            .unwrap_or_else(|| anyhow::anyhow!("unknown commit outcome")));
    }
    Ok(reply.map_err(|e| match e.downcast_ref::<FailureCode>() {
        Some(&code) => Failure::rejected(code, id, e.to_string()),
        None => Failure::unknown(FailureCode::Unavailable, id, format!("{e:#}")),
    }))
}

fn serve_clients(
    listener: &UnixListener,
    remote: Option<&tls::Listener>,
    root: &Path,
    identity: (mcbtodo_domain::Id, mcbtodo_domain::Id),
    key: &str,
    cancel: &AtomicBool,
    dispatch: impl Fn(Caller, Command) -> Result<Result<Reply, Failure>> + Sync,
) -> Result<()> {
    let stop = || Stop {
        local: listener,
        remote: remote.map(|tls| &tls.socket),
        cancel,
    };
    thread::scope(|scope| -> Result<()> {
        let _startup = stop();
        let mut workers = Vec::new();
        for _ in 0..CLIENTS {
            let worker = thread::Builder::new().name("mcbtodo-ipc".into());
            workers.push(worker.spawn_scoped(scope, || {
                accept_clients(
                    stop(),
                    || listener.accept(),
                    |socket| local_exchange(socket, root, identity, key, &dispatch, cancel),
                )
            })?);
            if let Some(tls) = remote {
                let dispatch = &dispatch;
                let worker = thread::Builder::new().name("mcbtodo-tls".into());
                workers.push(worker.spawn_scoped(scope, move || {
                    accept_clients(
                        stop(),
                        || tls.socket.accept(),
                        |socket| tls.exchange(socket, identity, dispatch, cancel),
                    )
                })?);
            }
        }
        for worker in workers {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("workspace I/O thread panicked"))??;
        }
        Ok(())
    })
}

// One fatal owner or listener failure wakes every blocking accept, including
// when a sibling panics or the I/O pool cannot be fully started.
struct Stop<'a> {
    local: &'a UnixListener,
    remote: Option<&'a TcpListener>,
    cancel: &'a AtomicBool,
}
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = shutdown(self.local, Shutdown::Both);
        if let Some(remote) = self.remote {
            let _ = shutdown(remote, Shutdown::Both);
        }
    }
}

fn accept_clients<S, A>(
    stop: Stop<'_>,
    accept: impl Fn() -> io::Result<(S, A)>,
    exchange: impl Fn(S) -> Result<()>,
) -> Result<()> {
    while !stop.cancel.load(Ordering::Acquire) {
        let socket = match accept() {
            Ok((socket, _)) => socket,
            Err(_) if stop.cancel.load(Ordering::Acquire) => break,
            // Linux can surface a pending connection's network error in accept.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::NetworkDown
                        | io::ErrorKind::NetworkUnreachable
                        | io::ErrorKind::HostUnreachable
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e).context("accepting workspace connection"),
        };
        exchange(socket)?;
    }
    Ok(())
}

fn local_exchange(
    socket: UnixStream,
    root: &Path,
    identity: (mcbtodo_domain::Id, mcbtodo_domain::Id),
    key: &str,
    dispatch: &impl Fn(Caller, Command) -> Result<Result<Reply, Failure>>,
    cancel: &AtomicBool,
) -> Result<()> {
    let Ok(mut stream) =
        UnixSocketConnection::from_accepted(socket, Instant::now() + TRANSFER, cancel)
    else {
        return Ok(());
    };
    if stream.peer() != LocalPeer::SameUser {
        return Ok(());
    }
    let request = read_authorized(&mut stream, root, identity, key);
    respond(
        &mut stream,
        request,
        dispatch,
        UnixSocketConnection::set_deadline,
        std::convert::identity,
    )
}

fn respond<S: io::Write>(
    stream: &mut S,
    request: Result<(Caller, Command), ProtocolError>,
    dispatch: &impl Fn(Caller, Command) -> Result<Result<Reply, Failure>>,
    set_deadline: impl FnOnce(&mut S, Instant),
    map_failure: impl FnOnce(Failure) -> Failure,
) -> Result<()> {
    let result = match request {
        Ok((caller, command)) => dispatch(caller, command)?,
        Err(ProtocolError::Io(_)) => return Ok(()),
        Err(ProtocolError::UnsupportedVersion(_)) => {
            set_deadline(stream, Instant::now() + TRANSFER);
            let _ = mcbtodo_protocol::wire::reject_version(stream);
            return Ok(());
        }
        Err(error) => Err(Failure::admission(error)),
    };
    set_deadline(stream, Instant::now() + TRANSFER);
    if write_result(stream, result.map_err(map_failure)).is_err() {
        eprintln!("mcbtodo serve: could not send workspace result");
    }
    Ok(())
}

#[test]
fn uncertain_write_closes_the_whole_service_and_returns_no_rejection_frame() -> Result<()> {
    use mcbtodo_domain::{
        Id,
        workspace::{Action, Request},
    };
    use mcbtodo_protocol::workspace::request;

    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("root");
    let socket = tmp.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket)?;
    let tls = tls::Listener::for_handshake_tests()?;
    let key = secret();
    let file = tempfile::NamedTempFile::new_in(tmp.path())?;
    std::fs::write(file.path(), &key)?;
    file.persist(socket.with_extension("owner"))?;
    let ws = Workspace::create(&root, "Trial")?;
    let base = ws.head().clone();
    let request_id = Id::new_v4();
    let apply = Command::Apply(Request {
        base: base.clone(),
        request_id,
        actions: vec![Action::Add {
            id: Id::new_v4(),
            home: base.root,
            title: "Draft".into(),
            requires: vec![],
        }],
    });
    let owner = serve(ws, 64)?;
    // A stalled local frame and remote TLS handshake must both wake on owner failure.
    let _idle = UnixStream::connect(&socket)?;
    let _idle_tls = std::net::TcpStream::connect(tls.socket.local_addr()?)?;
    thread::scope(|scope| -> Result<()> {
        let client = scope.spawn(|| request(&socket, &root, apply.clone()));
        let failed = serve_clients(
            &listener,
            Some(&tls),
            &root,
            (base.root, base.epoch),
            &key,
            &AtomicBool::new(false),
            |_, command| {
                // Exercise the ambiguous side of a real durable decision, after
                // SQLite accepts it but before sending any acknowledgment.
                let reply = owner.execute(move |r| r.handle(command))?;
                decision(reply, true, Some(request_id))
            },
        );
        assert!(
            failed
                .unwrap_err()
                .to_string()
                .contains("unknown commit outcome")
        );
        assert!(
            matches!(client.join().unwrap(),Err(ProtocolError::OutcomeUnknown(msg)) if msg.contains(&request_id.to_string()))
        );
        Ok(())
    })?;
    owner.shutdown()?;
    let mut ws = Workspace::open(&root)?;
    let receipt = ws.receipt(request_id)?.unwrap();
    let Command::Apply(retry) = apply else {
        unreachable!()
    };
    assert_eq!(ws.submit(&retry)?, receipt);
    assert_eq!(ws.head().seq, 1);
    Ok(())
}
