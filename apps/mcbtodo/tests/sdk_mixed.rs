//! Exercise trusted external binaries against one SDK and an isolated workspace.
#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use anyhow::{Context, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::Value;
use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn isolated(core: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(core);
    cmd.current_dir(home).env_clear().env("HOME", home);
    cmd
}

fn start(service: &Path, paths: &WorkspacePaths) -> Result<Service> {
    let mut owner = Service(isolated(service, paths.home_dir()).arg("serve").spawn()?);
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(paths.socket_path()).is_err() {
        ensure!(
            owner.0.try_wait()?.is_none(),
            "service stopped during startup"
        );
        ensure!(Instant::now() < deadline, "service not ready");
        thread::sleep(Duration::from_millis(10));
    }
    Ok(owner)
}

fn exercise(service: &Path, foreign: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let socket = paths.socket_path();
    let command = |core: &Path| isolated(core, home.path());
    let query = |args: &[&str]| -> Result<Value> {
        let out = command(service).arg("workspace").args(args).output()?;
        ensure!(out.status.success(), "{args:?} failed: {out:?}");
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let before = query(&["init", "Mixed"])?;
    let mut owner = start(service, &paths)?;
    let request = query(&["add", "One", "--prepare"])?;
    let key = request["request_id"]
        .as_str()
        .context("missing request key")?;
    let apply = |core: &Path| -> Result<Output> {
        let mut child = command(core)
            .args(["workspace", "apply"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&request)?)?;
        Ok(child.wait_with_output()?)
    };
    // Exercise the actual CLI and, separately, a raw IPC submission so a
    // rejected capabilities probe cannot hide a service accepting old writes.
    let rejected = apply(foreign)?;
    ensure!(!rejected.status.success() && rejected.stdout.is_empty());
    ensure!(String::from_utf8(rejected.stderr)?.contains(key));
    if foreign == Path::new(env!("CARGO_BIN_EXE_mcbtodo")) {
        use mcbtodo_domain::workspace::service::Command as Operation;
        use mcbtodo_protocol::workspace::{Access, request_as};
        let root = paths.vault_root().canonicalize()?;
        let submitted = request_as(
            &socket,
            &root,
            None,
            &Access::local("cli"),
            Operation::Apply(serde_json::from_value(request.clone())?),
        );
        ensure!(submitted.is_err());
    }
    ensure!(owner.0.try_wait()?.is_none());
    let status = query(&["status"])?;
    assert_eq!(status["head"], before);
    assert_eq!(status["published"], 0);
    assert_eq!(query(&["show"])?["items"].as_array().unwrap().len(), 0);
    let missing = command(service)
        .args(["workspace", "receipt", key])
        .output()?;
    ensure!(!missing.status.success() && missing.stdout.is_empty());
    // A same-protocol control proves the rejected operation was well formed.
    let accepted = apply(service)?;
    ensure!(accepted.status.success(), "{accepted:?}");
    let receipt: Value = serde_json::from_slice(&accepted.stdout)?;
    assert_eq!(receipt["request_id"], key);
    assert_eq!(receipt["cursor"]["seq"], 1);
    assert_eq!(query(&["status"])?["published"], 1);
    assert_eq!(query(&["receipt", key])?, receipt);
    Ok(())
}

#[test]
#[ignore = "set MCB_INCOMPATIBLE_CORE to an absolute path to a trusted mcbtodo using an incompatible workspace protocol"]
fn clients_cannot_write_across_workspace_protocols() -> Result<()> {
    let old = PathBuf::from(
        std::env::var_os("MCB_INCOMPATIBLE_CORE").context("missing MCB_INCOMPATIBLE_CORE")?,
    );
    ensure!(
        old.is_absolute() && old.is_file(),
        "expected an absolute path to a core with a different protocol"
    );
    let new = Path::new(env!("CARGO_BIN_EXE_mcbtodo"));
    exercise(&old, new).context("current client on incompatible server")?;
    exercise(new, &old).context("incompatible client on current server")?;
    Ok(())
}

#[test]
#[ignore = "set MCB_COMPATIBLE_CORE to a different release with the same workspace protocol"]
fn compatible_core_release_preserves_sdk_session_and_receipts() -> Result<()> {
    use mcbtodo_client::{Credentials, DailyAction, SubmitOutcome, TimeZone, host};

    let next = PathBuf::from(
        std::env::var_os("MCB_COMPATIBLE_CORE").context("missing MCB_COMPATIBLE_CORE")?,
    );
    ensure!(next.is_absolute() && next.is_file());
    ensure!(std::env::var_os("MCB_SESSION").is_none());
    let current = Path::new(env!("CARGO_BIN_EXE_mcbtodo"));
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let probe = isolated(&next, home.path()).arg("--build-info").output()?;
    ensure!(probe.status.success());
    let info: Value = serde_json::from_slice(&probe.stdout)?;
    ensure!(info["program"] == "mcbtodo");
    ensure!(info["version"].as_str().context("missing version")? != env!("CARGO_PKG_VERSION"));
    ensure!(info["workspace_ipc"] == mcbtodo_client::WORKSPACE_IPC);
    ensure!(info["workspace_contract"] == mcbtodo_client::WORKSPACE_CONTRACT);

    let init = isolated(current, home.path())
        .args(["workspace", "init", "Upgrade"])
        .output()?;
    ensure!(init.status.success(), "{init:?}");
    let connect = || host::connect(&paths, None, Credentials::from_env()?);
    let owner = start(current, &paths)?;
    let session = connect()?.session(None)?;
    let create = session.prepare_daily(
        session.identity()?.cursor(),
        TimeZone::UTC,
        [DailyAction::Add {
            title: "One".into(),
        }],
    )?;
    let SubmitOutcome::Acknowledged(first) = session.submit(&create) else {
        anyhow::bail!("creation was not acknowledged")
    };
    drop(owner);

    // Keep the same SDK session through a service replacement. An original
    // request must resolve to its old receipt without a second creation.
    let _replacement = start(&next, &paths)?;
    let fresh = connect()?;
    assert_eq!(fresh.capabilities().build(), info["version"]);
    assert_eq!(session.reconcile(&create.pending())?, first);
    let SubmitOutcome::Acknowledged(retry) = session.submit(&create) else {
        anyhow::bail!("retry was not acknowledged")
    };
    assert_eq!(retry, first);
    let done = session.prepare_daily(
        first.cursor(),
        TimeZone::UTC,
        [DailyAction::Complete(first.created()[0])],
    )?;
    let SubmitOutcome::Acknowledged(second) = session.submit(&done) else {
        anyhow::bail!("completion was not acknowledged")
    };
    assert_eq!(second.cursor().sequence(), 2);
    assert_eq!(fresh.session(None)?.reconcile(&done.pending())?, second);
    Ok(())
}
