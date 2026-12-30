//! Idle Codex processes only. Taking ownership of both pipes prevents competing
//! readers. Running's existing Drop still reaps the group on every failure.
use super::{Adapter, AgentAccess, Desk, Id, Message, Profile, launch::Running};
use anyhow::{Result, ensure};
use mcbtodo_agent_codex::app_server::Session;
use std::{
    io::{ErrorKind, Read},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

// Never hold a Desk, user message, SDK login or profile alive for an idle process.
pub(super) struct Lease {
    owner: Weak<Mutex<Option<Message>>>,
    profile: Weak<Profile>,
    key: Id,
    watches: Vec<(PathBuf, Option<Stamp>)>,
}

#[derive(PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64);

fn stamp(path: &Path) -> std::io::Result<Option<Stamp>> {
    match path.metadata() {
        Ok(m) => Ok(Some(Stamp(
            m.dev(),
            m.ino(),
            if m.is_dir() { 0 } else { m.ctime() },
            if m.is_dir() { 0 } else { m.ctime_nsec() },
        ))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Lease {
    pub(super) fn capture(
        desk: &Desk,
        adapter: &Adapter,
        access: AgentAccess,
        thread_key: Id,
    ) -> Result<Option<Self>> {
        let Some(paths) = desk.paths.as_ref() else {
            return Ok(None);
        };
        let c = &desk.view.cursor;
        let user = desk.user_id();
        let mut files = vec![paths.state_dir().join(format!(
            "agent-access-{}-{}-{}-{}.json",
            c.root, c.epoch, user, desk.scope
        ))];
        let namespace = if let Some(project) = desk.agent_project() {
            files.extend([project.program().into(), project.path().into()]);
            project.selection
        } else {
            let catalogue = Id::new_v5(&c.root, &serde_json::to_vec(&(c.epoch, user))?);
            files.extend([
                adapter.profile.executable()?,
                adapter.profile.program.clone(),
                paths.config_path().with_file_name(super::super::FILE),
                paths
                    .config_path()
                    .with_file_name(format!("model-services-{catalogue}.json")),
                paths
                    .state_dir()
                    .join(format!("services-{catalogue}-codex.json")),
            ]);
            thread_key
        };
        let key = Id::new_v5(
            &namespace,
            &serde_json::to_vec(&(
                c.root,
                c.epoch,
                user,
                desk.session_id(),
                desk.scope,
                access.revision,
                access.send,
                access.focus,
                access.draft,
                access.tools,
            ))?,
        );
        let mut watches = Vec::new();
        for path in files {
            let Ok(current) = stamp(&path) else {
                return Ok(None);
            };
            watches.push((path, current));
        }
        Ok(Some(Self {
            owner: Arc::downgrade(&desk.stream),
            profile: Arc::downgrade(&adapter.profile),
            key,
            watches,
        }))
    }

    fn matches(&self, other: &Self) -> bool {
        self.owner.ptr_eq(&other.owner)
            && self.profile.ptr_eq(&other.profile)
            && self.key == other.key
            && self.watches == other.watches
    }
    pub(super) fn live(&self) -> bool {
        self.owner.strong_count() > 0
            && self.profile.strong_count() > 0
            && self
                .watches
                .iter()
                .all(|(path, old)| stamp(path).is_ok_and(|current| current == *old))
    }
}

// bwrap --die-with-parent follows the spawning Linux thread. Retain it
// across foreground worker exits, but only for the lifetime of Running.
pub(super) struct Server {
    pub(super) process: Running,
    _parent: Option<std::sync::mpsc::Sender<()>>,
}

impl From<Running> for Server {
    fn from(process: Running) -> Self {
        Self {
            process,
            _parent: None,
        }
    }
}

impl Server {
    pub(super) fn local(
        base: PathBuf,
        adapter: Adapter,
        selection: &super::existing::Selection,
        tools: bool,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        use std::sync::mpsc::{channel, sync_channel};
        ensure!(
            selection.auth.is_none() && selection.label.is_empty(),
            "不能复用临时凭据"
        );
        let selected = super::existing::Selection::local(&selection.endpoint, &selection.model);
        let (hold, release) = channel::<()>();
        let (ready, prepared) = sync_channel(0);
        let (allow, permission) = sync_channel(0);
        let (tx, rx) = sync_channel(0);
        std::thread::Builder::new()
            .name("codex-parent".into())
            .spawn(move || {
                let launched = super::launch::start(
                    &base,
                    &adapter,
                    Some(&selected),
                    tools,
                    None,
                    None,
                    || {
                        ready.send(())?;
                        permission.recv()?;
                        Ok(())
                    },
                );
                drop(adapter);
                drop(ready);
                if tx.send(launched).is_ok() {
                    let _ = release.recv();
                }
            })?;
        if prepared.recv().is_ok() {
            check()?;
            allow.send(())?;
        }
        Ok(Self {
            process: rx.recv()??,
            _parent: Some(hold),
        })
    }
}

struct Idle {
    lease: Lease,
    since: Instant,
    server: Server,
    connection: Session,
    buffer: Vec<u8>,
}

struct Registry {
    running: bool,
    idle: Vec<Idle>,
}
static PARKED: Mutex<Registry> = Mutex::new(Registry {
    running: false,
    idle: Vec::new(),
});
const TTL: Duration = Duration::from_secs(300);

impl Idle {
    fn alive(&self) -> bool {
        self.lease.live() && self.since.elapsed() < TTL
    }

    // Inspect the nonblocking pipe before dispatch, without wait/try_wait:
    // Running must keep the group leader unreaped until its group is stopped.
    fn drain(&mut self) -> Result<()> {
        let output = self
            .server
            .process
            .child
            .stdout
            .as_mut()
            .expect("parked stdout");
        drain_frames(output, &mut self.connection, &mut self.buffer)
    }
}

fn drain_frames(
    output: &mut impl Read,
    connection: &mut Session,
    buffer: &mut Vec<u8>,
) -> Result<()> {
    let mut chunk = [0; 16384];
    let mut frames = 0;
    for _ in 0..128 {
        let mut consumed = 0;
        for line in buffer.split_inclusive(|b| *b == b'\n') {
            ensure!(line.len() <= 2 * 1024 * 1024, "Codex 空闲消息过大");
            if !line.ends_with(b"\n") {
                break;
            }
            frames += 1;
            ensure!(frames <= 1024, "Codex 空闲消息过多");
            let frame: serde_json::Value = serde_json::from_slice(line)?;
            if !connection.discard_late_probe(&frame) {
                connection.observe_notification(&frame)?;
                ensure!(
                    frame["method"] != "turn/started",
                    "Codex 空闲连接出现意外轮次"
                );
            }
            consumed += line.len();
        }
        buffer.drain(..consumed);
        match output.read(&mut chunk) {
            Ok(0) => anyhow::bail!("Codex 连接已关闭"),
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("Codex 空闲消息过多")
}

pub(super) fn take(lease: &Lease) -> Option<(Server, Session, Vec<u8>)> {
    let mut registry = PARKED.lock().ok()?;
    let list = &mut registry.idle;
    let i = list.iter().position(|v| v.lease.matches(lease))?;
    let mut idle = list.swap_remove(i);
    drop(registry);
    if !idle.alive() {
        return None;
    }
    idle.drain().ok()?;
    // Never release a prompt with a partially received idle callback.
    if !idle.buffer.is_empty() {
        return None;
    }
    Some((idle.server, idle.connection, idle.buffer))
}

pub(super) fn put(lease: Lease, process: Server, connection: Session, buffer: Vec<u8>) {
    if !connection.reusable() || !lease.live() {
        return;
    }
    let Ok(mut registry) = PARKED.lock() else {
        return;
    };
    if registry.idle.len() >= 8 || registry.idle.iter().any(|v| v.lease.matches(&lease)) {
        return;
    }
    if !registry.running {
        if std::thread::Builder::new()
            .name("codex-idle".into())
            .spawn(reap)
            .is_err()
        {
            return;
        }
        registry.running = true;
    }
    registry.idle.push(Idle {
        lease,
        since: Instant::now(),
        server: process,
        connection,
        buffer,
    });
}

fn reap() {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Ok(mut registry) = PARKED.lock() else {
            return;
        };
        registry.idle.retain_mut(|v| v.alive() && v.drain().is_ok());
        if registry.idle.is_empty() {
            registry.running = false;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_lease_expires_with_the_window_or_reviewed_profile() {
        let window = Arc::new(Mutex::new(None));
        let other = Arc::new(Mutex::new(None));
        let profile = Arc::new(
            serde_json::from_value::<Profile>(serde_json::json!({"program":"/synthetic/codex"}))
                .unwrap(),
        );
        let make = |owner: &Arc<_>, profile: &Arc<_>, key| Lease {
            owner: Arc::downgrade(owner),
            profile: Arc::downgrade(profile),
            key,
            watches: vec![],
        };
        let key = Id::new_v4();
        let lease = make(&window, &profile, key);
        assert!(lease.live());
        assert!(lease.matches(&make(&window, &profile, key)));
        assert!(!lease.matches(&make(&other, &profile, key)));
        assert!(!lease.matches(&make(&window, &profile, Id::new_v4())));
        assert!(!lease.matches(&make(&window, &Arc::new((*profile).clone()), key)));
        let second = make(&other, &profile, key);
        drop(window);
        assert!(!lease.live());
        assert!(second.live());
        drop(profile);
        assert!(!second.live());
    }

    #[test]
    fn idle_pipe_keeps_partial_frames_and_rejects_unowned_approvals_and_eof() -> Result<()> {
        struct Empty;
        impl Read for Empty {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(ErrorKind::WouldBlock.into())
            }
        }
        let mut connection = Session::default();
        let mut buffer = b"{\"method\":\"thread/closed\"}\n{\"id\":".to_vec();
        drain_frames(&mut Empty, &mut connection, &mut buffer)?;
        assert_eq!(buffer, b"{\"id\":");
        buffer.extend_from_slice(b"1,\"method\":\"item/tool/call\"}\n");
        assert!(drain_frames(&mut Empty, &mut connection, &mut buffer).is_err());
        assert!(drain_frames(&mut std::io::empty(), &mut connection, &mut Vec::new()).is_err());
        assert!(
            drain_frames(
                &mut Empty,
                &mut connection,
                &mut vec![b' '; 2 * 1024 * 1024 + 1]
            )
            .is_err()
        );
        Ok(())
    }
}
