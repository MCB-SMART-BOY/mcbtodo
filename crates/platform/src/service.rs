//! One read-only service inspection for installation, diagnostics and desktop startup.
//! A conflict is never permission to silently launch a different service.
use std::{
    env, fs,
    io::{ErrorKind, Read},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use rustix::fs::{Mode, OFlags, open};

/// An attached process lost the state lock to another owner.
pub const ATTACHED_LOCK_BUSY: i32 = 75;
pub const UNIT: &str = "mcbtodo-daemon.service";
const TEMPLATE: &str = include_str!("../assets/mcbtodo-daemon.service");
pub const SYSTEM_CORE: &str = "/usr/bin/mcbtodo";
const SYSTEM_DIR: &str = "/usr/lib/systemd/user";

#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Missing,
    /// Matching file on disk, no running user manager to confirm effective settings.
    Offline,
    /// Both the file and the loaded service agree with this installation.
    Managed,
    /// The requested root differs from the service's login selection.
    OtherRoot,
}

#[derive(Clone, Copy)]
pub enum Purpose<'a> {
    Install,
    Workspace(Option<&'a Path>),
}

#[derive(Debug, thiserror::Error)]
pub enum UnitError {
    #[error("cannot read the service unit")]
    Read(#[source] std::io::Error),
    #[error("service unit differs from the expected mcbtodo serve template")]
    Mismatch,
}

pub struct Inspection {
    pub path: PathBuf,
    pub state: Result<State>,
}

fn absolute(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn user_unit(home: &Path) -> PathBuf {
    absolute("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home.join(".config"))
        .join("systemd/user")
        .join(UNIT)
}

pub fn template(core: &Path) -> Result<String> {
    let executable = core
        .to_str()
        .context("use a UTF-8 installation path for the systemd service")?;
    ensure!(
        core.is_absolute() && !executable.chars().any(char::is_control),
        "the mcbtodo executable path must be absolute and contain no control characters"
    );
    if executable == SYSTEM_CORE {
        return Ok(TEMPLATE.into());
    }
    // Quote the executable as a single argument and escape systemd specifiers.
    let escaped = executable
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    Ok(TEMPLATE.replace(SYSTEM_CORE, &format!("\"{escaped}\"")))
}

fn unit_dirs(home: &Path, user: &Path, runtime: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![user.with_extension("control")];
    if let Some(run) = runtime {
        for dir in ["user.control", "transient", "generator.early"] {
            dirs.push(run.join("systemd").join(dir));
        }
    }
    dirs.extend([user.to_owned(), user.with_extension("attached")]);
    let search = |key, default: &str| {
        let paths = env::var_os(key)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| default.into());
        env::split_paths(&paths)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("systemd/user"))
            .collect::<Vec<_>>()
    };
    dirs.extend(search("XDG_CONFIG_DIRS", "/etc/xdg"));
    dirs.push("/etc/systemd/user".into());
    if let Some(run) = runtime {
        dirs.extend([run.join("systemd/user"), run.join("systemd/user.attached")]);
    }
    dirs.push("/run/systemd/user".into());
    if let Some(run) = runtime {
        dirs.push(run.join("systemd/generator"));
    }
    dirs.push(
        absolute("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("systemd/user"),
    );
    dirs.extend(search("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    dirs.extend(["/usr/local/lib/systemd/user".into(), SYSTEM_DIR.into()]);
    if let Some(run) = runtime {
        dirs.push(run.join("systemd/generator.late"));
    }
    dirs
}

fn check_drop_ins(dir: &Path, include_global: bool) -> Result<()> {
    // systemd also considers dash-prefix and service-wide drop-ins.
    for scope in [
        "mcbtodo-daemon.service.d",
        "mcbtodo-.service.d",
        "service.d",
    ] {
        if scope == "service.d" && !include_global {
            continue;
        }
        let entries = match fs::read_dir(dir.join(scope)) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            other => other
                .map_err(UnitError::Read)
                .context("cannot inspect systemd drop-ins")?,
        };
        for entry in entries {
            if entry
                .map_err(UnitError::Read)?
                .path()
                .extension()
                .is_some_and(|ext| ext == "conf")
            {
                return Err(UnitError::Mismatch).context(format!(
                    "{UNIT} has a systemd drop-in. Review the effective unit before continuing"
                ));
            }
        }
    }
    Ok(())
}

// NixOS systemd.packages installs a system link, while the manager reports
// the /etc fragment. Keep that identity for check_loaded and inspect the
// immutable file in the same store output as the running core.
fn nixos_target(core: &Path, link: &Path) -> Option<PathBuf> {
    let output = core.parent()?.parent()?;
    if output.parent()? != Path::new("/nix/store")
        || core != output.join("bin/mcbtodo")
        || link != output.join("lib/systemd/user").join(UNIT)
    {
        return None;
    }
    Some(output.join("share/systemd/user").join(UNIT))
}

fn check_file(path: &Path, core: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(UnitError::Read)?;
    let mask = (meta.is_file() && meta.len() == 0)
        || fs::read_link(path).is_ok_and(|p| p == Path::new("/dev/null"));
    if mask {
        return Err(UnitError::Mismatch).context(format!("{UNIT} is masked"));
    }
    let expected = template(core)?;
    // Never follow a user link, block on a FIFO or print private unit arguments.
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let len = expected.len() as u64;
    ensure!(meta.is_file() && meta.len() == len, UnitError::Mismatch);
    let fd = open(path, flags, Mode::empty()).map_err(|e| UnitError::Read(e.into()))?;
    check_contents(fs::File::from(fd), expected.as_bytes())?;
    Ok(())
}

fn check_contents(reader: impl Read, expected: &[u8]) -> Result<(), UnitError> {
    let mut bytes = Vec::new();
    reader
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(UnitError::Read)?;
    if bytes != expected {
        return Err(UnitError::Mismatch);
    }
    Ok(())
}

#[test]
fn unit_read_failure_is_distinct_from_a_template_mismatch() {
    let fail = std::io::empty().chain(BrokenReader);
    struct BrokenReader;
    impl Read for BrokenReader {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(ErrorKind::PermissionDenied.into())
        }
    }
    assert!(
        matches!(check_contents(fail, b"unit"), Err(UnitError::Read(e)) if e.kind() == ErrorKind::PermissionDenied)
    );
    assert!(matches!(
        check_contents(&b"edit"[..], b"unit"),
        Err(UnitError::Mismatch)
    ));
}

fn property<'a>(state: &'a str, name: &str) -> Result<&'a str> {
    let mut values = state
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(|(key, value)| (key == name).then_some(value));
    let value = values
        .next()
        .context("incomplete systemd service information")?;
    ensure!(
        values.next().is_none(),
        "multiple systemd {name} properties"
    );
    Ok(value)
}

fn check_loaded(state: &str, unit: Option<&Path>, core: &Path) -> Result<State> {
    let load = property(state, "LoadState")?;
    if load == "masked"
        || matches!(
            property(state, "UnitFileState")?,
            "masked" | "masked-runtime"
        )
    {
        return Err(UnitError::Mismatch).context(format!("{UNIT} is masked"));
    }
    if !property(state, "DropInPaths")?.is_empty() {
        return Err(UnitError::Mismatch).context(format!("{UNIT} has a systemd drop-in"));
    }
    ensure!(
        property(state, "NeedDaemonReload")? == "no",
        "systemd configuration changed. Run systemctl --user daemon-reload"
    );
    let Some(unit) = unit else {
        ensure!(
            load == "not-found" && property(state, "FragmentPath")?.is_empty(),
            "unexpected systemd service source for {UNIT}"
        );
        return Ok(State::Missing);
    };
    ensure!(
        load == "loaded" && Path::new(property(state, "FragmentPath")?) == unit,
        "systemd service source differs from disk. Check systemctl --user daemon-reload"
    );
    let exe = core.display();
    let cmd = property(state, "ExecStart")?;
    ensure!(
        cmd.starts_with(&format!("{{ path={exe} ; argv[]={exe} serve ;"))
            && cmd.matches("argv[]=").count() == 1,
        "systemd must run only the installed mcbtodo serve command"
    );
    ensure!(
        property(state, "Environment")?.is_empty()
            && !state
                .lines()
                .any(|line| line.starts_with("EnvironmentFiles=") && line != "EnvironmentFiles="),
        "systemd service environment is overridden"
    );
    let pid: u32 = property(state, "MainPID")?
        .parse()
        .context("invalid systemd main PID")?;
    if pid != 0 {
        let running = PathBuf::from(format!("/proc/{pid}"));
        let mut expected = core.as_os_str().as_bytes().to_vec();
        expected.extend_from_slice(b"\0serve\0");
        ensure!(
            fs::read_link(running.join("exe"))? == core
                && fs::read(running.join("cmdline"))? == expected,
            "running service differs from the installed mcbtodo serve command"
        );
    }
    Ok(State::Managed)
}

/// Use only system-controlled locations, even if a client overrides PATH.
pub fn systemctl_path() -> &'static Path {
    let system = Path::new("/usr/bin/systemctl");
    let nixos = Path::new("/run/current-system/sw/bin/systemctl");
    if !system.exists() && nixos.is_file() {
        nixos
    } else {
        system
    }
}

fn systemctl(args: &[&str]) -> Result<String> {
    let output = Command::new(systemctl_path())
        .args(["--user", "--no-pager"])
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .context("cannot query systemd user manager")?;
    ensure!(
        output.status.success(),
        "systemd user manager command failed. Check {UNIT}"
    );
    String::from_utf8(output.stdout).context("invalid systemd user manager output")
}

fn check_home(environment: &str, home: &Path) -> Result<()> {
    // Text output uses shell quoting for paths containing spaces or quotes.
    let values: serde_json::Value =
        serde_json::from_str(environment).context("cannot read the systemd user environment")?;
    ensure!(
        values.get("HOME").and_then(|v| v.as_str()).map(Path::new) == Some(home)
            && values.get("MCB_SESSION").is_none(),
        "systemd user manager has a different HOME or a delegated MCB_SESSION"
    );
    Ok(())
}

/// Resolve the local unit even without a manager. If one is present, also
/// verify its loaded configuration. Never implicitly unmask or start it here.
pub fn inspect(home: &Path, core: &Path, purpose: Purpose<'_>) -> Inspection {
    let user = user_unit(home);
    let runtime = absolute("XDG_RUNTIME_DIR");
    let dirs = unit_dirs(
        home,
        user.parent().expect("unit directory"),
        runtime.as_deref(),
    );
    let mut path = user.clone();
    let state = (|| {
        ensure!(
            env::var_os("SYSTEMD_UNIT_PATH").is_none(),
            "custom SYSTEMD_UNIT_PATH prevents standard service discovery"
        );
        let mut found = false;
        for dir in &dirs {
            let candidate = dir.join(UNIT);
            match fs::symlink_metadata(&candidate) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                other => {
                    path = candidate;
                    other.map_err(UnitError::Read)?;
                    found = true;
                    break;
                }
            }
        }
        // Global overrides affect a prospective installation. Without a
        // service they do not apply to a standalone attached process.
        let installing = matches!(purpose, Purpose::Install);
        for dir in &dirs {
            check_drop_ins(dir, found || installing)?;
        }
        if found {
            let packaged = Path::new(SYSTEM_DIR).join(UNIT);
            let nixos = Path::new("/etc/systemd/user").join(UNIT);
            if path == nixos
                && let Ok(link) = fs::read_link(&path)
                && link != Path::new("/dev/null")
            {
                let target = nixos_target(core, &link).context("unexpected NixOS service link")?;
                let meta = fs::symlink_metadata(&target)?;
                ensure!(
                    fs::symlink_metadata(&path)?.uid() == 0
                        && meta.uid() == 0
                        && meta.mode() & 0o022 == 0
                        && path.canonicalize()? == target,
                    "unexpected NixOS service source"
                );
                check_file(&target, core)?;
            } else {
                check_file(&path, core)?;
                ensure!(
                    path == user || path == packaged,
                    "unexpected systemd unit source {}",
                    path.display()
                );
            }
            ensure!(
                path != user || (!packaged.try_exists()? && !nixos.try_exists()?),
                "user unit takes precedence over the packaged unit"
            );
        }
        let online = runtime
            .as_ref()
            .map(|dir| dir.join("systemd/private").try_exists())
            .transpose()?
            .unwrap_or(false);
        if !online {
            return Ok(if found {
                State::Offline
            } else {
                State::Missing
            });
        }
        let state = systemctl(&[
            "show",
            "--all",
            "-p",
            "LoadState,UnitFileState,NeedDaemonReload,FragmentPath,DropInPaths,ExecStart,Environment,EnvironmentFiles,MainPID",
            UNIT,
        ])?;
        let status = check_loaded(&state, found.then_some(path.as_path()), core)?;
        if status == State::Managed || installing {
            check_home(&systemctl(&["show-environment", "--output=json"])?, home)?;
        }
        if status == State::Managed {
            let paths = crate::WorkspacePaths::from_home(home.to_owned());
            let selected = crate::workspace::location::resolve(&paths, None)?;
            if let Purpose::Workspace(Some(root)) = purpose
                && root != selected
            {
                return Ok(State::OtherRoot);
            }
        }
        Ok(status)
    })();
    Inspection { path, state }
}

/// Only a verified manager may run the selected root. An explicit different
/// root is scoped to the interactive caller and never changes the login unit.
pub fn start_managed(paths: &crate::WorkspacePaths, root: &Path, core: &Path) -> Result<bool> {
    if inspect(paths.home_dir(), core, Purpose::Workspace(Some(root))).state? != State::Managed {
        return Ok(false);
    }
    systemctl(&["start", UNIT])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_matching_store_output_may_supply_the_nixos_unit() {
        let core = Path::new("/nix/store/one/bin/mcbtodo");
        let link = Path::new("/nix/store/one/lib/systemd/user").join(UNIT);
        assert_eq!(
            nixos_target(core, &link),
            Some(Path::new("/nix/store/one/share/systemd/user").join(UNIT))
        );
        assert_eq!(
            nixos_target(Path::new("/nix/store/two/bin/mcbtodo"), &link),
            None
        );
        assert_eq!(nixos_target(Path::new(SYSTEM_CORE), &link), None);
        assert_eq!(nixos_target(core, Path::new("/dev/null")), None);
        assert_eq!(
            nixos_target(core, &Path::new("/home/user/lib/systemd/user").join(UNIT)),
            None
        );
    }

    #[test]
    fn manager_must_confirm_the_exact_disk_unit_and_command() -> Result<()> {
        let unit = Path::new(SYSTEM_DIR).join(UNIT);
        let core = Path::new(SYSTEM_CORE);
        let state = "LoadState=loaded\nUnitFileState=enabled\nNeedDaemonReload=no\nFragmentPath=/usr/lib/systemd/user/mcbtodo-daemon.service\nDropInPaths=\nEnvironment=\nMainPID=0\nExecStart={ path=/usr/bin/mcbtodo ; argv[]=/usr/bin/mcbtodo serve ; ignore_errors=no ; }\n";
        let inspect = |s: &str| check_loaded(s, Some(&unit), core);
        assert_eq!(inspect(state)?, State::Managed);
        for mismatch in [
            state.replace(" serve", ""),
            state.replace(" serve", " serve --attached"),
            state.replace(" serve", " serve --vault /private-value"),
            state.replace("path=/usr/bin", "path=/old/bin"),
            state.replace("argv[]=/usr/bin", "argv[]=/old/bin"),
            state.replace("FragmentPath=/usr/lib", "FragmentPath=/etc"),
            state.replace("DropInPaths=", "DropInPaths=/private-value"),
            state.replace("Environment=", "Environment=HOME=/private-value"),
            state.replace("MainPID=0", &format!("MainPID={}", std::process::id())),
            state.replace("Reload=no", "Reload=yes"),
            state.replace("loaded", "not-found"),
            state.replace("loaded", "masked"),
            state.replace("enabled", "masked-runtime"),
            format!("{state}EnvironmentFiles=/private-value\n"),
            format!("{state}ExecStart={{ path=/other ; argv[]=/other ; }}"),
        ] {
            assert!(
                !inspect(&mismatch)
                    .unwrap_err()
                    .to_string()
                    .contains("private-value")
            );
        }
        assert!(check_loaded(state, None, core).is_err());
        let missing = "LoadState=not-found\nUnitFileState=\nNeedDaemonReload=no\nFragmentPath=\nDropInPaths=\n";
        assert_eq!(check_loaded(missing, None, core)?, State::Missing);
        assert!(inspect(missing).is_err());
        Ok(())
    }

    #[test]
    fn user_unit_and_manager_environment_are_bound_to_this_installation() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let unit = tmp.path().join(UNIT);
        let core = Path::new("/test/cargo bin %n/mcbtodo");
        let text = template(core)?;
        assert!(text.contains("ExecStart=\"/test/cargo bin %%n/mcbtodo\" serve\n"));
        fs::write(&unit, &text)?;
        check_file(&unit, core)?;
        assert!(check_file(&unit, Path::new(SYSTEM_CORE)).is_err());
        fs::write(&unit, "")?;
        assert!(
            check_file(&unit, core)
                .unwrap_err()
                .to_string()
                .contains("masked")
        );
        fs::remove_file(&unit)?;
        std::os::unix::fs::symlink("/dev/null", &unit)?;
        assert!(
            check_file(&unit, core)
                .unwrap_err()
                .to_string()
                .contains("masked")
        );
        let home = Path::new("/home/test");
        check_home(r#"{"HOME":"/home/test"}"#, home)?;
        check_home(
            r#"{"HOME":"/home/with space"}"#,
            Path::new("/home/with space"),
        )?;
        for invalid in [
            r#"{"HOME":"/other"}"#,
            r#"{"HOME":"/home/test","MCB_SESSION":"private-value"}"#,
            "{}",
            "",
        ] {
            assert!(
                !check_home(invalid, home)
                    .unwrap_err()
                    .to_string()
                    .contains("private-value")
            );
        }
        Ok(())
    }
}
