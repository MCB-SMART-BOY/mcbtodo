//! Start services only for an interactive owner opening the workbench.
//! Queries, delegated clients and ambiguous write outcomes never start one.
use super::*;
#[cfg(not(target_os = "android"))]
use crate::host::installed;
use crate::host::workspace_id;
#[cfg(target_os = "linux")]
use mcbtodo_platform::{
    service::{ATTACHED_LOCK_BUSY, start_managed},
    workspace::SetupFailure,
};
use mcbtodo_protocol::ProtocolError;
use std::io;
#[cfg(target_os = "linux")]
use std::{
    fs::{File, TryLockError},
    os::unix::fs::MetadataExt,
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(any(target_os = "macos", target_os = "android", windows))]
pub(super) use mcbtodo_protocol::workspace::Attached as SessionService;

#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub(super) struct SessionService {
    lease: Option<File>,
    child: Option<Child>,
}

#[cfg(target_os = "linux")]
impl SessionService {
    // The server publishes a fresh private owner file before binding the
    // socket. A shared flock holds this exact generation open after the
    // launching process closes its control pipe. No PID or persistent
    // client count needs cleanup after a crash.
    fn connect(
        paths: &WorkspacePaths,
        connect: &impl Fn() -> Result<Desk>,
    ) -> Result<(Desk, File)> {
        use mcbtodo_platform::private_file::read_private_file;
        let path = paths.socket_path().with_extension("owner");
        let claim = |file: &File| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                match file.try_lock_shared() {
                    Ok(()) => return Ok(()),
                    // Last-owner shutdown may be removing the listener.
                    Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => return Err(e).context("claiming the interactive service"),
                }
            }
        };
        let current = |file: &File| -> Result<bool> {
            let opened = file.metadata()?;
            let named = path.symlink_metadata()?;
            Ok(opened.nlink() == 1 && opened.dev() == named.dev() && opened.ino() == named.ino())
        };
        let lease = read_private_file(&path);
        if let Ok(file) = &lease {
            claim(file)?;
        }
        // Only a real connection attempt may establish that the service
        // is absent. A missing or stale credential alone cannot do that.
        let mut desk = connect()?;
        if let Ok(file) = lease
            && current(&file)?
        {
            return Ok((desk, file));
        }
        // A concurrent launcher published the credential during the open.
        // Recheck the original bound, read-only view under the new lease.
        let file = read_private_file(&path)?;
        claim(&file)?;
        desk.refresh()?;
        ensure!(current(&file)?, "工作区服务已变化，请重新打开");
        Ok((desk, file))
    }
}

#[cfg(target_os = "linux")]
impl Drop for SessionService {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        drop(child.stdin.take());
        drop(self.lease.take());
        // Preserve synchronous cleanup for a lone window. Never block a
        // closing window on a sibling process that can stay open all day.
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = thread::Builder::new()
            .name("mcbtodo-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

/// One reviewed TLS ticket. A later file replacement cannot change a live
/// window's route, identity or trust anchor. Never serialize its contents.
#[derive(Clone)]
pub struct RemoteLogin {
    pub(super) access: Access,
    #[cfg(target_os = "linux")]
    ticket: PathBuf,
}

impl RemoteLogin {
    /// Select an explicit remote credential without changing process-wide
    /// settings. Local credentials and owner cookies cannot select a server.
    pub fn from_file(path: &std::path::Path) -> Result<Self> {
        Self::read(path)?.context("请选择远程会话文件。本地成员文件仅能在本地工作区使用。")
    }

    /// Inspect MCB_SESSION before any default workspace discovery. An
    /// unreadable credential is a hard failure, never an owner fallback.
    pub fn from_env() -> Result<Option<Self>> {
        match std::env::var_os("MCB_SESSION") {
            Some(path) => Self::read(std::path::Path::new(&path)),
            None => Ok(None),
        }
    }

    fn read(path: &std::path::Path) -> Result<Option<Self>> {
        let ticket = std::path::absolute(path)?;
        let access = Access::from_file(&ticket, Frontend::Desktop.input())
            .map_err(|_| anyhow::anyhow!("无法读取成员会话，请核对文件格式及私有权限。"))?;
        Ok(access.is_remote().then_some(Self {
            access,
            #[cfg(target_os = "linux")]
            ticket,
        }))
    }

    /// Public identifier for matching the login with a reviewed session.
    pub fn session_id(&self) -> Option<Id> {
        self.access.session_id()
    }

    /// Server, workspace, epoch and home scope declared by the file. The
    /// peer is authenticated only when opening the calendar.
    pub fn destination(&self) -> (std::net::SocketAddr, Id, Id, Id) {
        let (address, root, epoch) = self.access.remote_target().expect("remote login");
        (
            address,
            root,
            epoch,
            self.access.scope().expect("remote scope"),
        )
    }
}

impl Desk {
    /// Read a calendar over the ticket's authenticated channel. Never
    /// discover, initialize, start, upgrade or select a local workspace.
    pub fn calendar_remote(
        paths: &WorkspacePaths,
        login: &RemoteLogin,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        let (_, root, epoch, home) = login.destination();
        let access = login.access.clone();
        let frontend = Frontend::Desktop;
        let connection = crate::Client::open_workbench(
            std::path::Path::new(""),
            std::path::Path::new(""),
            &access,
            frontend.input(),
        )?;
        let identity = &connection.1;
        ensure!(
            identity.session.is_some()
                && (identity.cursor.root, identity.cursor.epoch, identity.scope)
                    == (root, epoch, home),
            crate::ClientError::ContextMismatch
        );
        let desk = Self::load_projection(paths, zone, date, scope, frontend, access, connection)?;
        #[cfg(target_os = "linux")]
        let desk = {
            let mut desk = desk;
            desk.login.ticket = Some(login.ticket.clone());
            desk
        };
        Ok(desk)
    }
}

fn absent(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::Io(e)) if e.kind() == io::ErrorKind::NotConnected)
}

impl Desk {
    /// Reattach only after an explicit request. Reuse the original cursor,
    /// scope and credential so reconnection never changes the caller or
    /// silently accepts a restored generation. Never replay a write.
    pub fn reconnect(&mut self) -> Result<bool> {
        match self.refresh() {
            Err(e) if absent(&e) && !self.access.is_remote() && self.access.scope().is_none() => {}
            other => return other,
        }
        let paths = self.paths.as_ref().context("no interactive workspace")?;
        ensure!(
            workspace_id(&self.root)? == self.view.cursor.root,
            "工作区已被替换，请重新打开"
        );
        let desk = Self::connect_interactive(
            paths,
            self.root.clone(),
            self.zone,
            self.date,
            Some(self.scope),
            self.frontend,
        )?;
        ensure!(
            desk.view.cursor.root == self.view.cursor.root
                && desk.view.cursor.epoch == self.view.cursor.epoch
                && desk.user_id() == self.user_id()
                && desk.session_id() == self.session_id()
                && desk.scope == self.scope,
            "工作区或用户已变化，请重新打开"
        );
        if desk.service.is_some() {
            self.service = desk.service;
        }
        self.refresh()
    }

    pub fn interactive(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        Self::connect_interactive(paths, root, zone, date, scope, Frontend::Shell)
    }

    /// Desktop projection with calendar data and device-local receipt recovery.
    pub fn calendar(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        Self::connect_interactive(paths, root, zone, date, scope, Frontend::Desktop)
    }

    pub(super) fn connect_interactive(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
        frontend: Frontend,
    ) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        let target = Target::resolve(paths, Some(&root))?;
        let connect = || Self::open_projection(paths, target.clone(), zone, date, scope, frontend);
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        {
            // Every owner window needs its own handle, including when a
            // sibling window already holds the attached process. Delegated
            // sessions must never launch a service with owner privileges.
            if std::env::var_os("MCB_SESSION").is_some() {
                return connect();
            }
            #[cfg(target_os = "android")]
            let service = SessionService::existing(&paths.socket_path(), &root)?;
            #[cfg(not(target_os = "android"))]
            let core = installed()?;
            #[cfg(not(target_os = "android"))]
            let service = SessionService::start(
                &paths.socket_path(),
                &root,
                &mut core.workspace_command(paths),
            )?;
            let mut desk = connect()?;
            #[cfg(target_os = "android")]
            ensure!(
                workspace_id(&root)? == desk.view.cursor.root,
                crate::ClientError::RootChanged
            );
            desk.service = Some(Arc::new(service));
            Ok(desk)
        }
        #[cfg(target_os = "linux")]
        Self::connect_linux(paths, &root, connect)
    }

    #[cfg(target_os = "linux")]
    fn connect_linux(
        paths: &WorkspacePaths,
        root: &std::path::Path,
        connect: impl Fn() -> Result<Self>,
    ) -> Result<Self> {
        if std::env::var_os("MCB_SESSION").is_some() {
            return connect();
        }
        let open = |child: &mut Option<SessionService>| -> Result<Self> {
            let (mut desk, file) = SessionService::connect(paths, &connect)?;
            let mut service = child.take().unwrap_or_default();
            service.lease = Some(file);
            desk.service = Some(Arc::new(service));
            Ok(desk)
        };
        match open(&mut None) {
            Err(e) if absent(&e) => {}
            result => return result,
        }
        let core = installed()?;
        let mut log = tempfile::tempfile()?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let launch;
        let mut child = if start_managed(paths, root, core.path())? {
            None
        } else {
            // Serialize only cold starts on this device endpoint. A second
            // child waiting for the daemon lock could otherwise bind after
            // the first owner and all of its clients have already exited.
            paths.prepare_state()?;
            launch = mcbtodo_platform::private_file::open_private_file(
                &paths.state_dir().join("interactive-start.lock"),
            )?;
            loop {
                match launch.try_lock() {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => return Err(e).context("waiting for another workbench to start"),
                }
            }
            match open(&mut None) {
                Err(e) if absent(&e) => {}
                result => return result,
            }
            Some(SessionService {
                lease: None,
                child: Some(
                    core.workspace_command(paths)
                        .args(["serve", "--vault"])
                        .arg(root)
                        .arg("--attached")
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .stderr(log.try_clone()?)
                        .spawn()
                        .with_context(|| format!("starting {} serve", core.path().display()))?,
                ),
            })
        };
        loop {
            if let Some(process) = child.as_mut().and_then(|s| s.child.as_mut())
                && let Some(status) = process.try_wait()?
            {
                // Only a confirmed lock contender may wait for another owner.
                // Keep the original deadline and never start a second child.
                if status.code() != Some(ATTACHED_LOCK_BUSY) {
                    use std::io::{Read, Seek};
                    if SetupFailure::from_status(status) == Some(SetupFailure::OwnerBusy) {
                        bail!(SetupFailure::OwnerBusy);
                    }
                    let mut reason = String::new();
                    log.rewind()?;
                    let _ = log.take(4096).read_to_string(&mut reason);
                    bail!("后台服务退出 ({status})。{}", reason.trim());
                }
                child = None;
            }
            match open(&mut child) {
                Ok(desk) => return Ok(desk),
                Err(e) if absent(&e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(60))
                }
                Err(e) => return Err(e).context("工作区连接失败，请运行 mcbtodo doctor 检查"),
            }
        }
    }
}
