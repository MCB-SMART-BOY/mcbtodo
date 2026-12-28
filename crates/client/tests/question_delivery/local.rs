//! Shared disposable resident for SDK question and native project tests.
use anyhow::{Result, ensure};
use mcbtodo_client::{desk::Desk, host::WorkspacePaths};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    thread,
    time::{Duration, Instant},
};

pub(super) struct Resident(std::process::Child);
impl Drop for Resident {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn local_agent() -> Result<(Desk, Resident, WorkspacePaths, tempfile::TempDir)> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.vault_root();
    // Start an isolated resident directly. Never inspect, replace or use
    // the host's installed systemd unit or a user's persistent workspace.
    let core =
        std::path::PathBuf::from(std::env::var_os("MCB_RUNTIME_DIR").unwrap()).join("mcbtodo");
    let launch = || {
        let mut child = std::process::Command::new(&core);
        child
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin")
            .env("TZ", "UTC")
            .stdout(std::process::Stdio::null());
        child
    };
    ensure!(
        launch()
            .args(["workspace", "init", "问答交付"])
            .status()?
            .success()
    );
    let mut resident = Resident(launch().arg("serve").spawn()?);
    let zone = chrono_tz::UTC;
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut desk = loop {
        match Desk::open(&paths, root.clone(), zone, None) {
            Ok(d) => break d,
            Err(e) if resident.0.try_wait()?.is_some() || Instant::now() >= deadline => {
                return Err(e);
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    };
    let config = paths.config_path().with_file_name("shell-agents.toml");
    let dir = config.parent().unwrap();
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let program = dir.join("local-fixture");
    fs::write(
        &program,
        r#"#!/usr/bin/bash
set -eu
dir=${0%/*}
/usr/bin/cat >> "$dir/inputs"
if [[ -f "$dir/lost" ]]; then exit 1; fi
while [[ ! -f "$dir/release" ]]; do /usr/bin/sleep .05; done
if [[ -f "$dir/suggestion" ]]; then /usr/bin/cat "$dir/suggestion"; exit 0; fi
printf '%s\n' '{"message":"private answer"}'
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    fs::write(
        &config,
        format!(
            "[agents.fixture]\nprogram = {}\ntimeout_ms = 12000\n",
            serde_json::json!(program)
        ),
    )?;
    desk.send("/agent fixture")?;
    Ok((desk, resident, paths, home))
}
