use std::{fs, path::Path};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{RUST_OS_PROJECT, Smoke, copy_fixture, path_arg};

const RUN: &str = "83abff29-9525-4ad6-8d4d-83b0df4c0a89";
const ORIGINAL_REVISION: &str = "5d5dcde33fa5533350f38e66d84c8903bdaf91bd06f72cfc265ba7586af50ef7";
const REJECTED_RUN: &str = "6ed3d663-628e-4c56-a748-48610cd119ef";
const EXTENSION_RUN: &str = "40000000-0000-4000-8000-000000000036";
const MISSING_PROJECT_RUN: &str = "40000000-0000-4000-8000-000000000037";
const MISSING_PROJECT: &str = "10000000-0000-4000-8000-ffffffffffff";
const REPORT: &str = "# 检查 ✓\r\n第二行\n";
const TITLE: &str = "Action Registry smoke Task";

pub(crate) fn run(root: &Path, bin_dir: &Path) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: temp.path().join("home"),
    };
    fs::create_dir(&smoke.home)?;
    smoke.cli(&["init"])?;
    let paths = smoke.paths();
    let vault = paths.vault_root();
    copy_fixture(&root.join("tests/fixtures/vault"), &vault)?;
    let tasks = vault.join("projects/rust-os/tasks");
    let initial_count = fs::read_dir(&tasks)?.count();
    let graph = format!(
        r#"schema: mcbtodo.workflow/v1
id: action-registry-smoke
name: Action Registry CLI smoke
entry: report
nodes:
  report: {{kind: action, action: report.create, action_version: 1}}
  task: {{kind: action, action: task.create, action_version: 1}}
edges:
  - {{from: report, to: task}}
literals:
  - {{to: {{node: report, port: summary}}, value: {report}}}
  - {{to: {{node: task, port: project_id}}, value: "{RUST_OS_PROJECT}"}}
  - {{to: {{node: task, port: title}}, value: "{TITLE}"}}
"#,
        report = json!(REPORT)
    );
    let path = temp.path().join("graph.yaml");
    let publish = ["workflow", "publish", path_arg(&path)?];
    fs::write(
        &path,
        graph.replace("action_version: 1", "action_version: 99"),
    )?;
    reject(&smoke, &publish, "report.create@99")?;
    ensure!(smoke.cli(&["workflow", "revisions"])?.is_empty());

    fs::write(&path, graph)?;
    let revision = smoke.cli(&publish)?.trim().to_owned();
    ensure!(
        revision == ORIGINAL_REVISION,
        "original Action bindings changed"
    );
    ensure!(smoke.cli(&publish)?.trim() == revision);
    fs::remove_file(path)?;
    let revisions = paths.state_dir().join("workflows/revisions");
    let bytes = fs::read(revisions.join(format!("{revision}.json")))?;
    let snapshot: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        snapshot["schema"] == "mcbtodo.workflow-revision/v2"
            && snapshot["actions"]["report"]["implementation"]
                == "mcbtodo.builtin.report.create.v1"
            && snapshot["actions"]["task"]["implementation"] == "mcbtodo.builtin.task.create.v1",
        "publication is missing its Action contracts"
    );

    let mut mismatched = snapshot;
    mismatched["actions"]["task"]["inputs"]["title"] = json!("boolean");
    let mismatched = serde_json::to_vec(&mismatched)?;
    let mismatched_hash = hex::encode(Sha256::digest(&mismatched));
    fs::write(
        revisions.join(format!("{mismatched_hash}.json")),
        mismatched,
    )?;
    let daemon = smoke.start_daemon()?;
    reject(
        &smoke,
        &[
            "workflow",
            "run",
            &mismatched_hash,
            "--run-id",
            REJECTED_RUN,
        ],
        "Action manifest",
    )?;
    reject(
        &smoke,
        &["workflow", "inspect", REJECTED_RUN],
        "Unknown run",
    )?;
    ensure!(fs::read_dir(&tasks)?.count() == initial_count);

    let enqueue = ["workflow", "run", &revision, "--run-id", RUN];
    smoke.cli(&enqueue)?;
    let completed = smoke.await_run(RUN, "succeeded")?;
    ensure!(completed["step_count"] == 2);
    for (index, node, media_type) in [
        ("0", "report", "text/markdown"),
        ("1", "task", "application/json"),
    ] {
        let step = smoke.json(&["workflow", "trace", RUN, index])?;
        ensure!(
            step["trace"]["node"] == node
                && step["trace"]["status"] == "succeeded"
                && step["artifact"]["media_type"] == media_type,
            "unexpected Action trace: {step}"
        );
    }
    ensure!(smoke.cli(&["workflow", "artifact", RUN, "0"])? == REPORT);
    let artifact = smoke.cli(&["workflow", "artifact", RUN, "1"])?;
    let task: Value = serde_json::from_str(&artifact)?;
    let id = task["task_id"].as_str().context("missing task UUID")?;
    ensure!(artifact == json!({"project_id": RUST_OS_PROJECT, "task_id": id}).to_string());
    let task_path = tasks.join(format!("{id}.md"));
    let markdown = fs::read_to_string(&task_path)?;
    ensure!(
        markdown.contains(&format!("id: {id}\n")) && markdown.contains(&format!("# {TITLE}\n"))
    );
    ensure!(fs::read_dir(&tasks)?.count() == initial_count + 1);
    smoke.cli(&["validate"])?;
    drop(daemon);

    let restarted = smoke.start_daemon()?;
    ensure!(smoke.json(&enqueue)? == completed);
    ensure!(smoke.await_run(RUN, "succeeded")? == completed);
    ensure!(smoke.cli(&["workflow", "artifact", RUN, "1"])? == artifact);
    ensure!(
        fs::read_to_string(task_path)? == markdown
            && fs::read_dir(&tasks)?.count() == initial_count + 1
    );
    println!("Action Registry CLI smoke passed for revision {revision}");
    drop(restarted);
    exercise_extensions(root, temp.path(), &smoke)?;
    ensure!(fs::read_dir(tasks)?.count() == initial_count + 1);
    Ok(())
}

fn exercise_extensions(root: &Path, temp: &Path, smoke: &Smoke<'_>) -> Result<()> {
    let fixture = root.join("tests/fixtures/workflow-action-registry");
    let graph = fs::read_to_string(fixture.join("graph.yaml"))?;
    let draft = temp.join("extensions.yaml");
    let publish = ["workflow", "publish", path_arg(&draft)?];
    fs::write(&draft, &graph)?;
    let revision = smoke.cli(&publish)?.trim().to_owned();
    ensure!(smoke.cli(&publish)?.trim() == revision);
    fs::write(&draft, graph.replace(RUST_OS_PROJECT, MISSING_PROJECT))?;
    let missing_revision = smoke.cli(&publish)?.trim().to_owned();
    ensure!(revision != missing_revision);
    fs::remove_file(draft)?;

    let daemon = smoke.start_daemon()?;
    let enqueue = ["workflow", "run", &revision, "--run-id", EXTENSION_RUN];
    smoke.cli(&enqueue)?;
    let completed = smoke.await_run(EXTENSION_RUN, "succeeded")?;
    let steps = read_history(smoke, EXTENSION_RUN, &completed)?;
    let artifact = smoke.cli(&["workflow", "artifact", EXTENSION_RUN, "4"])?;
    ensure!(artifact == "# Project check\nFound Rust OS ✓\n");
    ensure!(
        steps[0]["trace"]["outputs"] == json!({"exists": true})
            && steps[3]["trace"]["outputs"] == json!({"text": artifact})
    );
    let observed = json!({"run": completed, "steps": steps, "artifact": artifact});
    let expected: Value = serde_json::from_slice(&fs::read(fixture.join("observed.json"))?)?;
    ensure!(
        expected == observed,
        "unexpected Action extension trace: {observed}"
    );
    println!("Action extension trace {observed}");

    smoke.cli(&[
        "workflow",
        "run",
        &missing_revision,
        "--run-id",
        MISSING_PROJECT_RUN,
    ])?;
    let missing_run = smoke.await_run(MISSING_PROJECT_RUN, "succeeded")?;
    let missing_steps = read_history(smoke, MISSING_PROJECT_RUN, &missing_run)?;
    ensure!(
        missing_steps[0]["trace"]["outputs"] == json!({"exists": false})
            && missing_steps[2]["trace"]["node"] == "missing"
            && missing_steps[2]["trace"]["status"] == "succeeded"
            && missing_steps[3]["trace"]["status"] == "skipped"
            && smoke.cli(&["workflow", "artifact", MISSING_PROJECT_RUN, "2"])?
                == "# Project not found\n"
    );

    drop(daemon);
    let _restarted = smoke.start_daemon()?;
    ensure!(smoke.json(&enqueue)? == completed);
    ensure!(read_history(smoke, EXTENSION_RUN, &completed)? == steps);
    ensure!(smoke.cli(&["workflow", "artifact", EXTENSION_RUN, "4"])? == artifact);
    println!("Action extensions passed for revision {revision}, including replay after restart");
    Ok(())
}

fn read_history(smoke: &Smoke<'_>, run: &str, completed: &Value) -> Result<Vec<Value>> {
    let count = completed["step_count"]
        .as_u64()
        .context("missing step count")?;
    (0..count)
        .map(|index| smoke.json(&["workflow", "trace", run, &index.to_string()]))
        .collect()
}

fn reject(smoke: &Smoke<'_>, args: &[&str], diagnostic: &str) -> Result<()> {
    let output = smoke.command("mcbtodo").args(args).output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        !output.status.success() && stderr.contains(diagnostic),
        "unexpected result for {args:?} ({}): {stderr}",
        output.status
    );
    println!("mcbtodo {args:?} rejected as expected ({})", output.status);
    Ok(())
}
