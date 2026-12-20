//! Start services only for an interactive owner opening the workbench.
//! Queries, delegated clients and ambiguous write outcomes never start one.
use super::*;
use crate::host::{installed, workspace_id};
#[cfg(target_os = "linux")]
use mcbtodo_platform::{
    service::{ATTACHED_LOCK_BUSY, start_managed},
    workspace::SetupFailure,
};
use mcbtodo_protocol::ProtocolError;
use std::io;
#[cfg(target_os = "linux")]
use std::{
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(any(target_os = "macos", windows))]
pub(super) use mcbtodo_protocol::workspace::Attached as SessionService;

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct SessionService(Child);

#[cfg(target_os = "linux")]
impl Drop for SessionService {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.wait();
        }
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
            Err(e) if absent(&e) && self.access.scope().is_none() => {}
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

    fn connect_interactive(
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
        let connect = || Self::open_projection(paths, root.clone(), zone, date, scope, frontend);
        #[cfg(any(target_os = "macos", windows))]
        {
            // Every owner window needs its own handle, including when a
            // sibling window already holds the attached process. Delegated
            // sessions must never launch a service with owner privileges.
            if std::env::var_os("MCB_SESSION").is_some() {
                return connect();
            }
            let core = installed()?;
            let service = SessionService::start(
                &paths.socket_path(),
                &root,
                &mut core.workspace_command(paths),
            )?;
            let mut desk = connect()?;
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
        match connect() {
            Err(e) if absent(&e) && std::env::var_os("MCB_SESSION").is_none() => {}
            result => return result,
        }
        let core = installed()?;
        let mut log = tempfile::tempfile()?;
        let mut child = if start_managed(paths, root, core.path())? {
            None
        } else {
            Some(SessionService(
                core.workspace_command(paths)
                    .args(["serve", "--vault"])
                    .arg(root)
                    .arg("--attached")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(log.try_clone()?)
                    .spawn()
                    .with_context(|| format!("starting {} serve", core.path().display()))?,
            ))
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(service) = &mut child
                && let Some(status) = service.0.try_wait()?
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
            match connect() {
                Ok(mut desk) => {
                    desk.service = child.map(Arc::new);
                    return Ok(desk);
                }
                Err(e) if absent(&e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(60))
                }
                Err(e) => return Err(e).context("工作区连接失败，请运行 mcbtodo doctor 检查"),
            }
        }
    }
}
