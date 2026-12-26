//! The Android owner runs on a dedicated thread. Only encoded requests cross
//! threads. Neither a Java callback nor a second process owns the database.
use super::*;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread::{Builder, JoinHandle},
};

pub(super) struct Worker {
    closed: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Owner {
    pub(super) fn running(&self) -> io::Result<bool> {
        Ok(!self.worker.closed.load(Ordering::Acquire)
            && self
                .worker
                .thread
                .as_ref()
                .is_some_and(|thread| !thread.is_finished()))
    }

    pub(super) fn stop(&self) {
        // Never kill a thread during SQLite commit. Fail new admissions,
        // and let the current decision finish under the original owner lock.
        self.worker.closed.store(true, Ordering::Release);
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.sender.take();
        if !self.worker.closed.load(Ordering::Acquire)
            && let Some(thread) = self.worker.thread.take()
        {
            let _ = thread.join();
        }
    }
}

impl Attached {
    /// Borrow only a living owner installed by the Android host. The SDK
    /// cannot use a missing listener to create a writer or import a store.
    pub fn existing(socket: &Path, root: &Path) -> Result<Self, ProtocolError> {
        let target = endpoint(socket, root)?;
        let owner = OWNERS
            .lock()
            .map_err(|_| io::Error::other("workspace registry"))?
            .get(&target)
            .and_then(Weak::upgrade);
        if let Some(owner) = owner
            && owner.running()?
        {
            return Ok(Self { _owner: owner });
        }
        Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "Android workspace is not attached",
        )
        .into())
    }

    /// The factory runs once on the owner's thread, after registry lookup.
    /// A failed open never leaves a live endpoint or an empty projection.
    pub fn start_in_process<D>(
        socket: &Path,
        root: &Path,
        open: impl FnOnce(&Path) -> Result<((Id, Id), D), ProtocolError> + Send + 'static,
    ) -> Result<Self, ProtocolError>
    where
        D: FnMut(Caller, Command) -> Option<Result<Reply, (Option<FailureCode>, String)>>,
    {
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
        let (ready, hello) = mpsc::sync_channel(1);
        let root = endpoint.1.clone();
        let key = secret();
        let credential = key.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let stopped = closed.clone();
        let thread = Builder::new()
            .name("mcbtodo-workspace".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let (identity, mut dispatch) = match open(&root) {
                    Ok(owner) => owner,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                for request in queue {
                    if stopped.load(Ordering::Acquire) || Instant::now() >= request.deadline {
                        break;
                    }
                    let result =
                        execute(&root, identity, &credential, &request.frame, &mut dispatch);
                    let failed = result.is_err();
                    if failed {
                        stopped.store(true, Ordering::Release);
                    }
                    if request.result.send(result).is_err() || failed {
                        break;
                    }
                }
            })?;
        hello
            .recv_timeout(Duration::from_secs(20))
            .map_err(|e| io::Error::other(format!("waiting for workspace owner: {e}")))??;
        let owner = Arc::new(Owner {
            sender: Some(sender),
            worker: Worker {
                closed,
                thread: Some(thread),
            },
            key,
        });
        owners.insert(endpoint, Arc::downgrade(&owner));
        Ok(Self { _owner: owner })
    }
}

fn execute(
    root: &Path,
    identity: (Id, Id),
    key: &str,
    mut frame: &[u8],
    dispatch: &mut impl FnMut(Caller, Command) -> Option<Result<Reply, (Option<FailureCode>, String)>>,
) -> Result<Response, ProtocolError> {
    let response = match read_authorized(&mut frame, root, identity, key) {
        Ok((caller, command)) => {
            let id = request_id(&command);
            dispatch(caller, command)
                .ok_or_else(|| ProtocolError::OutcomeUnknown("workspace needs recovery".into()))?
                .map_err(|(code, detail)| match code {
                    Some(code) => Failure::rejected(code, id, detail),
                    None => Failure::unknown(FailureCode::Unavailable, id, detail),
                })
        }
        Err(ProtocolError::WorkspaceFailure(failure)) => Err(failure),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    write_result(&mut bytes, response)?;
    wire::read_parts(&mut bytes.as_slice(), LIMIT)
}
