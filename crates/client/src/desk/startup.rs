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

pub(super) fn installed() -> Result<PathBuf> {
    runtime_path(
        &std::env::current_exe()?,
        std::env::var_os("MCB_RUNTIME_DIR").map(PathBuf::from),
    )
}

fn runtime_path(executable: &Path, configured: Option<PathBuf>) -> Result<PathBuf> {
    let program = if let Some(dir) = configured {
        ensure!(dir.is_absolute(), "MCB_RUNTIME_DIR 需要指定绝对路径");
        dir.join("mcbtodo")
    } else {
        executable.with_file_name("mcbtodo")
    };
    ensure!(program.is_file(), "找不到核心程序 {}", program.display());
    Ok(program)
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

// A local mask is still an explicit opt-out when the user manager is offline.
fn check_mask(base: &Path) -> Result<()> {
    let unit = base.join("systemd/user").join(UNIT);
    let empty = std::fs::symlink_metadata(&unit).is_ok_and(|m| m.is_file() && m.len() == 0);
    let masked = std::fs::read_link(&unit).is_ok_and(|target| target == Path::new("/dev/null"));
    ensure!(!empty && !masked, "{UNIT} is masked");
    Ok(())
}

fn packaged_unit(state: &str) -> Result<bool> {
    ensure!(
        !state.lines().any(|l| matches!(
            l,
            "LoadState=masked" | "UnitFileState=masked" | "UnitFileState=masked-runtime"
        )),
        "{UNIT} is masked"
    );
    let mut commands = state.lines().filter(|l| l.starts_with("ExecStart="));
    Ok(state.lines().any(|l| l == "LoadState=loaded")
        && state
            .lines()
            .any(|l| l == "FragmentPath=/usr/lib/systemd/user/mcbtodo-daemon.service")
        && state.lines().any(|l| l == "DropInPaths=")
        && commands.next().is_some_and(|line| {
            line.starts_with("ExecStart={ path=/usr/bin/mcbtodo ; argv[]=/usr/bin/mcbtodo serve ;")
                && line.matches("argv[]=").count() == 1
        })
        && commands.next().is_none())
}

// Only delegate to a packaged unit with the matching executable and home.
// Never launch a stale Cargo unit or silently unmask an administrator's unit.
fn system_start(paths: &WorkspacePaths, root: &Path, core: &Path) -> Result<bool> {
    let xdg = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    };
    let config = xdg("XDG_CONFIG_HOME").unwrap_or_else(|| paths.home_dir().join(".config"));
    check_mask(&config)?;
    let Some(runtime) = xdg("XDG_RUNTIME_DIR") else {
        return Ok(false);
    };
    check_mask(&runtime)?;
    let Some(out) = Process::new("/usr/bin/systemctl")
        .args([
            "--user",
            "show",
            "--all",
            "-p",
            "LoadState,UnitFileState,FragmentPath,DropInPaths,ExecStart",
            UNIT,
        ])
        .output()
        .ok()
    else {
        return Ok(false);
    };
    if !packaged_unit(&String::from_utf8_lossy(&out.stdout))?
        || !out.status.success()
        || core != Path::new("/usr/bin/mcbtodo")
        || location::resolve(paths, None).ok().as_deref() != Some(root)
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
        "启动用户服务失败，运行 mcbtodo doctor 检查。{}",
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
        let core = installed()?;
        let mut log = tempfile::tempfile()?;
        let mut child = if system_start(paths, &root, &core)? {
            None
        } else {
            Some(SessionService(
                Process::new(&core)
                    .args(["serve", "--vault"])
                    .arg(&root)
                    .arg("--attached")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(log.try_clone()?)
                    .spawn()
                    .with_context(|| format!("starting {} serve", core.display()))?,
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
                Err(e) => return Err(e).context("工作区连接失败，请运行 mcbtodo doctor 检查"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_service_must_run_only_the_canonical_serve_command() -> Result<()> {
        let state = "LoadState=loaded\nFragmentPath=/usr/lib/systemd/user/mcbtodo-daemon.service\nDropInPaths=\nExecStart={ path=/usr/bin/mcbtodo ; argv[]=/usr/bin/mcbtodo serve ; ignore_errors=no ; }\n";
        assert!(packaged_unit(state)?);
        for mismatch in [
            state.replace(" serve", ""),
            state.replace(" serve", " serve --attached"),
            state.replace(" serve", " service install"),
            state.replace("/usr/bin/mcbtodo", "/usr/bin/mcbtodo-daemon"),
            state.replace("path=/usr/bin", "path=/old/bin"),
            state.replace("argv[]=/usr/bin", "argv[]=/old/bin"),
            state.replace("DropInPaths=", "DropInPaths=/tmp/custom.conf"),
            state.replace("FragmentPath=/usr/lib", "FragmentPath=/etc"),
            state.replace("loaded", "not-found"),
            format!("{state}ExecStart={{ path=/other ; argv[]=/other ; }}"),
        ] {
            assert!(!packaged_unit(&mismatch)?, "{mismatch}");
        }
        assert!(packaged_unit(&state.replace("loaded", "masked")).is_err());
        assert!(packaged_unit("UnitFileState=masked-runtime\n").is_err());
        Ok(())
    }

    #[test]
    fn attached_fallback_respects_a_local_mask_without_a_running_manager() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let unit = tmp.path().join("systemd/user").join(UNIT);
        std::fs::create_dir_all(unit.parent().unwrap())?;
        check_mask(tmp.path())?;
        std::fs::write(&unit, "")?;
        assert!(check_mask(tmp.path()).is_err());
        std::fs::write(&unit, "[Service]\nExecStart=/other\n")?;
        check_mask(tmp.path())?;
        std::fs::remove_file(&unit)?;
        std::os::unix::fs::symlink("/dev/null", &unit)?;
        assert!(check_mask(tmp.path()).is_err());
        Ok(())
    }

    #[test]
    fn runtime_dir_is_authoritative_and_legacy_binaries_are_ignored() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let gui = dir.path().join("mcbtodo-gui");
        for name in ["mcb", "mcbtodo-daemon", "mcbtodo-worker"] {
            std::fs::write(dir.path().join(name), "")?;
        }
        assert!(runtime_path(&gui, None).is_err());
        let core = dir.path().join("mcbtodo");
        std::fs::write(&core, "")?;
        assert_eq!(runtime_path(&gui, None)?, core);
        assert_eq!(runtime_path(&core, None)?, core);
        assert!(runtime_path(&gui, Some("relative".into())).is_err());
        let external = dir.path().join("elsewhere");
        assert!(runtime_path(&gui, Some(external.clone())).is_err());
        std::fs::create_dir(&external)?;
        let explicit = external.join("mcbtodo");
        std::fs::write(&explicit, "")?;
        assert_eq!(runtime_path(&gui, Some(external))?, explicit);
        Ok(())
    }
}
