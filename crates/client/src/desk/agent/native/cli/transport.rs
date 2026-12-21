//! Per-turn endpoint for the stock CLI. Only a synthetic workspace marker and
//! a disposable admission secret cross the sandbox boundary. The parent
//! independently authorizes every command against the live desk session.
use anyhow::Result;
use chrono_tz::Tz;
use mcbtodo_domain::{Id, workspace::service::Command};
use mcbtodo_platform::{
    WorkspacePaths, local_transport::UnixSocketConnection, workspace::WORKSPACE_DIR,
};
use mcbtodo_protocol::workspace::{self, Failure, FailureCode};
use rustix::fs::{CWD, Mode, OFlags, mkfifoat, open};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const MOUNT: &str = "/run/mcbtodo";
const TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_LIMIT: u64 = 1024 * 1024;

pub(super) struct Transport {
    home: TempDir,
    listener: UnixListener,
    failures: fs::File,
    key: String,
    zone: Tz,
}

impl Transport {
    pub(super) fn new(zone: Tz) -> Result<Self> {
        Self::prepare(zone, install_core)
    }

    fn prepare(zone: Tz, install: impl FnOnce(&WorkspacePaths) -> Result<()>) -> Result<Self> {
        // Never resolve a mount target through the agent's mutable /home.
        let home = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        install(&paths)?;
        let bin = home.path().join("bin");
        fs::create_dir(&bin)?;
        // A shell pipeline can report only its final exit code. The wrapper
        // also reports failures here. The read-only mount and write-only FIFO
        // give the sandbox no way to clear a failure or certify a success.
        let fifo = home.path().join("failed");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR)?;
        let failures = open(
            &fifo,
            OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        fs::set_permissions(&fifo, fs::Permissions::from_mode(0o200))?;
        let script = bin.join("mcbtodo");
        fs::write(
            &script,
            format!(
                r#"#!/usr/bin/sh
failed() {{ printf x > {MOUNT}/failed; exit "$1"; }}
for arg do
    case "$arg" in
        --vault|--vault=*|--scope|--scope=*|--timezone|--timezone=*) echo "Agent CLI uses the current workspace, scope and timezone" >&2; failed 2 ;;
        --) break ;;
    esac
done
/usr/bin/env -i HOME={MOUNT} PATH=/usr/bin:/bin LANG=C.UTF-8 TZ={zone} {MOUNT}/mcbtodo "$@" || failed "$?"
"#
            ),
        )?;
        fs::set_permissions(script, fs::Permissions::from_mode(0o500))?;

        let socket = paths.socket_path();
        let key = workspace::secret();
        paths.write_state_file(&socket.with_extension("owner"), key.as_bytes())?;
        fs::create_dir_all(paths.vault_root().join(WORKSPACE_DIR))?;
        let listener = UnixListener::bind(socket)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            home,
            listener,
            failures,
            key,
            zone,
        })
    }

    pub(super) fn mount(&self, command: &mut std::process::Command) -> Result<()> {
        command
            .arg("--ro-bind")
            .arg(self.home.path())
            .arg(MOUNT)
            .args(["--setenv", "PATH"])
            .arg(format!("{MOUNT}/bin:/usr/bin:/bin"))
            .args(["--setenv", "TZ", self.zone.name()]);
        Ok(())
    }

    pub(super) fn failed(&self) -> Result<bool> {
        match (&self.failures).read(&mut [0; 4096]) {
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(false),
            result => Ok(result? != 0),
        }
    }

    pub(super) fn accept(&self, root: Id, epoch: Id) -> Result<Option<(UnixStream, Command)>> {
        let (mut socket, _) = match self.listener.accept() {
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
            other => other?,
        };
        if rustix::net::sockopt::socket_peercred(&socket)?.uid != rustix::process::geteuid() {
            return Ok(None);
        }
        // A trickle of bytes must not indefinitely stall cancellation.
        let cancel = AtomicBool::new(false);
        let reader = UnixSocketConnection::from_accepted(
            socket.try_clone()?,
            Instant::now() + TIMEOUT,
            &cancel,
        )?;
        let paths = WorkspacePaths::from_home(Path::new(MOUNT).to_owned());
        let request = workspace::read_authorized(
            &mut reader.take(REQUEST_LIMIT),
            &paths.vault_root(),
            (root, epoch),
            &self.key,
        );
        // The cloned descriptor shared O_NONBLOCK with the reply socket.
        socket.set_nonblocking(false)?;
        socket.set_write_timeout(Some(TIMEOUT))?;
        let failure = match request {
            Ok((caller, command)) if caller.input == "cli" && caller.session.is_none() => {
                return Ok(Some((socket, command)));
            }
            Ok((_, command)) => Failure::rejected(
                FailureCode::Authentication,
                workspace::request_id(&command),
                "expected the session's local CLI",
            ),
            Err(error) => Failure::admission(error),
        };
        let _ = workspace::write_result(&mut socket, Err(failure));
        Ok(None)
    }
}

#[cfg(feature = "host")]
fn install_core(paths: &WorkspacePaths) -> Result<()> {
    // Copy the exact Linux image verified by the host. A bind of its original
    // pathname would both race replacement and reveal that path in mountinfo.
    let core = crate::host::installed()?;
    let image = paths.home_dir().join("mcbtodo");
    fs::copy(core.workspace_command(paths).get_program(), &image)?;
    fs::set_permissions(image, fs::Permissions::from_mode(0o500))?;
    Ok(())
}

#[cfg(not(feature = "host"))]
fn install_core(_: &WorkspacePaths) -> Result<()> {
    anyhow::bail!("Agent CLI 需要启用 host 功能的 mcbtodo 客户端")
}

#[test]
fn only_the_current_bridges_local_cli_is_admitted() -> Result<()> {
    use mcbtodo_protocol::wire;
    use serde_json::json;

    let transport = Transport::prepare(chrono_tz::UTC, |_| Ok(()))?;
    let socket = WorkspacePaths::from_home(transport.home.path().into()).socket_path();
    let root = Id::new_v4();
    let epoch = Id::new_v4();
    let vault = WorkspacePaths::from_home(MOUNT.into()).vault_root();
    let mut call = json!({
        "root": vault.as_os_str().as_encoded_bytes(), "identity": [root, epoch],
        "access": { "input": "cli", "owner": transport.key },
        "operation": Command::Capabilities
    });
    let exchange = |frame: &serde_json::Value| -> Result<_> {
        let mut client = UnixStream::connect(&socket)?;
        wire::write(&mut client, frame)?;
        transport.accept(root, epoch)
    };
    assert!(transport.accept(root, epoch)?.is_none());
    let (reply, command) = exchange(&call)?.unwrap();
    assert_eq!(command, Command::Capabilities);
    assert!(reply.write_timeout()?.is_some());
    call["identity"] = json!([root, Id::new_v4()]);
    assert!(exchange(&call)?.is_none());
    call["identity"] = json!(null);
    call["access"]["input"] = json!("desktop");
    assert!(exchange(&call)?.is_none());
    call["access"] = json!({"input":"cli", "owner":workspace::secret()});
    assert!(exchange(&call)?.is_none());
    call["access"] = json!({"input":"cli", "ticket":{
        "id":Id::new_v4(), "secret":workspace::secret(), "root":root, "epoch":epoch, "scope":root
    }});
    assert!(exchange(&call)?.is_none());
    drop(transport);
    assert!(!socket.exists());
    Ok(())
}

#[test]
#[ignore = "requires Linux bubblewrap and user namespaces"]
fn pipeline_cannot_hide_a_failed_cli() -> Result<()> {
    let transport = Transport::prepare(chrono_tz::UTC, |paths| {
        fs::copy("/usr/bin/false", paths.home_dir().join("mcbtodo"))?;
        Ok(())
    })?;
    let mut command = std::process::Command::new("/usr/bin/bwrap");
    command.env_clear().args([
        "--unshare-all",
        "--cap-drop",
        "ALL",
        "--die-with-parent",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
    ]);
    transport.mount(&mut command)?;
    assert!(!transport.failed()?);
    let status = command
        .args(["--", "/usr/bin/sh", "-c", "mcbtodo inbox --json | cat"])
        .status()?;
    assert!(status.success());
    assert!(transport.failed()?);
    assert!(!transport.failed()?);
    Ok(())
}
