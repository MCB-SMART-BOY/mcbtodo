use std::{
    fs,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use super::{RUST_OS_PROJECT, Smoke, path_arg, poll};

const RUN: &str = "40000000-0000-4000-8000-000000000038";
// UUIDv5 in namespace RUN with name mcbtodo.workflow.effect/task.create.v2/1/create.
const EFFECT: &str = "95a5715e-51ee-5f81-a29d-38e7182e95da";
const CASES: [(&str, bool, bool, &str); 6] = [
    ("before-intent", false, false, "published"),
    ("after-intent", false, false, "published"),
    ("before-vault-visible", false, true, "published"),
    ("after-vault-visible", true, false, "reconciled"),
    ("before-receipt", true, false, "reconciled"),
    ("after-receipt", true, false, "published"),
];

pub(crate) fn run(root: &Path, bin_dir: &Path) -> Result<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    let temp = tempfile::tempdir()?;
    for (phase, visible, staged, observation) in CASES {
        let case = temp.path().join(phase);
        let (smoke, revision, task) = crash(root, bin_dir, &case, phase)?;
        ensure!(task.is_file() == visible && stage_path(&task).is_file() == staged);
        let prior_bytes = visible.then(|| fs::read(&task)).transpose()?;
        let restored = restore(&smoke, &case)?;
        let original_receipt = verify(
            &smoke,
            &revision,
            &task,
            observation,
            prior_bytes.as_deref(),
        )?;
        let restored_task = task_path(&restored);
        let restored_receipt = verify(
            &restored,
            &revision,
            &restored_task,
            observation,
            prior_bytes.as_deref(),
        )?;
        ensure!(fs::read(task)? == fs::read(restored_task)?);
        if phase == "after-receipt" {
            ensure!(
                original_receipt == restored_receipt,
                "committed receipt changed"
            );
        }
        println!(
            "{phase}: exactly one Task and one receipt after restart and restore ({observation})"
        );
    }
    for conflict in [
        "edited-task",
        "deleted-task",
        "moved-task",
        "edited-project",
        "occupied-destination",
    ] {
        let case = temp.path().join(conflict);
        let phase = if matches!(conflict, "edited-project" | "occupied-destination") {
            "before-vault-visible"
        } else {
            "after-vault-visible"
        };
        let (smoke, revision, task) = crash(root, bin_dir, &case, phase)?;
        let project = task.parent().unwrap().parent().unwrap().join("project.md");
        let moved = task.with_file_name("manually-moved.md");
        let edited = match conflict {
            "deleted-task" => {
                fs::remove_file(&task)?;
                None
            }
            "moved-task" => {
                fs::rename(&task, &moved)?;
                Some(moved)
            }
            "occupied-destination" => {
                fs::copy(stage_path(&task), &task)?;
                Some(task.clone())
            }
            name => {
                let path = if name == "edited-task" {
                    task.clone()
                } else {
                    project
                };
                fs::write(
                    &path,
                    format!("{}\nManual edit.\n", fs::read_to_string(&path)?),
                )?;
                Some(path)
            }
        };
        let before = edited.as_deref().map(fs::read).transpose()?;
        let daemon = smoke.start_daemon()?;
        let unknown = smoke.await_run(RUN, "outcome_unknown")?;
        ensure!(
            unknown["step_count"] == 1
                && unknown["detail"]
                    .as_str()
                    .is_some_and(|d| d.contains(EFFECT))
        );
        ensure!(smoke.json(&["workflow", "run", &revision, "--run-id", RUN])? == unknown);
        ensure!(task.exists() == matches!(conflict, "edited-task" | "occupied-destination"));
        ensure!(before == edited.as_deref().map(fs::read).transpose()?);
        drop(daemon);
        let restored = restore(&smoke, &case)?;
        let _original_daemon = smoke.start_daemon()?;
        let _restored_daemon = restored.start_daemon()?;
        ensure!(smoke.json(&["workflow", "inspect", RUN])? == unknown);
        ensure!(restored.json(&["workflow", "inspect", RUN])? == unknown);
        println!("{conflict}: outcome_unknown, preserved manual changes and did not replay");
    }
    Ok(())
}

fn crash<'a>(
    root: &Path,
    bin_dir: &'a Path,
    case: &Path,
    phase: &str,
) -> Result<(Smoke<'a>, String, PathBuf)> {
    let workspace = case.join("workspace");
    fs::create_dir_all(&workspace)?;
    let smoke = Smoke::with_fixture(root, bin_dir, &workspace)?;
    let draft = root.join("tests/fixtures/workflow-effect-receipts/graph.yaml");
    let publish = ["workflow", "publish", path_arg(&draft)?];
    let revision = smoke.cli(&publish)?.trim().to_owned();
    ensure!(smoke.cli(&publish)?.trim() == revision);
    let mut command = smoke.command("mcbtodo");
    command.arg("serve");
    command.env("MCBTODO_TEST_EFFECT_CRASH", phase);
    let mut daemon = smoke.start_daemon_command(&mut command)?;
    smoke.cli(&["workflow", "run", &revision, "--run-id", RUN])?;
    poll(&format!("Daemon crash at {phase}"), || {
        let Some(status) = daemon.0.try_wait()? else {
            return Ok(false);
        };
        ensure!(status.signal() == Some(6), "expected SIGABRT, got {status}");
        Ok(true)
    })?;
    let task = task_path(&smoke);
    Ok((smoke, revision, task))
}

fn task_path(smoke: &Smoke<'_>) -> PathBuf {
    smoke
        .paths()
        .vault_root()
        .join(format!("projects/rust-os/tasks/{EFFECT}.md"))
}

fn stage_path(task: &Path) -> PathBuf {
    task.with_file_name(format!(".mcbtodo-effect-{EFFECT}.stage"))
}

fn restore<'a>(smoke: &Smoke<'a>, case: &Path) -> Result<Smoke<'a>> {
    let bundle = case.join("backup");
    let restored = Smoke {
        bin_dir: smoke.bin_dir,
        home: case.join("restored"),
    };
    smoke.cli(&["backup", path_arg(&bundle)?])?;
    smoke.cli(&["restore", path_arg(&bundle)?, path_arg(&restored.home)?])?;
    restored.cli(&["resume-automation", "--confirm"])?;
    ensure!(stage_path(&task_path(smoke)).is_file() == stage_path(&task_path(&restored)).is_file());
    Ok(restored)
}

fn verify(
    smoke: &Smoke<'_>,
    revision: &str,
    task: &Path,
    observation: &str,
    prior: Option<&[u8]>,
) -> Result<serde_json::Value> {
    let daemon = smoke.start_daemon()?;
    let run = smoke.await_run(RUN, "succeeded")?;
    ensure!(run["step_count"] == 3);
    let trace = smoke.json(&["workflow", "trace", RUN, "1"])?;
    ensure!(trace["trace"]["node"] == "create" && trace["trace"]["status"] == "succeeded");
    let receipt = smoke.json(&["workflow", "artifact", RUN, "1"])?;
    let bytes = fs::read(task)?;
    ensure!(
        receipt["effect_id"] == EFFECT
            && receipt["task_id"] == EFFECT
            && receipt["project_id"] == RUST_OS_PROJECT
            && receipt["observation"] == observation
            && receipt["document_sha256"] == hex::encode(Sha256::digest(&bytes))
            && !stage_path(task).exists()
            && prior.is_none_or(|prior| prior == bytes),
        "unexpected Task or receipt after recovery: {receipt}"
    );
    let tasks = fs::read_dir(task.parent().context("Task path has no parent")?)?
        .collect::<std::io::Result<Vec<_>>>()?;
    let matches = tasks
        .iter()
        .filter(|entry| {
            fs::read_to_string(entry.path())
                .is_ok_and(|source| source.contains("# Task effect recovery ✓"))
        })
        .count();
    ensure!(matches == 1);
    ensure!(smoke.cli(&["workflow", "artifact", RUN, "0"])? == "Persisted prefix");
    ensure!(smoke.cli(&["workflow", "artifact", RUN, "2"])? == "Published once");
    drop(daemon);
    let _restarted = smoke.start_daemon()?;
    ensure!(smoke.json(&["workflow", "run", revision, "--run-id", RUN])? == run);
    ensure!(smoke.json(&["workflow", "artifact", RUN, "1"])? == receipt);
    ensure!(fs::read(task)? == bytes);
    Ok(receipt)
}
