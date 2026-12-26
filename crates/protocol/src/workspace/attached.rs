//! A private connection to the workspace owner. Desktop children use anonymous
//! pipes. Android keeps the same bounded, authenticated exchange in one process.
use super::*;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, SyncSender},
    },
    time::Instant,
};

#[cfg(not(target_os = "android"))]
use std::{
    io::{BufRead, BufReader},
    process::{Child, Stdio},
};

#[cfg(target_os = "android")]
mod android;

type Endpoint = (PathBuf, PathBuf);
type Response = Result<Reply, Failure>;
type Table = BTreeMap<Endpoint, Weak<Owner>>;
static OWNERS: Mutex<Table> = Mutex::new(BTreeMap::new());

struct Request {
    frame: Vec<u8>,
    deadline: Instant,
    result: SyncSender<Result<Response, ProtocolError>>,
}

struct Owner {
    sender: Option<SyncSender<Request>>,
    #[cfg(not(target_os = "android"))]
    child: Mutex<Child>,
    #[cfg(target_os = "android")]
    worker: android::Worker,
    key: String,
}

#[cfg(not(target_os = "android"))]
impl Owner {
    fn running(&self) -> io::Result<bool> {
        Ok(self
            .child
            .lock()
            .map_err(|_| io::Error::other("child lock"))?
            .try_wait()?
            .is_none())
    }

    fn stop(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for Owner {
    fn drop(&mut self) {
        // End of input stops the owner even if the entire desktop dies.
        self.sender.take();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && self.running().unwrap_or(false) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.stop();
    }
}

/// The last window releases the owner. Clones never acquire another writer.
#[derive(Clone)]
pub struct Attached {
    _owner: Arc<Owner>,
}

impl std::fmt::Debug for Attached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attached")
    }
}

fn endpoint(socket: &Path, root: &Path) -> io::Result<Endpoint> {
    Ok((socket.to_owned(), root.canonicalize()?))
}

#[cfg(not(target_os = "android"))]
impl Attached {
    pub fn start(
        socket: &Path,
        root: &Path,
        core: &mut std::process::Command,
    ) -> Result<Self, ProtocolError> {
        let endpoint = endpoint(socket, root)?;
        let mut owners = OWNERS
            .lock()
            .map_err(|_| io::Error::other("workspace registry"))?;
        owners.retain(|_, weak| weak.strong_count() > 0);
        if let Some(owner) = owners.get(&endpoint).and_then(Weak::upgrade)
            && owner.running()?
        {
            return Ok(Self { _owner: owner });
        }
        let (sender, queue) = mpsc::sync_channel::<Request>(8);
        let mut child = core
            .arg("--internal-workspace-owner")
            .arg(&endpoint.1)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut owner = Owner {
            sender: Some(sender),
            child: Mutex::new(child),
            key: String::new(),
        };
        let (ready, hello) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mcbtodo-workspace-pipe".into())
            .spawn(move || {
                let result = wire::read::<String>(&mut stdout);
                if ready.send(result).is_err() {
                    return;
                }
                for request in queue {
                    if Instant::now() >= request.deadline {
                        break;
                    }
                    let response =
                        match stdin.write_all(&request.frame).and_then(|()| stdin.flush()) {
                            Ok(()) => wire::read_parts(&mut stdout, LIMIT),
                            Err(e) => Err(e.into()),
                        };
                    let broken = response.is_err();
                    if request.result.send(response).is_err() || broken {
                        break;
                    }
                }
            })?;
        owner.key = hello.recv_timeout(Duration::from_secs(20)).map_err(|_| {
            io::Error::new(io::ErrorKind::TimedOut, "waiting for workspace owner")
        })??;
        if owner.key.len() != 64 || !owner.key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ProtocolError::Workspace("invalid owner handshake".into()));
        }
        let owner = Arc::new(owner);
        owners.insert(endpoint, Arc::downgrade(&owner));
        Ok(Self { _owner: owner })
    }
}

pub(super) fn exchange(
    socket: &Path,
    root: &Path,
    identity: Option<(Id, Id)>,
    access: &Access,
    command: &Command,
    timeout: Duration,
) -> Result<Option<Reply>, ExchangeError> {
    use ExchangeError::{NotSent, Unknown};
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| NotSent(io::Error::from(io::ErrorKind::InvalidInput).into()))?;
    let target = endpoint(socket, root).map_err(|e| NotSent(e.into()))?;
    let Some(owner) = OWNERS
        .lock()
        .map_err(|_| NotSent(io::Error::other("workspace registry").into()))?
        .get(&target)
        .and_then(Weak::upgrade)
    else {
        return Ok(None);
    };
    if !owner.running().map_err(|e| NotSent(e.into()))? {
        return Ok(None);
    }
    let mut frame = Vec::new();
    write_call(
        &mut frame,
        root,
        identity,
        access.for_pipe(&owner.key),
        command,
    )
    .map_err(NotSent)?;
    let (result, reply) = mpsc::sync_channel(1);
    owner
        .sender
        .as_ref()
        .expect("live owner")
        .try_send(Request {
            frame,
            deadline,
            result,
        })
        .map_err(|_| {
            NotSent(io::Error::new(io::ErrorKind::WouldBlock, "workspace unavailable").into())
        })?;
    match reply.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(response)) => outcome::validate(command, identity, response).map(Some),
        error => {
            // Never read a late frame as a response to the following request.
            owner.stop();
            Err(Unknown(match error {
                Ok(Err(e)) => e,
                _ => {
                    io::Error::new(io::ErrorKind::TimedOut, "workspace owner did not reply").into()
                }
            }))
        }
    }
}

/// Serve an already opened workspace over the inherited anonymous pipes.
/// Returning None stops admission immediately after an uncertain decision.
#[cfg(not(target_os = "android"))]
pub fn serve_attached(
    root: &Path,
    identity: (Id, Id),
    mut dispatch: impl FnMut(Caller, Command) -> Option<Result<Reply, (Option<FailureCode>, String)>>,
) -> Result<(), ProtocolError> {
    let key = secret();
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    wire::write(&mut out, &key)?;
    out.flush()?;
    while !input.fill_buf()?.is_empty() {
        let (caller, operation) = match read_authorized(&mut input, root, identity, &key) {
            Ok(pair) => pair,
            Err(ProtocolError::WorkspaceFailure(failure)) => {
                write_result(&mut out, Err(failure))?;
                continue;
            }
            Err(error) => return Err(error),
        };
        let id = request_id(&operation);
        let response = dispatch(caller, operation)
            .ok_or_else(|| ProtocolError::OutcomeUnknown("workspace needs recovery".into()))?
            .map_err(|(code, detail)| match code {
                Some(code) => Failure::rejected(code, id, detail),
                None => Failure::unknown(FailureCode::Unavailable, id, detail),
            });
        write_result(&mut out, response)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unattached_root_does_not_claim_owner_rights() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let reply = exchange(
            &root.join("socket"),
            root,
            None,
            &Access::local("sdk"),
            &Command::Head,
            Duration::from_secs(1),
        );
        assert!(matches!(reply, Ok(None)));
    }

    #[test]
    fn pipe_credential_requires_matching_key_root_and_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let key = secret();
        let identity = (Id::new_v4(), Id::new_v4());
        let mut frame = Vec::new();
        write_call(
            &mut frame,
            &root,
            Some(identity),
            Access::local("sdk").for_pipe(&key),
            &Command::Head,
        )
        .unwrap();
        let read = |root: &Path, expected, key: &str| {
            read_authorized(&mut frame.as_slice(), root, expected, key)
        };
        assert!(read(&root, identity, &key).is_ok());
        assert!(read(&root, identity, "other").is_err());
        assert!(read(&root.join("other"), identity, &key).is_err());
        assert!(read(&root, (identity.0, Id::new_v4()), &key).is_err());
    }
}
