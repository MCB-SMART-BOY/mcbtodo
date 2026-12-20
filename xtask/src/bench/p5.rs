//! Compare trusted Linux release directories using the same public CLI fixture
//! and the worker protocol shared by the two releases. Emit raw JSONL.
use std::{
    fs,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use mcbtodo_protocol::worker::{
    self, AttemptIdentity, DaemonMessage, ScriptRunner, WorkerJob, WorkerMessage, WorkerOutcome,
};
use serde_json::{Value, json};

use crate::{
    engineering::digest,
    journeys::{Workspace, private_dir, seed_resident},
    smoke::{Daemon, poll},
};

pub(super) fn run(legacy: &Path, current: &Path, cold_dir: &Path, samples: usize) -> Result<()> {
    ensure!(samples > 0, "samples must be positive");
    let mut releases = [("legacy", legacy), ("current", current)];
    for (label, bin) in releases {
        let mut programs = vec!["mcbtodo"];
        if label == "legacy" {
            programs.extend(["mcb", "mcbtodo-daemon", "mcbtodo-worker"]);
        }
        for name in programs {
            let file = bin.join(name);
            let output = Command::new("readelf")
                .env("LC_ALL", "C")
                .arg("-d")
                .arg(&file)
                .output()?;
            ensure!(
                output.status.success(),
                "readelf failed for {}",
                file.display()
            );
            let dynamic = String::from_utf8(output.stdout)?;
            let needed: Vec<_> = dynamic
                .lines()
                .filter(|line| line.contains("(NEEDED)"))
                .filter_map(|line| line.split_once('[')?.1.strip_suffix(']'))
                .collect();
            println!(
                "{}",
                json!({"kind":"binary","release":label,"name":name,
                "bytes":file.metadata()?.len(),"sha256":digest(&file)?,"needed":needed})
            );
        }
    }
    for sample in 1..=samples {
        for (label, bin) in releases {
            let legacy = label == "legacy";
            let record = |mut row: Value| {
                row["sample"] = sample.into();
                row["release"] = label.into();
                println!("{row}");
            };
            record(startup(bin, cold_dir)?);
            record(sandbox(bin, legacy)?);
            for offset in 0..4 {
                let case = (sample - 1 + offset) % 4;
                let items = if case < 2 { 3 } else { 3073 };
                record(workspace(bin, legacy, items, case % 2 == 1)?);
            }
        }
        releases.reverse();
    }
    Ok(())
}

// Only the private executable is cold. Shared libraries, filesystem metadata
// and hardware caches are left alone. Verify eviction instead of assuming that
// POSIX_FADV_DONTNEED worked (in particular, it won't work on tmpfs).
fn startup(bin: &Path, cold_dir: &Path) -> Result<Value> {
    let scratch = private_dir(cold_dir)?;
    let file = scratch.path().join("mcbtodo");
    fs::copy(bin.join("mcbtodo"), &file)?;
    let fd = fs::File::open(&file)?;
    fd.sync_all()?;
    rustix::fs::fadvise(&fd, 0, None, rustix::fs::Advice::DontNeed)?;
    let pages = Command::new("fincore")
        .args(["-n", "-o", "PAGES"])
        .arg(&file)
        .output()?;
    ensure!(
        pages.status.success() && String::from_utf8(pages.stdout)?.trim() == "0",
        "cold executable still resident; use a disk-backed --cold-dir and util-linux fincore"
    );
    let ws = Workspace::new(scratch.path(), scratch.path())?;
    let version = || -> Result<_> {
        let start = Instant::now();
        let reply = ws.cli(&["--version"])?;
        Ok((reply, start.elapsed().as_nanos()))
    };
    let (a, cold_ns) = version()?;
    let (b, warm_ns) = version()?;
    ensure!(
        a.starts_with("mcbtodo ") && a == b,
        "unexpected --version reply"
    );
    Ok(json!({"kind":"startup","version":a.trim(),"cold_ns":cold_ns,"warm_ns":warm_ns}))
}

fn workspace(bin: &Path, legacy: bool, items: usize, live: bool) -> Result<Value> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let ws = Workspace::new(bin, scratch.path())?;
    let (prerequisite, successor) = seed_resident(&ws, items)?;
    let owner = if live {
        let mut command = ws.command(if legacy { "mcbtodo-daemon" } else { "mcbtodo" });
        if !legacy {
            command.arg("serve");
        }
        let mut daemon = Daemon(command.stdout(Stdio::null()).spawn()?);
        poll("release service", || {
            ensure!(
                daemon.0.try_wait()?.is_none(),
                "service exited during startup"
            );
            Ok(ws.paths.socket_path().try_exists()?)
        })?;
        Some(daemon)
    } else {
        None
    };
    let measure = |args: &[&str]| -> Result<(Value, u128)> {
        let start = Instant::now();
        let reply = ws.cli(args)?;
        let elapsed = start.elapsed().as_nanos();
        Ok((serde_json::from_str(&reply)?, elapsed))
    };
    let query = ["today", "--date", "2026-12-19", "--json"];
    let (first, first_ns) = measure(&query)?;
    let (hot, hot_ns) = measure(&query)?;
    ensure!(
        hot == first
            && hot["rows"][0]["ready"] == false
            && hot["rows"][0]["item"]["id"] == successor,
        "expected blocked work"
    );
    // No CLI processes remain at this point. Read both values from one snapshot.
    let mut row =
        json!({"kind":"workspace","items":items,"live":live,"first_ns":first_ns,"hot_ns":hot_ns});
    if let Some(daemon) = &owner {
        let stats = fs::read_to_string(format!("/proc/{}/smaps_rollup", daemon.0.id()))?;
        for (name, field) in [("Rss:", "rss_kib"), ("Pss:", "pss_kib")] {
            let value = stats
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|tail| tail.split_whitespace().next())
                .context("missing service memory")?;
            row[field] = value.parse::<u64>()?.into();
        }
    }
    // A CLI fallback must not be counted as a successful resident measurement.
    let (receipt, done_ns) = measure(&["done", &prerequisite, "--json"])?;
    let (today, today_ns) = measure(&query)?;
    let (status, _) = measure(&["workspace", "status"])?;
    ensure!(
        receipt["unlocked"] == json!([successor])
            && receipt["cursor"]["seq"] == 2
            && today["cursor"] == receipt["cursor"]
            && today["rows"][0]["ready"] == true
            && today["rows"][0]["item"]["id"] == successor
            && status["published"] == u64::from(live),
        "unexpected workspace state after completion (resident={live})"
    );
    row["done_ns"] = json!(done_ns);
    row["today_ns"] = json!(today_ns);
    Ok(row)
}

fn sandbox(bin: &Path, legacy: bool) -> Result<Value> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let ws = Workspace::new(bin, scratch.path())?;
    ws.paths.prepare_state()?;
    let identity = AttemptIdentity {
        run_id: "60000000-0000-4000-9000-000000000001".parse()?,
        revision: "a".repeat(64),
        node: "measure".into(),
        attempt_id: "60000000-0000-4000-9000-000000000002".parse()?,
        epoch: 1,
        expected_step: 1,
    };
    let prepare = DaemonMessage::Prepare {
        identity: identity.clone(),
        job: WorkerJob::Script {
            source: br#"printf '{"answer":42}' > "$PROD_OUTPUT_JSON""#.to_vec(),
            runner: ScriptRunner::Bash,
            timeout_seconds: 10,
            inputs: Default::default(),
            executable: None,
        },
    };
    let start = DaemonMessage::Start {
        identity: identity.clone(),
    };
    let mut cmd = ws.command(if legacy { "mcbtodo-worker" } else { "mcbtodo" });
    if !legacy {
        cmd.arg("--internal-worker");
    }
    cmd.env("MCBTODO_PARENT_PID", std::process::id().to_string())
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let spawned = Instant::now();
    let mut child = Daemon(cmd.spawn()?);
    let mut input = child.0.stdin.take().context("worker stdin")?;
    let mut output = child.0.stdout.take().context("worker stdout")?;
    worker::write(&mut input, &prepare)?;
    let ready = worker::read::<WorkerMessage>(&mut output)?;
    let ready_ns = spawned.elapsed().as_nanos();
    ensure!(
        matches!(&ready, WorkerMessage::Ready {identity: got} if got == &identity),
        "unexpected Ready reply"
    );
    let started = Instant::now();
    worker::write(&mut input, &start)?;
    let result = worker::read::<WorkerMessage>(&mut output)?;
    let finished = Instant::now();
    ensure!(
        matches!(&result, WorkerMessage::Result {
        identity: got, outcome: WorkerOutcome::Succeeded {outputs}, artifact: Some(_)
    } if got == &identity && outputs.get("answer") == Some(&json!(42))),
        "unexpected sandbox result: {result:?}"
    );
    ensure!(child.0.wait()?.success(), "worker exit failed");
    Ok(
        json!({"kind":"worker","ready_ns":ready_ns,"start_to_result_ns":(finished-started).as_nanos(),
        "spawn_to_result_ns":(finished-spawned).as_nanos()}),
    )
}
