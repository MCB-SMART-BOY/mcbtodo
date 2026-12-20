//! Start services only for an interactive owner opening the workbench.
//! Queries, delegated clients and ambiguous write outcomes never start one.
use super::*;
use mcbtodo_protocol::ProtocolError;
use std::{
    io,
    process::{Child, Command as Process, Stdio},
    thread,
    time::{Duration, Instant},
};

const UNIT: &str = "mcbtodo-daemon.service";

pub(super) fn installed(name: &str) -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("MCB_RUNTIME_DIR") {
        let dir = PathBuf::from(dir);
        ensure!(dir.is_absolute(), "MCB_RUNTIME_DIR 需要指定绝对路径");
        let program = dir.join(name);
        ensure!(program.is_file(), "找不到配套程序 {}", program.display());
        return Ok(program);
    }
    Ok(std::env::current_exe()?.with_file_name(name))
}

#[derive(Debug)]
pub(super) struct SessionService(Child);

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

// Only delegate to a packaged unit with the matching executable and home.
// Never launch a stale Cargo unit or silently unmask an administrator's unit.
fn system_start(paths: &WorkspacePaths, root: &Path, daemon: &Path) -> Result<bool> {
    if daemon != Path::new("/usr/bin/mcbtodo-daemon")
        || location::resolve(paths, None).ok().as_deref() != Some(root)
        || std::env::var_os("XDG_RUNTIME_DIR").is_none()
    {
        return Ok(false);
    }
    let Some(out) = Process::new("/usr/bin/systemctl")
        .args([
            "--user",
            "show",
            "-p",
            "LoadState,FragmentPath,DropInPaths,ExecStart",
            UNIT,
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
    else {
        return Ok(false);
    };
    let state = String::from_utf8_lossy(&out.stdout);
    ensure!(
        !state.lines().any(|l| l == "LoadState=masked"),
        "mcbtodo-daemon.service is masked"
    );
    if !state
        .lines()
        .any(|l| l == "FragmentPath=/usr/lib/systemd/user/mcbtodo-daemon.service")
        || !state.lines().any(|l| l == "DropInPaths=")
        || !state.lines().any(|l| {
            l.starts_with(
                "ExecStart={ path=/usr/bin/mcbtodo-daemon ; argv[]=/usr/bin/mcbtodo-daemon ;",
            )
        })
    {
        return Ok(false);
    }
    let home = Process::new("/usr/bin/systemctl")
        .args(["--user", "show-environment"])
        .output()?;
    let expected = format!("HOME={}", paths.home_dir().display());
    if !home.status.success()
        || !String::from_utf8_lossy(&home.stdout)
            .lines()
            .any(|l| l == expected)
    {
        return Ok(false);
    }
    let out = Process::new("/usr/bin/systemctl")
        .args(["--user", "start", UNIT])
        .output()?;
    ensure!(
        out.status.success(),
        "启动用户服务失败，运行 mcb doctor 检查。{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(true)
}

impl Desk {
    /// Open another window on this projection. Unlike a background worker
    /// clone, it must never answer, cancel or replay the original window's work.
    /// Each window polls from its own cursor after the first copy-on-write.
    pub fn independent_view(&self) -> Self {
        let mut window = Self {
            service: self.service.clone(),
            paths: self.paths.clone(),
            socket: self.socket.clone(),
            root: self.root.clone(),
            access: self.access.clone(),
            user: self.user.clone(),
            rights: self.rights.clone(),
            agent_rules: self.agent_rules,
            scope: self.scope,
            scopes: self.scopes.clone(),
            calendar: self.calendar,
            zone: self.zone,
            date: self.date,
            view: Arc::clone(&self.view),
            focus: self.focus,
            plans: self.plans.clone(),
            plan: None,
            sessions: Default::default(),
            history: History::default(),
            drafting: false,
            confirm: false,
            reviewed: None,
            agent: None,
            messages: vec![],
            chats: Chats::default(),
            stream: Default::default(),
            turn: Default::default(),
        };
        // Polling keeps the new, unsaved tab selected while listing archived
        // conversations. Opening a window must not write to the archive.
        window.refresh_chats();
        window
    }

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
            mcbtodo_vault::workspace::workspace_id(&self.root)? == self.view.cursor.root,
            "工作区已被替换，请重新打开"
        );
        let desk = Self::connect_interactive(
            paths,
            self.root.clone(),
            self.zone,
            self.date,
            Some(self.scope),
            self.calendar,
        )?;
        ensure!(
            desk.view.cursor.epoch == self.view.cursor.epoch && desk.user_id() == self.user_id(),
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
        Self::connect_interactive(paths, root, zone, date, scope, false)
    }

    pub fn calendar(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        Self::connect_interactive(paths, root, zone, date, scope, true)
    }

    fn connect_interactive(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
        calendar: bool,
    ) -> Result<Self> {
        let connect = || Self::open_projection(paths, root.clone(), zone, date, scope, calendar);
        match connect() {
            Err(e) if absent(&e) && std::env::var_os("MCB_SESSION").is_none() => {}
            result => return result,
        }
        let daemon = installed("mcbtodo-daemon")?;
        ensure!(
            daemon.is_file(),
            "请将同一版 mcbtodo-daemon 安装到 {}",
            daemon.display()
        );
        let mut log = tempfile::tempfile()?;
        let mut child = if system_start(paths, &root, &daemon)? {
            None
        } else {
            Some(SessionService(
                Process::new(&daemon)
                    .arg("--vault")
                    .arg(&root)
                    .arg("--attached")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(log.try_clone()?)
                    .spawn()
                    .with_context(|| format!("starting {}", daemon.display()))?,
            ))
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(service) = &mut child
                && let Some(status) = service.0.try_wait()?
            {
                use std::io::{Read, Seek};
                let mut reason = String::new();
                log.rewind()?;
                let _ = log.take(4096).read_to_string(&mut reason);
                // A simultaneous launch can win the owner lock.
                return connect()
                    .with_context(|| format!("后台服务退出 ({status})。{}", reason.trim()));
            }
            match connect() {
                Ok(mut desk) => {
                    desk.service = child.map(Arc::new);
                    return Ok(desk);
                }
                Err(e) if absent(&e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(60))
                }
                Err(e) => return Err(e).context("工作区连接失败，请运行 mcb doctor 检查"),
            }
        }
    }
}
