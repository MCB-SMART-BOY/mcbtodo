//! A GUI wait thread cannot outlive its process. One independent waiter holds
//! the attached server per persistent member batch or per temporary login.
//! Only the latter owns a cleanup claim. Workers never receive the owner handle.
use super::*;
use mcbtodo_platform::{WorkspacePaths, private_file::read_private_file};
use std::{
    fs::{self, Metadata},
    io,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        process::CommandExt,
    },
};

pub(super) const REAPER: &str = "MCB_TEMPORARY_LOGIN_WAITER";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    root: PathBuf,
    vault: Id,
    epoch: Id,
    owner: Id,
    user: Id,
    scope: Id,
    session: Id,
}

fn current(pin: &Metadata, path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|named| {
        named.is_file()
            && named.nlink() == 1
            && pin.dev() == named.dev()
            && pin.ino() == named.ino()
    })
}

impl Claim {
    fn from_login(desk: &Desk, guard: &SessionGuard) -> Result<Self> {
        ensure!(desk.session_id() == Some(guard.id), "临时会话已变化");
        let owner = guard.owner.as_ref().context("缺少临时会话签发人")?;
        Ok(Self {
            root: desk.root.clone(),
            vault: owner.context.root.0,
            epoch: owner.context.epoch.0,
            owner: owner.context.user.0,
            user: desk.user_id(),
            scope: desk.scope,
            session: guard.id,
        })
    }

    fn close(&self, socket: &Path) -> Result<()> {
        let (sdk, identity) =
            crate::Client::open_workbench(socket, &self.root, &Access::local("sdk"), "sdk")?;
        ensure!(
            identity.cursor.root == self.vault
                && identity.cursor.epoch == self.epoch
                && identity.session.is_none()
                && identity.user.owner
                && identity.user.id == self.owner,
            "临时会话签发人已变化"
        );
        let mut admin = sdk
            .bound_session(Some(crate::ScopeId(self.scope)))?
            .workspace();
        if admin.sessions()?.iter().any(|s| {
            s.id == self.session && s.user == self.user && s.scope == self.scope && !s.closed
        }) {
            admin.close_session(self.session)?;
        }
        Ok(())
    }

    fn wait(
        self,
        paths: &WorkspacePaths,
        mut workers: impl io::Read,
        service: &Metadata,
        ticket: &Metadata,
    ) -> Result<()> {
        // Ignore any diagnostics sent to worker stderr. Only EOF matters.
        io::copy(&mut workers, &mut io::sink())?;
        let path = member_path(&paths.state_dir(), self.session, true);
        let socket = paths.socket_path();
        let original = || {
            current(ticket, &path)
                && Access::from_file(&path, "sdk").is_ok_and(|a| {
                    a.session_id() == Some(self.session) && a.scope() == Some(self.scope)
                })
        };
        if original() && current(service, &socket.with_extension("owner")) {
            let closed = self.close(&socket);
            if original() {
                fs::remove_file(path)?;
            }
            closed?;
        }
        Ok(())
    }
}

impl Desk {
    pub(in crate::desk) fn worker_lifetime(&self, flag: &str) -> Result<Option<io::PipeWriter>> {
        let mut command = Command::new("/proc/self/exe");
        command.arg(flag);
        self.member_lifetime(command)
    }

    fn member_lifetime(&self, command: Command) -> Result<Option<io::PipeWriter>> {
        if self.session_id().is_none() {
            return Ok(None);
        }
        let Some(guard) = self.login.temporary.as_ref() else {
            // A member from a login file cannot start the service. Pin it
            // before dispatch; the last worker in this batch releases it.
            return self.spawn_waiter(command, None).map(Some);
        };
        let mut workers = guard
            .workers
            .lock()
            .map_err(|_| anyhow::anyhow!("会话已中断"))?;
        if workers.is_none() {
            *workers = Some(self.spawn_waiter(command, Some(guard))?);
        }
        Ok(Some(workers.as_ref().context("缺少会话管道")?.try_clone()?))
    }

    fn spawn_waiter(
        &self,
        mut command: Command,
        guard: Option<&SessionGuard>,
    ) -> Result<io::PipeWriter> {
        let paths = self.paths.as_ref().context("缺少设备目录")?;
        let path = paths.socket_path().with_extension("owner");
        let service = read_private_file(&path)?;
        service.try_lock_shared()?;
        ensure!(
            current(&service.metadata()?, &path),
            "工作区服务已变化，请重新打开"
        );
        let claim = guard
            .map(|guard| Claim::from_login(self, guard))
            .transpose()?;
        let ticket = match guard {
            Some(guard) => Stdio::from(read_private_file(guard.path()?)?),
            None => Stdio::null(),
        };
        let (reader, writer) = io::pipe()?;
        // Read-only pins go to the waiter alone. The claim contains public
        // IDs, never ticket secrets. A null claim cannot close any login.
        let mut child = command
            .env_remove("MCB_SESSION")
            .env_remove(EXPECTED_LOGIN)
            .env(REAPER, serde_json::to_string(&claim)?)
            .stdin(reader)
            .stdout(service)
            .stderr(ticket)
            .process_group(0)
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(writer)
    }

    pub(in crate::desk) fn reap_member_login() -> Result<bool> {
        let Some(claim) = std::env::var_os(REAPER) else {
            return Ok(false);
        };
        ensure!(
            std::env::var_os("MCB_SESSION").is_none()
                && fs::metadata("/proc/self/fd/0")?.file_type().is_fifo(),
            "会话管道无效"
        );
        let claim: Option<Claim> = serde_json::from_slice(claim.as_encoded_bytes())?;
        if let Some(claim) = claim {
            claim.wait(
                &WorkspacePaths::discover()?,
                io::stdin().lock(),
                &fs::metadata("/proc/self/fd/1")?,
                &fs::metadata("/proc/self/fd/2")?,
            )?;
        } else {
            io::copy(&mut io::stdin().lock(), &mut io::sink())?;
        }
        Ok(true)
    }
}

#[cfg(test)]
pub(super) fn exercise_window_exit(mut desk: Desk) -> Result<()> {
    use std::{sync::mpsc, time::Duration};
    let paths = desk.paths.clone().unwrap();
    let mut guard = Arc::try_unwrap(desk.login.temporary.take().unwrap())
        .ok()
        .unwrap();
    let claim = Claim::from_login(&desk, &guard)?;
    // Simulate process exit without running either the SDK or TempPath drop.
    guard.owner.take();
    let path = guard.file.take().unwrap().keep()?;
    let service = read_private_file(&paths.socket_path().with_extension("owner"))?;
    service.try_lock_shared()?;
    let ticket = read_private_file(&path)?;
    let (reader, window) = io::pipe()?;
    let spawn = || -> Result<_> {
        Ok(Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(window.try_clone()?)
            .spawn()?)
    };
    let mut normal = spawn()?;
    let mut cancelled = spawn()?;
    let (tx, rx) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let result = claim.wait(
            &paths,
            reader,
            &service.metadata().unwrap(),
            &ticket.metadata().unwrap(),
        );
        tx.send(result).unwrap();
    });
    drop(window);
    drop(normal.stdin.take());
    assert!(normal.wait()?.success());
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(80)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(path.exists());
    cancelled.kill()?;
    cancelled.wait()?;
    rx.recv_timeout(Duration::from_secs(4))??;
    waiter.join().unwrap();
    assert!(!path.exists());
    Ok(())
}

#[test]
fn replacement_ticket_and_persistent_login_are_never_cleanup_targets() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let cursor = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 1,
        digest: String::new(),
    };
    let claim = Claim {
        root: paths.vault_root(),
        vault: cursor.root,
        epoch: cursor.epoch,
        scope: cursor.root,
        owner: Id::new_v4(),
        user: Id::new_v4(),
        session: Id::new_v4(),
    };
    let path = member_path(&paths.state_dir(), claim.session, true);
    let persistent = member_path(&paths.state_dir(), claim.session, false);
    let credential = Access::issue(&cursor, claim.session, claim.scope).0;
    paths.write_state_file(&path, &credential)?;
    let pin = read_private_file(&path)?;
    fs::rename(&path, &persistent)?;
    let next = Id::new_v4();
    paths.write_state_file(&path, &Access::issue(&cursor, next, claim.scope).0)?;
    let service = paths.socket_path().with_extension("owner");
    paths.write_state_file(&service, b"test")?;
    claim.wait(&paths, io::empty(), &service.metadata()?, &pin.metadata()?)?;
    assert_eq!(fs::read(persistent)?, credential);
    assert_eq!(Access::from_file(&path, "sdk")?.session_id(), Some(next));
    Ok(())
}

#[test]
fn persistent_member_keeps_only_the_service_until_the_batch_exits() -> Result<()> {
    use mcbtodo_domain::workspace::service::View;
    use std::{
        fs::TryLockError,
        time::{Duration, Instant},
    };

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let service = paths.socket_path().with_extension("owner");
    paths.write_state_file(&service, b"test")?;
    let cursor = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 1,
        digest: String::new(),
    };
    let id = Id::new_v4();
    let ticket = member_path(&paths.state_dir(), id, false);
    let credential = Access::issue(&cursor, id, cursor.root).0;
    paths.write_state_file(&ticket, &credential)?;
    let mut desk = Desk::from_view(
        paths.socket_path(),
        paths.vault_root(),
        chrono_tz::UTC,
        None,
        View {
            cursor,
            date: "2026-12-19".parse()?,
            timezone: "UTC".into(),
            rows: vec![],
        },
    );
    desk.paths = Some(paths.clone());
    assert!(desk.member_lifetime(Command::new("unused"))?.is_none());
    desk.access = Access::from_file(&ticket, "sdk")?;
    desk.login.ticket = Some(ticket.clone());

    // Stand in only for the frontend entry point. The actual waiter spawn
    // must pass a shared lock, no credential, and no capability to revoke.
    let ready = home.path().join("ready");
    let mut frontend = Command::new("sh");
    frontend
        .env("MCB_SESSION", &ticket)
        .arg("-c")
        .arg(
            r#"
        test -z "$MCB_SESSION" && test "$MCB_TEMPORARY_LOGIN_WAITER" = null &&
        test /proc/self/fd/2 -ef /dev/null && : > "$1" && exec cat
    "#,
        )
        .arg("waiter")
        .arg(&ready);

    let batch = desk.member_lifetime(frontend)?.unwrap();
    let first = batch.try_clone()?;
    let second = batch.try_clone()?;
    drop(batch);
    drop(desk);
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready.exists() {
        ensure!(Instant::now() < deadline, "服务保活进程没有启动");
        std::thread::sleep(Duration::from_millis(5));
    }
    let server = read_private_file(&service)?;
    drop(first);
    assert!(matches!(server.try_lock(), Err(TryLockError::WouldBlock)));
    drop(second);
    loop {
        match server.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.into()),
        }
    }
    assert_eq!(fs::read(ticket)?, credential);
    Ok(())
}
