//! Exercise both directions against a separately built, trusted IPC v2 core.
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

fn exercise(service: &Path, foreign: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let socket = WorkspacePaths::from_home(home.path().into()).socket_path();
    let command = |core: &Path| {
        let mut cmd = Command::new(core);
        cmd.current_dir(home.path())
            .env_clear()
            .env("HOME", home.path());
        cmd
    };
    let query = |args: &[&str]| -> Result<Value> {
        let out = command(service).arg("workspace").args(args).output()?;
        ensure!(out.status.success(), "{args:?} failed: {out:?}");
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let before = query(&["init", "Mixed"])?;
    let mut owner = Service(command(service).arg("serve").spawn()?);
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        ensure!(
            owner.0.try_wait()?.is_none(),
            "service stopped during startup"
        );
        ensure!(Instant::now() < deadline, "service not ready");
        thread::sleep(Duration::from_millis(10));
    }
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
    // Exercise the actual CLI and, separately, a raw v3 submission so a
    // rejected capabilities probe cannot hide a service accepting old writes.
    let rejected = apply(foreign)?;
    ensure!(!rejected.status.success() && rejected.stdout.is_empty());
    ensure!(String::from_utf8(rejected.stderr)?.contains(key));
    if foreign == Path::new(env!("CARGO_BIN_EXE_mcbtodo")) {
        use mcbtodo_domain::workspace::service::Command as Operation;
        use mcbtodo_protocol::workspace::{Access, request_as};
        let root = WorkspacePaths::from_home(home.path().into())
            .vault_root()
            .canonicalize()?;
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
    // A same-version control proves the rejected operation was well formed.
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
#[ignore = "set MCB_P1_BINARY to an absolute path to a trusted IPC v2 mcbtodo"]
fn older_and_newer_clients_cannot_write_across_versions() -> Result<()> {
    let old = PathBuf::from(std::env::var_os("MCB_P1_BINARY").context("missing MCB_P1_BINARY")?);
    ensure!(
        old.is_absolute() && old.is_file(),
        "expected an absolute IPC v2 binary path"
    );
    let new = Path::new(env!("CARGO_BIN_EXE_mcbtodo"));
    exercise(&old, new).context("v3 client on v2 server")?;
    exercise(new, &old).context("v2 client on v3 server")?;
    Ok(())
}
