#[cfg(target_os = "linux")]
use std::os::unix::fs::FileTypeExt;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use anyhow::{Result, ensure};
use chrono_tz::Tz;
use mcbtodo_application::VaultQueries;
#[cfg(target_os = "linux")]
use mcbtodo_execution::{codex_host, notification::NotifySend, sandbox::SandboxExecutable};
#[cfg(target_os = "linux")]
use mcbtodo_platform::agent_policy::AgentBackend;
use mcbtodo_platform::{AppConfig, WorkspacePaths};
use serde::Serialize;

use crate::{VaultLocation, agent_discovery};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Warning,
    #[cfg(target_os = "linux")]
    Offline,
    #[cfg(not(target_os = "linux"))]
    Unsupported,
    Skipped,
    Error,
}

#[derive(Serialize)]
struct Check {
    id: &'static str,
    status: Status,
    path: Option<String>,
    message: String,
}

impl Check {
    fn new(id: &'static str, status: Status, path: &Path, message: impl Into<String>) -> Self {
        Self {
            id,
            status,
            path: Some(path.display().to_string()),
            message: message.into(),
        }
    }
}

#[derive(Serialize)]
struct Report {
    ok: bool,
    timezone: Option<Tz>,
    checks: Vec<Check>,
    agent_providers: Vec<agent_discovery::Provider>,
}

pub(crate) fn run(
    paths: Result<WorkspacePaths>,
    location: VaultLocation,
    json: bool,
) -> Result<()> {
    let report = match paths {
        Ok(paths) => inspect(&paths, location),
        Err(error) => Report {
            ok: false,
            timezone: None,
            checks: vec![Check {
                id: "home",
                status: Status::Error,
                path: None,
                message: error.to_string(),
            }],
            agent_providers: Vec::new(),
        },
    };
    let mut out = io::stdout().lock();
    if json {
        serde_json::to_writer_pretty(&mut out, &report)?;
        writeln!(out)?;
    } else {
        for check in &report.checks {
            write!(out, "[{:?}] {}", check.status, check.id)?;
            if let Some(path) = &check.path {
                write!(out, " ({})", path.escape_debug())?;
            }
            writeln!(out, " — {}", check.message.escape_debug())?;
        }
    }
    out.flush()?;
    ensure!(report.ok, "doctor found workspace errors");
    Ok(())
}

fn inspect(paths: &WorkspacePaths, location: VaultLocation) -> Report {
    #[cfg(unix)]
    let selected = mcbtodo_vault::location::resolve(paths, location.root_override.as_deref())
        .and_then(|root| Ok((mcbtodo_vault::is_workspace(&root)?, root)));
    #[cfg(not(unix))]
    let selected: Result<_> = Ok((
        false,
        location
            .root_override
            .clone()
            .unwrap_or_else(|| paths.vault_root()),
    ));
    let sqlite = !matches!(selected, Ok((false, _)));
    let (config, configured_timezone) = if sqlite {
        let config = |status, message| Check::new("config", status, &paths.config_path(), message);
        match paths.workspace_timezone() {
            Ok(zone) => (
                config(Status::Ok, format!("Workspace timezone: {zone}")),
                Some(zone),
            ),
            Err(error) => (config(Status::Error, format!("{error:#}")), None),
        }
    } else {
        inspect_config(
            paths,
            location.timezone_override.is_some() || location.root_override.is_some(),
        )
    };
    let timezone = location.timezone_override.or(configured_timezone);
    let vault = match &selected {
        #[cfg(unix)]
        Ok((true, root)) => inspect_workspace(root),
        Ok((_, root)) => inspect_vault(root, timezone),
        Err(error) => Check::new(
            "vault",
            Status::Error,
            &paths.state_dir(),
            format!(
                "{error}. Choose a root with `mcbtodo-gui --choose` or `mcbtodo --vault PATH workspace use`."
            ),
        ),
    };
    let state = inspect_private_dir("state", &paths.state_dir(), sqlite);
    let daemon = inspect_daemon(&paths.socket_path(), state.status);
    #[cfg(target_os = "linux")]
    let daemon = match &selected {
        Ok((true, root)) if daemon.status == Status::Ok => {
            inspect_workspace_listener(paths, root, daemon)
        }
        _ => daemon,
    };
    let mut checks = vec![
        config,
        vault,
        state,
        inspect_private_dir("cache", &paths.cache_dir(), true),
        daemon,
    ];
    if let Ok(cli) = std::env::current_exe() {
        checks.push(Check::new(
            "cli",
            Status::Ok,
            &cli,
            concat!("mcbtodo ", env!("CARGO_PKG_VERSION")),
        ));
        #[cfg(target_os = "linux")]
        if let (Ok(core), Some(path)) = (fs::metadata(&cli), std::env::var_os("PATH")) {
            for (id, name, legacy) in [
                ("mcb_path", "mcb", false),
                ("mcbtodo_path", "mcbtodo", false),
                ("daemon_path", "mcbtodo-daemon", true),
                ("worker_path", "mcbtodo-worker", true),
            ] {
                let first = std::env::split_paths(&path)
                    .map(|dir| dir.join(name))
                    .filter_map(|p| fs::metadata(&p).ok().map(|metadata| (p, metadata)))
                    .find(|(_, m)| m.is_file() && m.mode() & 0o111 != 0);
                let Some((exe, meta)) = first else { continue };
                let reason = if legacy {
                    format!(
                        "Found legacy executable {name}. The current mcbtodo runs all core roles."
                    )
                } else if (meta.dev(), meta.ino()) != (core.dev(), core.ino()) {
                    format!("PATH resolves {name} to a different executable.")
                } else {
                    continue;
                };
                checks.push(Check::new(
                    id,
                    Status::Warning,
                    &exe,
                    format!("{reason} Check `type -a {name}` before switching installations."),
                ));
            }
        }
    }
    #[cfg(target_os = "linux")]
    checks.push(inspect_service(paths));
    let hold = paths.automation_hold_path();
    if !matches!(fs::symlink_metadata(&hold), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        checks.push(Check::new("automation", Status::Warning, &hold,
            "Automation paused after restore. Review pending work and permissions, then stop the daemon and run mcbtodo resume-automation --confirm."));
    }
    let agents = agent_discovery::Discovery::inspect(paths);
    #[cfg(target_os = "linux")]
    let agents = check_agent_installations(paths, agents);
    checks.extend(inspect_agents(paths, &agents));
    #[cfg(target_os = "linux")]
    checks.extend([
        inspect_sandbox_executable("sandbox_bubblewrap", SandboxExecutable::Bubblewrap),
        inspect_sandbox_executable("sandbox_bash", SandboxExecutable::Bash),
        inspect_sandbox_executable("sandbox_nushell", SandboxExecutable::Nushell),
        inspect_desktop_notification(),
        inspect_executable("systemd_systemctl", Path::new("/usr/bin/systemctl")),
    ]);
    #[cfg(not(target_os = "linux"))]
    checks.extend(
        [
            ("sandbox_bubblewrap", "Bubblewrap isolation requires Linux"),
            ("sandbox_bash", "The sandboxed Bash runner requires Linux"),
            (
                "sandbox_nushell",
                "The sandboxed Nushell runner requires Linux",
            ),
            (
                "notification_desktop",
                "The desktop notification adapter requires Linux",
            ),
            (
                "systemd_systemctl",
                "The systemd user service requires Linux",
            ),
        ]
        .map(|(id, message)| Check {
            id,
            status: Status::Unsupported,
            path: None,
            message: message.into(),
        }),
    );
    Report {
        ok: checks.iter().all(|check| check.status != Status::Error),
        timezone,
        checks,
        agent_providers: agents.providers,
    }
}

#[cfg(target_os = "linux")]
fn inspect_desktop_notification() -> Check {
    let id = "notification_desktop";
    let Some(sink) = NotifySend::for_session() else {
        return Check {
            id,
            status: Status::Skipped,
            path: None,
            message: "No desktop session bus configured in this process environment".into(),
        };
    };
    match sink.check_installation() {
        Ok(path) => Check::new(
            id,
            Status::Ok,
            &path,
            "Notification helper is executable in this environment. Desktop delivery was not tested",
        ),
        Err(error) => Check {
            id,
            status: Status::Warning,
            path: None,
            message: error.to_string(),
        },
    }
}

#[cfg(target_os = "linux")]
fn check_agent_installations(
    paths: &WorkspacePaths,
    mut agents: agent_discovery::Discovery,
) -> agent_discovery::Discovery {
    use agent_discovery::Installation;

    if let Some(provider) = agents
        .providers
        .iter_mut()
        .find(|provider| provider.backend == AgentBackend::Codex)
    {
        provider.installation = match codex_host::check_installation(paths) {
            Ok(declared_capability) => Installation::PreflightPassed {
                declared_capability,
            },
            Err(error) => Installation::Unavailable {
                message: error.to_string(),
            },
        };
    }
    agents
}

#[cfg(target_os = "linux")]
fn inspect_agents(paths: &WorkspacePaths, agents: &agent_discovery::Discovery) -> [Check; 2] {
    use agent_discovery::{Installation, Policy};

    let (status, message) = match &agents.policy {
        Policy::Configured => {
            let configured = agents
                .providers
                .iter()
                .map(|provider| provider.backend.name())
                .collect::<Vec<_>>()
                .join(", ");
            let default = agents
                .providers
                .iter()
                .find(|provider| provider.is_default)
                .map_or("", |provider| provider.backend.name());
            (
                Status::Ok,
                format!(
                    "Agent providers: {configured}. Default: {default}. Endpoints were not contacted"
                ),
            )
        }
        Policy::Absent => (Status::Skipped, agents.policy.message().into()),
        Policy::Unusable(error) => (Status::Warning, error.clone()),
    };
    let (codex_status, codex_message) = match agents
        .providers
        .iter()
        .find(|provider| provider.backend == AgentBackend::Codex)
        .map(|provider| &provider.installation)
    {
        Some(Installation::PreflightPassed { .. }) => (
            Status::Ok,
            "Codex installation preflight passed. Model connectivity and protocol compatibility were not tested".into(),
        ),
        Some(Installation::Unavailable { message }) => (Status::Warning, message.clone()),
        _ => (
            Status::Skipped,
            "Codex requires a valid Agent policy that configures it".into(),
        ),
    };
    [
        Check::new("agent_policy", status, &paths.agent_policy_path(), message),
        Check::new(
            "agent_codex",
            codex_status,
            &paths.codex_provider_path(),
            codex_message,
        ),
    ]
}

#[cfg(not(target_os = "linux"))]
fn inspect_agents(_paths: &WorkspacePaths, agents: &agent_discovery::Discovery) -> [Check; 2] {
    ["agent_policy", "agent_codex"].map(|id| Check {
        id,
        status: Status::Unsupported,
        path: None,
        message: agents.policy.message().into(),
    })
}

fn inspect_config(paths: &WorkspacePaths, allow_missing: bool) -> (Check, Option<Tz>) {
    let path = paths.config_path();
    let check = |status, message| Check::new("config", status, &path, message);
    match paths.load_optional_config() {
        Ok(Some(config)) => (
            check(
                Status::Ok,
                format!("Configured timezone: {}", config.timezone),
            ),
            Some(config.timezone),
        ),
        Ok(None) if allow_missing => (
            check(Status::Warning, "Config is missing. This invocation can use a timezone without it".into()),
            Some(AppConfig::default().timezone),
        ),
        Ok(None) => (
            check(
                Status::Error,
                "Config is missing. Create a new SQLite workspace with `mcbtodo workspace init NAME` or initialize Markdown settings with `mcbtodo init`.".into(),
            ),
            None,
        ),
        Err(error) => (check(Status::Error, format!("{error:#}")), None),
    }
}

#[cfg(unix)]
fn inspect_workspace(root: &Path) -> Check {
    use mcbtodo_vault::{
        BACKUP_MANIFEST,
        workspace::{requires_upgrade, workspace_id},
    };
    let inspect = || -> Result<String> {
        ensure!(
            !root.join(BACKUP_MANIFEST).try_exists()?,
            "Backup archive. Verify with `mcbtodo backup --verify PATH` before restoring to a new root."
        );
        let id = match workspace_id(root) {
            Ok(id) => id,
            Err(_) if requires_upgrade(root)? => anyhow::bail!(
                "Earlier SQLite format. Stop the old service and run `mcbtodo upgrade SOURCE NEW_ROOT`."
            ),
            Err(error) => return Err(error),
        };
        let control = root.join(".mcb");
        let directory = inspect_private_dir("workspace", &control, false);
        ensure!(directory.status == Status::Ok, "{}", directory.message);
        for file in ["workspace.sqlite3", "confirmed"] {
            ensure!(
                fs::symlink_metadata(control.join(file))
                    .is_ok_and(|m| m.is_file() && m.nlink() == 1 && m.len() > 0),
                "Missing or invalid .mcb/{file}. Preserve the directory and verify a backup."
            );
        }
        Ok(format!(
            "SQLite workspace {id}. Current manifest and required files present. Database contents were not opened."
        ))
    };
    match inspect() {
        Ok(message) => Check::new("vault", Status::Ok, root, message),
        Err(error) => Check::new("vault", Status::Error, root, format!("{error:#}")),
    }
}

fn inspect_vault(root: &Path, timezone: Option<Tz>) -> Check {
    let (status, message) = match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => match timezone {
            Some(timezone) => match VaultQueries::new(root, timezone).validate() {
                Ok(()) => (Status::Ok, format!("Vault is valid ({timezone})")),
                Err(error) => (Status::Error, format!("{error:#}")),
            },
            None => (
                Status::Skipped,
                "Vault validation needs a valid configured timezone or `--timezone`".into(),
            ),
        },
        Ok(_) => (Status::Error, "Expected a Vault directory".into()),
        Err(error) => (
            Status::Error,
            format!("Cannot open the Vault directory: {error}"),
        ),
    };
    Check::new("vault", status, root, message)
}

fn inspect_private_dir(id: &'static str, path: &Path, optional: bool) -> Check {
    let (status, message) = match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_dir() => (Status::Error, "Expected a real directory".into()),
        #[cfg(unix)]
        Ok(metadata)
            if !owned_by_us(&metadata)
                || metadata.mode() & 0o077 != 0
                || metadata.mode() & 0o700 != 0o700 =>
        {
            (
                Status::Error,
                "Directory must be private, owned by the current user, and accessible to its owner"
                    .into(),
            )
        }
        #[cfg(unix)]
        Ok(_) => (Status::Ok, "Private directory exists".into()),
        #[cfg(not(unix))]
        Ok(_) => (
            Status::Skipped,
            "Directory exists. Ownership and access checks are unavailable on this platform".into(),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound && optional => (
            Status::Skipped,
            "Optional directory has not been created".into(),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (
            Status::Warning,
            "State directory is missing. Run `mcbtodo init` to create it".into(),
        ),
        Err(error) => (Status::Error, format!("Cannot inspect directory: {error}")),
    };
    Check::new(id, status, path, message)
}

#[cfg(unix)]
fn owned_by_us(metadata: &fs::Metadata) -> bool {
    metadata.uid() == rustix::process::geteuid().as_raw()
}

#[cfg(target_os = "linux")]
fn inspect_service(paths: &WorkspacePaths) -> Check {
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| paths.home_dir().join(".config"))
        .join("systemd/user/mcbtodo-daemon.service");
    let system = Path::new("/usr/lib/systemd/user/mcbtodo-daemon.service");
    inspect_unit(&user, system, std::env::current_exe().ok().as_deref())
}

#[cfg(target_os = "linux")]
fn inspect_unit(user: &Path, system: &Path, core: Option<&Path>) -> Check {
    let inspect = "Check the effective command with `systemctl --user show mcbtodo-daemon.service -p FragmentPath -p DropInPaths -p ExecStart`.";
    let unit = match fs::symlink_metadata(user) {
        Ok(_) => user,
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Check::new("systemd_unit", Status::Warning, user, e.to_string());
        }
        Err(_) if system.is_file() => system,
        Err(_) => {
            return Check::new(
                "systemd_unit",
                Status::Skipped,
                user,
                "No standard unit found. Run `mcbtodo serve` directly or use `mcbtodo service install`.",
            );
        }
    };
    let mut warnings = Vec::new();
    if unit == user && system.exists() {
        warnings.push("User unit takes precedence over the packaged unit.");
    }
    if !core.is_some_and(|exe| mcbtodo_daemon::matches_unit(unit, exe)) {
        warnings.push("Unit differs from the standard `mcbtodo serve` unit for this installation.");
    }
    let status = if warnings.is_empty() {
        Status::Ok
    } else {
        Status::Warning
    };
    warnings.push(inspect);
    Check::new("systemd_unit", status, unit, warnings.join(" "))
}

#[cfg(target_os = "linux")]
fn inspect_workspace_listener(paths: &WorkspacePaths, root: &Path, mut check: Check) -> Check {
    let credential = paths.socket_path().with_extension("owner");
    if !fs::symlink_metadata(credential)
        .is_ok_and(|m| m.is_file() && owned_by_us(&m) && m.mode() & 0o077 == 0 && m.len() == 64)
    {
        check.status = Status::Error;
        check.message = "Missing or invalid workspace credential. Check for an older or Markdown daemon with `systemctl --user cat mcbtodo-daemon.service`.".into();
    } else {
        match running_workspace(paths, root) {
            Some((exe, true)) => {
                check.message = format!(
                    "{} holds this workspace (passive check). Use `mcbtodo workspace status` to test the connection.",
                    exe.display()
                )
            }
            Some((exe, false)) => {
                check.status = Status::Error;
                check.message = format!(
                    "{} runs against a different workspace. Check the selected path and active service before switching.",
                    exe.display()
                );
            }
            None => {
                check.status = Status::Warning;
                check.message = "Listener found, workspace ownership not verified. Check `mcbtodo workspace status`.".into();
            }
        }
    }
    check
}

#[cfg(target_os = "linux")]
fn running_workspace(paths: &WorkspacePaths, root: &Path) -> Option<(std::path::PathBuf, bool)> {
    // No IPC, database access or lock acquisition. The kernel lock list can
    // report a different device for subvolumes, so verify both open files
    // by their actual device and inode before attributing the workspace.
    let fingerprint = |m: &fs::Metadata| (m.dev(), m.ino());
    let lock = fs::symlink_metadata(paths.daemon_lock_path()).ok()?;
    let control = fs::symlink_metadata(root.join(".mcb")).ok()?;
    let locks = fs::read_to_string("/proc/locks").ok()?;
    for line in locks.lines() {
        let mut fields = line.split_ascii_whitespace().skip(1);
        if fields.by_ref().take(3).ne(["FLOCK", "ADVISORY", "WRITE"]) {
            continue;
        }
        let pid: u32 = fields.next()?.parse().ok()?;
        if fields.next()?.rsplit(':').next()?.parse::<u64>().ok()? != lock.ino() {
            continue;
        }
        let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
        let Ok(fds) = fs::read_dir(proc.join("fd")) else {
            continue;
        };
        let mut daemon = false;
        let mut workspace = None;
        for entry in fds.flatten() {
            let fd = entry.path();
            let Ok(meta) = fs::metadata(&fd) else {
                continue;
            };
            let state_lock = fingerprint(&meta) == fingerprint(&lock);
            if !state_lock
                && !(meta.is_dir() && fs::read_link(&fd).is_ok_and(|path| path.ends_with(".mcb")))
            {
                continue;
            }
            // Opening a control directory for inspection is not ownership.
            // Other threads may close an unrelated control directory between
            // the fd scan and fdinfo. Only count a lock on the same open file.
            let Ok(info) = fs::read_to_string(proc.join("fdinfo").join(entry.file_name())) else {
                continue;
            };
            if !fs::metadata(&fd).is_ok_and(|current| fingerprint(&current) == fingerprint(&meta)) {
                continue;
            }
            if !info.lines().any(|line| {
                line.starts_with("lock:")
                    && line
                        .split_ascii_whitespace()
                        .skip(2)
                        .take(3)
                        .eq(["FLOCK", "ADVISORY", "WRITE"])
            }) {
                continue;
            }
            if state_lock {
                daemon = true;
            } else {
                workspace =
                    Some(workspace.unwrap_or(false) || fingerprint(&meta) == fingerprint(&control));
            }
        }
        if daemon {
            return Some((fs::read_link(proc.join("exe")).ok()?, workspace?));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn inspect_daemon(path: &Path, state_status: Status) -> Check {
    let (status, message) = match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_socket() || !owned_by_us(&metadata) => (
            Status::Error,
            "Expected a Unix socket owned by the current user".into(),
        ),
        Ok(_) if state_status != Status::Ok => (
            Status::Skipped,
            "Listener check needs a usable state directory".into(),
        ),
        Ok(_) => inspect_listener(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (
            Status::Offline,
            "No daemon socket. The CLI can use a valid Vault offline".into(),
        ),
        Err(error) => (
            Status::Error,
            format!("Cannot inspect daemon socket: {error}"),
        ),
    };
    Check::new("daemon", status, path, message)
}

#[cfg(not(target_os = "linux"))]
fn inspect_daemon(path: &Path, _state_status: Status) -> Check {
    Check::new(
        "daemon",
        Status::Unsupported,
        path,
        "The local daemon transport is unavailable on this platform",
    )
}

#[cfg(target_os = "linux")]
fn inspect_listener(path: &Path) -> (Status, String) {
    use std::{io::BufRead, os::unix::ffi::OsStrExt};

    // Connecting wakes the workflow loop, which can start work before reading an IPC frame.
    // The kernel's table provides a passive, advisory check in the current network namespace.
    let name = path.as_os_str().as_bytes();
    if name.contains(&b'\n') {
        return (
            Status::Skipped,
            "Kernel listener listing cannot represent this path unambiguously".into(),
        );
    }
    let listening = || -> io::Result<bool> {
        let mut lines = io::BufReader::new(fs::File::open("/proc/self/net/unix")?).split(b'\n');
        if !lines
            .next()
            .transpose()?
            .is_some_and(|header| header.starts_with(b"Num "))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected Unix socket table header",
            ));
        }
        for line in lines {
            if is_listening_at(&line?, name) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    match listening() {
        Ok(true) => (Status::Ok, "Unix stream listener listed at this path (passive check)".into()),
        Ok(false) => (
            Status::Warning,
            "Socket exists without a matching listener in the kernel listing. The socket may be stale".into(),
        ),
        Err(error) => (Status::Warning, format!("Cannot inspect the kernel's Unix socket table: {error}")),
    }
}

#[cfg(target_os = "linux")]
fn is_listening_at(mut line: &[u8], path: &[u8]) -> bool {
    // Skip the seven fixed fields. The remaining bytes are the path, including its spaces.
    for column in 0..7 {
        line = line.trim_ascii_start();
        let Some(end) = line.iter().position(u8::is_ascii_whitespace) else {
            return false;
        };
        // Linux prints __SO_ACCEPTCON in Flags for listening sockets and 0001 for SOCK_STREAM.
        if (column == 3 && &line[..end] != b"00010000") || (column == 4 && &line[..end] != b"0001")
        {
            return false;
        }
        line = &line[end..];
    }
    line.strip_prefix(b" ") == Some(path)
}

#[cfg(target_os = "linux")]
fn inspect_sandbox_executable(id: &'static str, executable: SandboxExecutable) -> Check {
    let (status, message) = match executable.check_installation() {
        Ok(()) => (
            Status::Ok,
            "Sandbox executable preflight passed. Sandbox startup and isolation were not tested"
                .into(),
        ),
        Err(error) => (
            Status::Warning,
            format!("Sandbox executable preflight failed: {error:#}"),
        ),
    };
    Check::new(id, status, executable.path(), message)
}

#[cfg(target_os = "linux")]
fn inspect_executable(id: &'static str, path: &Path) -> Check {
    let (status, message) = match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.mode() & 0o111 != 0 => (
            Status::Ok,
            "Executable file present (metadata check only)".into(),
        ),
        Ok(_) => (
            Status::Warning,
            "Expected an executable regular file".into(),
        ),
        Err(error) => (
            Status::Warning,
            format!("Optional executable unavailable: {error}"),
        ),
    };
    Check::new(id, status, path, message)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn stale_or_masked_user_units_warn_without_exposing_custom_arguments() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let user = tmp.path().join("user");
        let system = tmp.path().join("system");
        let inspect = || inspect_unit(&user, &system, Some(Path::new("/usr/bin/mcbtodo")));
        assert_eq!(inspect().status, Status::Skipped);
        fs::write(&user, "ExecStart=/usr/bin/mcbtodo --token secret\n")?;
        let check = inspect();
        assert_eq!(check.status, Status::Warning);
        assert!(check.message.contains("mcbtodo serve"));
        assert!(!check.message.contains("secret"));
        fs::remove_file(&user)?;
        std::os::unix::fs::symlink("/dev/null", &user)?;
        fs::write(&system, "ExecStart=/usr/bin/mcbtodo serve\n")?;
        let check = inspect();
        assert_eq!(check.status, Status::Warning);
        assert!(check.message.contains("precedence"));
        assert_eq!(fs::read_link(user)?, Path::new("/dev/null"));
        Ok(())
    }
}
