use std::{fs, path::Path};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{MAPPING_UNIT, Smoke, copy_fixture, path_arg};

pub(crate) fn run(root: &Path, bin_dir: &Path, baseline_bin_dir: Option<&Path>) -> Result<()> {
    let source = root.join("tests/fixtures/workflow-history");
    let golden: Value = serde_json::from_slice(&fs::read(source.join("observed.json"))?)?;
    let revision = golden["waiting"]["revision"]
        .as_str()
        .context("historical revision is missing")?;
    let run_id = golden["waiting"]["id"]
        .as_str()
        .context("historical run ID is missing")?;
    let proposal_id = golden["proposal"]["id"]
        .as_str()
        .context("historical proposal ID is missing")?;
    let revision_name = format!("{revision}.json");
    let snapshot = fs::read(source.join(&revision_name))?;
    ensure!(digest(&snapshot) == revision, "invalid historical snapshot");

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
    smoke.cli(&["validate"])?;
    let unit_file = "projects/rust-os/units/mapping.md";
    let unit = vault.join(unit_file);
    let original = fs::read(&unit)?;

    let revisions = paths.state_dir().join("workflows/revisions");
    fs::create_dir_all(&revisions)?;
    let stored = revisions.join(&revision_name);
    fs::write(&stored, &snapshot)?;
    let graph = temp.path().join("graph.yaml");
    fs::copy(source.join("graph.yaml"), &graph)?;
    let publish = ["workflow", "publish", path_arg(&graph)?];
    let bind = [
        "vault",
        "bind-workflow",
        "--unit",
        MAPPING_UNIT,
        "--revision",
        revision,
    ];
    for _ in 0..2 {
        ensure!(
            smoke.cli(&publish)?.trim() == revision,
            "publication changed"
        );
    }
    ensure!(
        smoke.cli(&["workflow", "revisions"])?.trim() == revision && fs::read(&stored)? == snapshot,
        "republication changed the stored revision"
    );
    let corrupt = [snapshot.as_slice(), b" "].concat();
    fs::write(&stored, &corrupt)?;
    for args in [&publish[..], &bind[..]] {
        let output = smoke.command("mcbtodo").args(args).output()?;
        ensure!(
            !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("revision hash mismatch"),
            "mcbtodo {args:?} accepted corrupt revision"
        );
    }
    ensure!(
        fs::read(&stored)? == corrupt && fs::read(&unit)? == original,
        "corruption rejection changed the revision or binding"
    );
    fs::write(&stored, &snapshot)?;
    fs::remove_file(graph)?;
    smoke.cli(&bind)?;

    // The optional old binary writes a real durable prefix that the current
    // Daemon must resume, without copying databases into the repository.
    let before_restart = Smoke {
        bin_dir: baseline_bin_dir.unwrap_or(bin_dir),
        home: smoke.home.clone(),
    };
    let enqueue = ["workflow", "run", revision, "--run-id", run_id];
    // Only explicit historical inputs may use the pre-unification service.
    let first = if baseline_bin_dir.is_some_and(|dir| dir.join("mcbtodo-daemon").is_file()) {
        before_restart.start_daemon_command(&mut before_restart.command("mcbtodo-daemon"))?
    } else {
        before_restart.start_daemon()?
    };
    before_restart.cli(&enqueue)?;
    let waiting = before_restart.await_run(run_id, "waiting")?;
    ensure!(
        waiting == golden["waiting"],
        "waiting state changed: {waiting}"
    );
    ensure!(
        before_restart.json(&["workflow", "trace", run_id, "0"])? == golden["steps"][0],
        "the committed prefix changed before restart"
    );
    drop(first);
    let daemon = smoke.start_daemon()?;
    ensure!(
        smoke.await_run(run_id, "waiting")? == waiting
            && smoke.json(&["workflow", "trace", run_id, "0"])? == golden["steps"][0],
        "restart changed the committed prefix or its approval"
    );
    smoke.approve_workflow(run_id, "review", &waiting)?;
    let artifact = fs::read_to_string(source.join("artifact.txt"))?;
    check_finished(&smoke, run_id, &golden, &artifact)?;

    let completion = &golden["completion"];
    let step = completion["event"]["evidence"][0]["step_index"]
        .as_u64()
        .context("historical evidence step is missing")?;
    let bound = fs::read(&unit)?;
    let rejected = smoke
        .command("mcbtodo")
        .args([
            "vault",
            "complete",
            "--unit",
            MAPPING_UNIT,
            "--evidence",
            &format!("{run_id}:2"),
        ])
        .output()?;
    ensure!(
        !rejected.status.success()
            && String::from_utf8_lossy(&rejected.stderr).contains("not successful evidence")
            && fs::read(&unit)? == bound
            && smoke
                .cli(&["vault", "completion-events", "--after", "0"])?
                .is_empty(),
        "completion accepted a skipped trace as Evidence"
    );
    smoke.cli(&[
        "vault",
        "complete",
        "--unit",
        MAPPING_UNIT,
        "--evidence",
        &format!("{run_id}:{step}"),
    ])?;
    let events = smoke.cli(&["vault", "completion-events", "--after", "0"])?;
    let mut event: Value = serde_json::from_str(&events)?;
    let envelope = event
        .as_object_mut()
        .context("missing completion envelope")?;
    let origin = envelope.remove("origin_device_id");
    let fact = envelope
        .get_mut("event")
        .and_then(Value::as_object_mut)
        .context("missing completion fact")?;
    let event_id = fact.remove("event_id");
    let occurred_at = fact.remove("occurred_at");
    ensure!(
        [event_id, occurred_at, origin]
            .iter()
            .all(|field| field.as_ref().is_some_and(Value::is_string))
            && event == *completion,
        "completion journal differs from the historical fact: {event}"
    );
    let completed = fs::read_to_string(&unit)?;
    ensure!(
        completed.contains("status: completed")
            && completed.contains(revision)
            && completed.contains(run_id)
            && completed.contains(&format!("step_index: {step}")),
        "completed WorkUnit lost its binding or Evidence"
    );
    let submit = json!({
        "target_id": MAPPING_UNIT, "date": golden["proposal"]["operation"]["date"],
        "expected_revision": digest(completed.as_bytes()), "request_id": proposal_id
    });
    ensure!(
        smoke.mcp_call("propose_set_deadline", submit.clone())?["proposal_id"] == proposal_id,
        "MCP changed the pending proposal identity"
    );
    let review = ["proposal", "show", proposal_id];
    ensure!(
        smoke.json(&review)? == golden["proposal"],
        "pending proposal changed"
    );
    ensure!(
        fs::read_to_string(&unit)? == completed,
        "pending proposal modified the WorkUnit"
    );
    drop(daemon);

    let bundle = temp.path().join("backup");
    let restored = Smoke {
        bin_dir,
        home: temp.path().join("restored"),
    };
    smoke.cli(&["backup", path_arg(&bundle)?])?;
    smoke.cli(&["restore", path_arg(&bundle)?, path_arg(&restored.home)?])?;
    restored.cli(&["resume-automation", "--confirm"])?;
    restored.cli(&["validate"])?;
    let restored_paths = restored.paths();
    ensure!(
        fs::read(
            restored_paths
                .state_dir()
                .join("workflows/revisions")
                .join(revision_name)
        )? == snapshot
            && fs::read_to_string(restored_paths.vault_root().join(unit_file))? == completed
            && restored.cli(&["vault", "completion-events", "--after", "0"])? == events
            && restored.json(&review)? == golden["proposal"],
        "backup/restore changed the revision, WorkUnit, completion event or proposal"
    );
    ensure!(
        restored.mcp_call("propose_set_deadline", submit)?["proposal_id"] == proposal_id
            && restored.json(&review)? == golden["proposal"],
        "restored proposal lost its idempotency"
    );
    let _daemon = restored.start_daemon()?;
    ensure!(
        restored.json(&enqueue)? == golden["succeeded"],
        "restored run was re-enqueued"
    );
    check_finished(&restored, run_id, &golden, &artifact)?;
    println!(
        "Historical workflow {revision} preserved its run, WorkUnit Evidence, completion and proposal"
    );
    Ok(())
}

fn check_finished(smoke: &Smoke<'_>, run_id: &str, golden: &Value, artifact: &str) -> Result<()> {
    let finished = smoke.await_run(run_id, "succeeded")?;
    ensure!(
        finished == golden["succeeded"],
        "finished run changed: {finished}"
    );
    for (i, expected) in golden["steps"]
        .as_array()
        .context("missing historical steps")?
        .iter()
        .enumerate()
    {
        let step = smoke.json(&["workflow", "trace", run_id, &i.to_string()])?;
        ensure!(step == *expected, "historical step {i} changed: {step}");
    }
    let index = golden["completion"]["event"]["evidence"][0]["step_index"].to_string();
    ensure!(
        smoke.cli(&["workflow", "artifact", run_id, &index])? == artifact,
        "historical Evidence artifact changed"
    );
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
