//! Disposable, deterministic native WorkItems. All setup is outside timing.
use crate::{
    engineering::{binaries, cargo},
    smoke::Daemon,
};
use anyhow::{Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn id(i: usize) -> String {
    format!("71000000-0000-4000-8000-{i:012}")
}

fn generate(paths: &WorkspacePaths, units: usize) -> Result<()> {
    paths.initialize()?;
    let directory = paths.vault_root().join("work-items");
    fs::create_dir(&directory)?;
    for i in 0..units {
        // One ready item due today, an overdue prerequisite, its blocked
        // successor due tomorrow, and a completed item. Never round up units.
        let (day, status) = match i % 4 {
            0 => (5, "todo"),
            1 => (4, "todo"),
            2 => (6, "todo"),
            _ => (5, "completed"),
        };
        let extra = if i % 4 == 2 {
            format!("depends_on: [{}]\n", id(i - 1))
        } else if i.is_multiple_of(7) {
            "tags: [needle]\n".to_owned()
        } else {
            String::new()
        };
        let id = id(i);
        fs::write(
            directory.join(format!("{id}.md")),
            format!(
                "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: {status}\ndeadline: {{kind: date, value: 2027-02-{day:02}}}\n{extra}---\n\n# Work {i:06}\n"
            ),
        )?;
    }
    Ok(())
}

pub(crate) fn run(root: &Path, units: usize, samples: usize) -> Result<()> {
    ensure!(
        (8..=100_000).contains(&units) && samples > 0,
        "expected 8..=100000 work items and at least one sample"
    );
    let bin = binaries(root, None, true)?;
    let temp = tempfile::Builder::new()
        .prefix("mcb-query-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let home = temp.path().canonicalize()?;
    let paths = WorkspacePaths::from_home(home.clone());
    generate(&paths, units)?;
    let mut daemon = Daemon(
        Command::new(bin.join("mcbtodo"))
            .arg("serve")
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env("TZ", "UTC")
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !paths.socket_path().exists() {
        ensure!(
            daemon.0.try_wait()?.is_none(),
            "service exited during work query startup"
        );
        ensure!(
            Instant::now() < deadline,
            "work query socket startup timed out"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let status = cargo(root)
        .args([
            "run",
            "--release",
            "--locked",
            "-p",
            "mcbtodo-client",
            "--features",
            "markdown-local",
            "--example",
            "bench_work_query_section18",
            "--",
        ])
        .arg(bin.join("mcbtodo"))
        .arg(&home)
        .arg(units.to_string())
        .arg(samples.to_string())
        .status()?;
    ensure!(
        status.success(),
        "native work query benchmark failed ({status})"
    );
    daemon.stop()
}
