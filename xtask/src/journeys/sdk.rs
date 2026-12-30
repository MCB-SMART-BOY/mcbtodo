//! Compile the independent one-dependency example in its own Cargo workspace.
//! Only public program operations create fixture data.
use super::*;
use crate::engineering::{cargo, run, target};
use std::{
    io,
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
};

/// Relay opaque bytes, dropping the third response after the real daemon
/// closes the connection. The first two are the handshake and Whoami.
/// No protocol imports, alternate write paths or production fault hooks.
fn drop_write_reply(ws: &Workspace) -> Result<thread::JoinHandle<Result<()>>> {
    let real = ws.paths.socket_path();
    let proxy = ws.paths.home_dir().join("loss.sock");
    fs::copy(real.with_extension("owner"), proxy.with_extension("owner"))?;
    let listener = UnixListener::bind(proxy)?;
    listener.set_nonblocking(true)?;
    Ok(thread::spawn(move || {
        for drop_reply in [false, false, true] {
            let deadline = Instant::now() + Duration::from_secs(30);
            let (mut client, _) = loop {
                match listener.accept() {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        ensure!(
                            Instant::now() < deadline,
                            "SDK fixture did not reach the proxy"
                        );
                        thread::sleep(Duration::from_millis(5));
                    }
                    other => break other?,
                }
            };
            let mut service = UnixStream::connect(&real)?;
            let mut input = client.try_clone()?;
            let mut output = service.try_clone()?;
            let forward = thread::spawn(move || io::copy(&mut input, &mut output));
            service.set_read_timeout(Some(Duration::from_secs(10)))?;
            let bytes = if drop_reply {
                io::copy(&mut service, &mut io::sink())?
            } else {
                io::copy(&mut service, &mut client)?
            };
            client.shutdown(Shutdown::Both)?;
            ensure!(bytes > 0 && forward.join().expect("forwarding request")? > 0);
        }
        Ok(())
    }))
}

pub(crate) fn sdk(root: &Path, bin: &Path) -> Result<()> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let outside = scratch.path().join("consumer");
    let source = root.join("examples/sdk-daily");
    for file in ["src/main.rs", "tests/roundtrip.rs", "Cargo.lock"] {
        let dest = outside.join(file);
        fs::create_dir_all(dest.parent().context("consumer directory")?)?;
        fs::copy(source.join(file), dest)?;
    }
    let mut manifest: toml::Table =
        toml::from_str(&fs::read_to_string(source.join("Cargo.toml"))?)?;
    let deps = manifest
        .get_mut("dependencies")
        .and_then(toml::Value::as_table_mut)
        .context("consumer dependencies")?;
    ensure!(deps.len() == 1 && deps.contains_key("mcbtodo-client"));
    let path = root.join("crates/client").canonicalize()?;
    deps["mcbtodo-client"]["path"] =
        toml::Value::String(path.to_str().context("client path")?.into());
    fs::write(outside.join("Cargo.toml"), toml::to_string(&manifest)?)?;
    exercise(root, bin, &outside)
}

pub(crate) fn exercise(root: &Path, bin: &Path, outside: &Path) -> Result<()> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let artifacts = target(root)?.join("sdk-consumer");
    let run_cargo = || {
        let mut cmd = cargo(outside);
        cmd.env("CARGO_TARGET_DIR", &artifacts)
            .env_remove("MCB_SESSION");
        cmd
    };
    for edges in ["normal", "features"] {
        let out = run_cargo()
            .args(["tree", "--locked", "--prefix", "none", "-e", edges])
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        for line in std::str::from_utf8(&out.stdout)?.lines() {
            let name = line.split_whitespace().next().unwrap_or_default();
            ensure!(
                !matches!(
                    name,
                    "mcbtodo-local"
                        | "mcbtodo-application"
                        | "mcbtodo-vault"
                        | "mcbtodo-storage-sqlite"
                        | "mcbtodo-execution"
                        | "mcbtodo-daemon"
                        | "mcbtodo-worker"
                        | "mcbtodo-tui"
                        | "mcbtodo-agent-codex"
                        | "mcbtodo-agent-omp"
                        | "mcbtodo-agent-opencode"
                        | "mcbtodo-agent-pi"
                        | "tokio"
                        | "rusqlite"
                        | "libsqlite3-sys"
                        | "ureq"
                        | "gpui"
                        | "ratatui"
                        | "crossterm"
                ),
                "unexpected dependency of the default SDK: {name}"
            );
        }
    }
    run(run_cargo().args(["test", "--locked", "--no-run"]))?;
    let home = scratch.path().join("home");
    let ws = Workspace::new(bin, &home)?;
    let init: Value = serde_json::from_str(&ws.cli(&["workspace", "init", "Demo"])?)?;
    let mut service = ws.start()?;
    let root_id = text(&init["root"])?;
    let child: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "Private"])?)?;
    let child = text(&child["created"][0])?;
    ws.cli(&["add", "Draft"])?;
    let b = ws.cli(&["add", "Check", "--after", "Draft", "--ids"])?;
    ws.cli(&["add", "Internal"])?;
    let hidden = ws.cli(&[
        "add", "Hidden", "--after", "Internal", "--to", child, "--ids",
    ])?;
    ws.cli(&["add", "Plan target"])?;
    ws.input(
        &["plan", "draft", "--stdin", "--json"],
        Some(r#"[{"action":"due","target":"Plan target","date":"2027-01-02"}]"#),
    )?;
    shell::account(&ws, root_id, "peer")?;
    let proxy = drop_write_reply(&ws)?;
    run(run_cargo()
        .args(["test", "--locked", "--", "--include-ignored", "--nocapture"])
        .env("MCB_SDK_FIXTURE", &home)
        .env("MCB_SDK_HIDDEN", hidden.trim()))?;
    proxy.join().expect("SDK proxy")?;
    let reopened: Value = serde_json::from_str(&ws.cli(&["workspace", "show"])?)?;
    ensure!(
        list(&reopened["events"])?.len() == 2,
        "expected exactly two completion events"
    );
    ensure!(
        ws.cli(&["next", "--ids"])?.lines().any(|id| id == b.trim()),
        "CLI did not see Check become ready"
    );
    service.stop()?;
    ensure!(
        serde_json::from_str::<Value>(&ws.cli(&["workspace", "show"])?)? == reopened,
        "reopened state differs from SDK decisions"
    );
    println!(
        "SDK journey passed (standalone client, 2 windows, lost reply, review, plans, grants and revocation)"
    );
    Ok(())
}
