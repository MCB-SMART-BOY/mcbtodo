use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    os::unix::{net::UnixListener, process::ExitStatusExt},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    Daemon, RUST_OS_PROJECT, Smoke, copy_fixture, path_arg, poll, receive_agent_request,
    send_agent_result,
};

const CLOCK: &str = "2026-01-01T00:00:00Z";
const CAPABILITY: &str = "case4_analyze";
const SCRIPT_NODES: [&str; 3] = ["read", "experiment", "validate"];

pub(crate) fn run(root: &Path, bin_dir: &Path, out: &Path) -> Result<()> {
    fs::create_dir(out).context("creating a new Case 4 output directory")?;
    let source = root.join("tests/fixtures/workflow-case4");
    for build in ["build-1", "build-2"] {
        let evidence = out.join(build);
        fs::create_dir(&evidence)?;
        let manifest =
            replay(root, bin_dir, &source, &evidence).with_context(|| build.to_owned())?;
        fs::write(
            evidence.join("manifest.json"),
            format!("{}\n", serde_json::to_string_pretty(&manifest)?),
        )?;
    }
    let first = fs::read(out.join("build-1/manifest.json"))?;
    ensure!(
        first == fs::read(out.join("build-2/manifest.json"))?,
        "independent Case 4 rebuilds disagree"
    );
    let expected = fs::read_to_string(source.join("baseline-manifest.sha256"))?;
    ensure!(
        expected.trim() == digest(&first),
        "Case 4 baseline history changed: observed {}",
        digest(&first)
    );
    println!(
        "Case 4: both rebuilds match, manifest SHA-256 {}",
        digest(&first)
    );
    Ok(())
}

fn replay(root: &Path, bin_dir: &Path, source: &Path, out: &Path) -> Result<Value> {
    // Keep Unix socket names short and independent of checkout/output paths.
    let temp = tempfile::Builder::new()
        .prefix("case4-")
        .tempdir_in("/tmp")?;
    let home = temp.path().join("h");
    fs::create_dir(&home)?;
    let case = Case {
        smoke: Smoke::with_fixture(root, bin_dir, &home)?,
        out,
    };
    let draft = temp.path().join("draft");
    fs::create_dir(&draft)?;
    fs::create_dir(draft.join("scripts"))?;
    copy_fixture(&source.join("scripts"), &draft.join("scripts"))?;
    let config = fs::read_to_string(source.join("config.json"))?;
    let invalid_config = fs::read_to_string(source.join("invalid-config.json"))?;
    let template = fs::read_to_string(source.join("graph.yaml"))?;
    let revision = case.publish(&draft, &template, &config, "Square series")?;
    let older = case.publish(&draft, &template, &config, "Square series prior review")?;
    let invalid_revision =
        case.publish(&draft, &template, &invalid_config, "Square series invalid")?;
    fs::remove_dir_all(&draft)?;
    let report = fs::read_to_string(source.join("report.md"))?;
    let reply: Value = serde_json::from_slice(&fs::read(source.join("agent-response.json"))?)?;
    let title = reply["outputs"]["title"]
        .as_str()
        .context("missing title")?;
    let paths = case.smoke.paths();
    let listener = UnixListener::bind(paths.state_dir().join("case4.sock"))?;
    listener.set_nonblocking(true)?;
    let mut policy =
        String::from("timeout_seconds = 5\n[providers]\nunix_socket = \"state/case4.sock\"\n");
    for r in [&revision, &older] {
        policy.push_str(&format!(
            "\n[[allow]]\ncapability = \"{CAPABILITY}\"\nrevision = \"{r}\"\n"
        ));
    }
    fs::write(paths.agent_policy_path(), policy)?;

    let tasks = paths.vault_root().join("projects/rust-os/tasks");
    let initial = super::markdown_bytes(&paths.vault_root())?;
    let assert_no_write = |phase| -> Result<()> {
        ensure!(
            super::markdown_bytes(&paths.vault_root())? == initial,
            "workflow changed Vault Markdown without an accepted approval"
        );
        for entry in fs::read_dir(&tasks)? {
            ensure!(
                !entry?
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".mcbtodo-effect-"),
                "workflow staged a Task without an accepted approval"
            );
        }
        case.log(json!({"vault_markdown_unchanged": true, "no_task_stage": true, "phase": phase}))?;
        Ok(())
    };
    let daemon = case.start("initial")?;
    case.cli(&["validate"], None)?;
    for rev in [&revision, &older, &invalid_revision] {
        for node in SCRIPT_NODES {
            case.cli(&["workflow", "authorize-script", rev, node], None)?;
        }
    }

    let invalid_id = run_id("invalid", &invalid_config);
    case.enqueue(&invalid_revision, &invalid_id)?;
    let invalid = case.history("invalid", &case.await_state(&invalid_id, "succeeded")?)?;
    check_pipeline(&invalid, &invalid_config, false, &report)?;
    for node in ["report", "analyze", "review", "followup", "rejected"] {
        ensure!(
            trace(&invalid, node)?["status"] == "skipped",
            "invalid took {node}"
        );
    }
    ensure!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock),
        "invalid data reached the Agent"
    );
    assert_no_write("invalid")?;

    let rejected_id = run_id("reject", &config);
    case.enqueue(&older, &rejected_id)?;
    case.agent("reject", &listener, &report, &reply)?;
    let rejected_wait = case.await_state(&rejected_id, "waiting")?;
    assert_no_write("before_rejection")?;
    case.cli(&["workflow", "reject", &rejected_id, "review"], None)?;
    let rejected = case.history("rejected", &case.await_state(&rejected_id, "succeeded")?)?;
    check_pipeline(&rejected, &config, true, &report)?;
    ensure!(trace(&rejected, "review")?["outcome"] == "rejected");
    ensure!(trace(&rejected, "followup")?["status"] == "skipped");
    assert_no_write("after_rejection")?;

    let approved_id = run_id("approve", &config);
    case.enqueue(&revision, &approved_id)?;
    case.agent("approve", &listener, &report, &reply)?;
    let waiting = case.await_state(&approved_id, "waiting")?;
    ensure!(
        waiting["current_node"] == "review"
            && waiting["detail"]
                .as_str()
                .is_some_and(|s| s.contains(title) && s.contains(RUST_OS_PROJECT))
    );
    let prefix = case.history("waiting", &waiting)?;
    assert_no_write("before_approval")?;
    case.cli(
        &[
            "workflow",
            "approve",
            &approved_id,
            "review",
            "--review",
            field(&rejected_wait, "approval_review")?,
        ],
        Some("Approval requires the current review"),
    )?;
    case.cli(
        &[
            "workflow",
            "run",
            &older,
            "--run-id",
            &approved_id,
            "--at",
            CLOCK,
        ],
        Some("Run ID already belongs to different parameters"),
    )?;
    assert_no_write("after_stale_review_and_revision")?;
    case.stop(daemon, "initial")?;

    let daemon = case.start("resume")?;
    let recovered = case.await_state(&approved_id, "waiting")?;
    ensure!(recovered == waiting);
    ensure!(case.history("recovered", &recovered)? == prefix);
    assert_no_write("after_restart_before_approval")?;
    case.cli(
        &[
            "workflow",
            "approve",
            &approved_id,
            "review",
            "--review",
            field(&waiting, "approval_review")?,
        ],
        None,
    )?;
    let completed = case.await_state(&approved_id, "succeeded")?;
    let approved = case.history("approved", &completed)?;
    check_pipeline(&approved, &config, true, &report)?;
    ensure!(trace(&approved, "analyze")?["outputs"] == reply["outputs"]);
    ensure!(trace(&approved, "review")?["outcome"] == "approved");
    ensure!(trace(&approved, "rejected")?["status"] == "skipped");
    ensure!(
        trace(&approved, "followup")?["inputs"]
            == json!({"project_id": RUST_OS_PROJECT, "title": title})
            && trace(&approved, "followup")?["status"] == "succeeded"
    );
    let receipt_bytes = fs::read(out.join("approved/followup.artifact"))?;
    let receipt: Value = serde_json::from_slice(&receipt_bytes)?;
    let task_id = field(&receipt, "task_id")?;
    let task = tasks.join(format!("{task_id}.md"));
    let task_bytes = fs::read(&task)?;
    ensure!(
        receipt["effect_id"] == task_id
            && receipt["project_id"] == RUST_OS_PROJECT
            && receipt["observation"] == "published"
            && receipt["document_sha256"] == digest(&task_bytes)
            && std::str::from_utf8(&task_bytes)?.contains(&format!("# {title}"))
            && !tasks
                .join(format!(".mcbtodo-effect-{task_id}.stage"))
                .exists()
    );
    let mut expected = initial;
    expected.insert(task.clone(), task_bytes.clone());
    ensure!(super::markdown_bytes(&paths.vault_root())? == expected);
    case.log(json!({"vault_markdown_added": 1, "phase": "approved", "task_id": task_id}))?;
    fs::write(out.join("followup.md"), &task_bytes)?;
    case.stop(daemon, "resume")?;

    let daemon = case.start("duplicate")?;
    for _ in 0..2 {
        ensure!(case.enqueue(&revision, &approved_id)? == completed);
    }
    case.cli(
        &[
            "workflow",
            "approve",
            &approved_id,
            "review",
            "--review",
            field(&waiting, "approval_review")?,
        ],
        Some("Run is not waiting for this approval"),
    )?;
    ensure!(case.history("duplicate", &completed)? == approved);
    ensure!(fs::read(out.join("duplicate/followup.artifact"))? == receipt_bytes);
    ensure!(super::markdown_bytes(&paths.vault_root())? == expected);
    case.log(json!({"vault_markdown_added": 0, "phase": "duplicate", "task_id": task_id}))?;
    ensure!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock),
        "a duplicate reran the Agent"
    );
    case.stop(daemon, "duplicate")?;

    let mut logical_receipt = receipt;
    let object = logical_receipt.as_object_mut().context("invalid receipt")?;
    ensure!(object.remove("attempt_id").is_some_and(|v| v.is_string()));
    ensure!(object.remove("recorded_at").is_some_and(|v| v.is_string()));
    Ok(json!({
        "clock_input": CLOCK,
        "config_sha256": digest(config.as_bytes()),
        "invalid_config_sha256": digest(invalid_config.as_bytes()),
        "prior_revision": older,
        "rejected": rejected,
        "invalid": invalid,
        "waiting": prefix,
        "approved": approved,
        "effect": logical_receipt
    }))
}

struct Case<'a> {
    smoke: Smoke<'a>,
    out: &'a Path,
}

impl Case<'_> {
    fn isolated(command: &mut Command) -> &mut Command {
        command
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("MCBTODO_TEST_EFFECT_CRASH")
    }

    fn cli(&self, args: &[&str], error: Option<&str>) -> Result<String> {
        let output = Self::isolated(&mut self.smoke.command("mcbtodo"))
            .args(args)
            .output()?;
        let stdout = String::from_utf8(output.stdout)?;
        let stderr = String::from_utf8(output.stderr)?;
        self.log(json!({
            "program": "mcbtodo", "args": args, "exit": output.status.code(),
            "signal": output.status.signal(), "stdout": stdout, "stderr": stderr
        }))?;
        match error {
            None => ensure!(output.status.success(), "mcbtodo {args:?}: {stderr}"),
            Some(message) => ensure!(
                output.status.code().is_some_and(|code| code != 0) && stderr.contains(message),
                "mcbtodo {args:?}: expected {message:?}, got {stderr:?}"
            ),
        }
        Ok(stdout)
    }

    fn log(&self, event: Value) -> Result<()> {
        let path = self.out.join("processes.ndjson");
        let mut file = File::options().append(true).create(true).open(path)?;
        writeln!(file, "{event}")?;
        Ok(())
    }

    fn start(&self, name: &str) -> Result<Daemon> {
        let mut command = self.smoke.command("mcbtodo");
        command.arg("serve");
        Self::isolated(&mut command)
            .stdout(Stdio::from(File::create(
                self.out.join(format!("{name}.stdout")),
            )?))
            .stderr(Stdio::from(File::create(
                self.out.join(format!("{name}.stderr")),
            )?));
        self.smoke.start_daemon_command(&mut command)
    }

    fn stop(&self, mut daemon: Daemon, name: &str) -> Result<()> {
        daemon.stop()?;
        let status = daemon.0.wait()?;
        self.log(json!({"program":"mcbtodo serve", "phase":name, "exit":status.code(), "signal":status.signal()}))?;
        ensure!(
            status.signal() == Some(9),
            "unexpected Daemon exit {status}"
        );
        Ok(())
    }

    fn publish(&self, draft: &Path, template: &str, config: &str, name: &str) -> Result<String> {
        let graph = draft.join("graph.yaml");
        fs::write(
            &graph,
            template
                .replace("@NAME@", &json!(name).to_string())
                .replace("@CONFIG@", &json!(config.trim_end()).to_string()),
        )?;
        let revision = self
            .cli(&["workflow", "publish", path_arg(&graph)?], None)?
            .trim()
            .to_owned();
        let filename = format!("{revision}.json");
        let snapshot = fs::read(
            self.smoke
                .paths()
                .state_dir()
                .join("workflows/revisions")
                .join(&filename),
        )?;
        ensure!(revision == digest(&snapshot), "snapshot digest mismatch");
        let data: Value = serde_json::from_slice(&snapshot)?;
        ensure!(
            data["actions"]["report"]["implementation"] == "mcbtodo.builtin.report.create.v1"
                && data["actions"]["followup"]["implementation"]
                    == "mcbtodo.builtin.task.create.v2",
            "snapshot did not pin its Action Registry bindings"
        );
        fs::write(self.out.join(filename), &snapshot)?;
        Ok(revision)
    }

    fn enqueue(&self, revision: &str, run: &str) -> Result<Value> {
        let summary: Value = serde_json::from_str(&self.cli(
            &["workflow", "run", revision, "--run-id", run, "--at", CLOCK],
            None,
        )?)?;
        ensure!(
            summary["id"] == run && summary["revision"] == revision && summary["due_at"] == CLOCK
        );
        Ok(summary)
    }

    fn agent(
        &self,
        name: &str,
        listener: &UnixListener,
        report: &str,
        reply: &Value,
    ) -> Result<()> {
        let (mut stream, request) = receive_agent_request(listener)?;
        fs::write(
            self.out.join(format!("agent-{name}.json")),
            serde_json::to_vec_pretty(&json!({
                "request": request, "response": reply
            }))?,
        )?;
        ensure!(
            request
                == json!({"schema": "mcbtodo.agent/v1", "capability": CAPABILITY, "inputs": {"summary": report}})
                && reply["schema"] == "mcbtodo.agent/v1",
            "offline Agent request did not match the committed report"
        );
        send_agent_result(&mut stream, reply["outputs"].clone())
    }

    fn await_state(&self, id: &str, target: &str) -> Result<Value> {
        let mut run = Value::Null;
        poll(&format!("{id} to become {target}"), || {
            run = serde_json::from_str(&self.cli(&["workflow", "inspect", id], None)?)?;
            if run["state"] == target {
                return Ok(true);
            }
            ensure!(
                !matches!(
                    run["state"].as_str(),
                    Some("failed" | "cancelled" | "succeeded" | "outcome_unknown")
                ),
                "run reached terminal state before {target}: {run}"
            );
            Ok(false)
        })?;
        Ok(run)
    }

    fn history(&self, name: &str, run: &Value) -> Result<Value> {
        let dir = self.out.join(name);
        fs::create_dir(&dir)?;
        let id = field(run, "id")?;
        let revision = field(run, "revision")?;
        let count = run["step_count"].as_u64().context("missing step_count")?;
        let mut steps = Vec::new();
        for index in 0..count {
            let index_arg = index.to_string();
            let mut step: Value =
                serde_json::from_str(&self.cli(&["workflow", "trace", id, &index_arg], None)?)?;
            let node = field(&step["trace"], "node")?.to_owned();
            fs::write(
                dir.join(format!("{index}-{node}.json")),
                serde_json::to_vec_pretty(&step)?,
            )?;
            if !step["artifact"].is_null() {
                let bytes = self.cli(&["workflow", "artifact", id, &index_arg], None)?;
                ensure!(
                    step["artifact"]["sha256"] == digest(bytes.as_bytes())
                        && step["artifact"]["size_bytes"] == bytes.len()
                );
                fs::write(dir.join(format!("{node}.artifact")), bytes)?;
                if node == "followup" {
                    // The native receipt records wall time and a physical attempt UUID.
                    // The original bytes are saved above. The logical effect is compared separately.
                    let metadata = step["artifact"]
                        .as_object_mut()
                        .context("invalid artifact metadata")?;
                    metadata.remove("sha256");
                    metadata.remove("size_bytes");
                }
            }
            steps.push(json!({
                "position": index, "instance_key": digest(format!("mcbtodo.case4/instance/v1\0{revision}\0{id}\0{node}\0{index}").as_bytes()),
                "recorded": step
            }));
        }
        Ok(json!({"run": run, "steps": steps}))
    }
}

fn check_pipeline(history: &Value, config: &str, valid: bool, report: &str) -> Result<()> {
    let (count, data, summary, report_node) = if valid {
        (4, "[1,4,9,16]", report, "report")
    } else {
        (
            3,
            "[1,4,9]",
            "Expected 4 square samples summing to 30, got 3 summing to 14.",
            "invalid",
        )
    };
    let expected = BTreeMap::from([
        (
            "read",
            (
                json!({"config": config.trim_end()}),
                json!({"sample_count": count, "as_of": CLOCK}),
            ),
        ),
        (
            "experiment",
            (json!({"sample_count": count}), json!({"data": data})),
        ),
        (
            "validate",
            (
                json!({"data": data, "as_of": CLOCK}),
                json!({"valid": valid, "summary": summary}),
            ),
        ),
        (report_node, (json!({"summary": summary}), json!({}))),
    ]);
    for (node, (inputs, outputs)) in expected {
        let step = trace(history, node)?;
        ensure!(
            step["inputs"] == inputs && step["outputs"] == outputs && step["status"] == "succeeded",
            "unexpected Case 4 result at {node}: {step}"
        );
    }
    let steps = history["steps"].as_array().context("missing steps")?;
    ensure!(
        steps.iter().any(|step| {
            step["recorded"]["trace"]["node"] == report_node
                && step["recorded"]["artifact"]["sha256"] == digest(summary.as_bytes())
                && step["recorded"]["artifact"]["media_type"] == "text/markdown"
        }),
        "report bytes do not match the expected artifact"
    );
    Ok(())
}

fn trace<'a>(history: &'a Value, node: &str) -> Result<&'a Value> {
    history["steps"]
        .as_array()
        .context("missing steps")?
        .iter()
        .map(|step| &step["recorded"]["trace"])
        .find(|trace| trace["node"] == node)
        .with_context(|| format!("missing trace for {node}"))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .with_context(|| format!("missing {key}"))
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn run_id(scenario: &str, config: &str) -> String {
    let mut bytes = Sha256::digest(format!(
        "mcbtodo.case4/run/v1\0{scenario}\0{CLOCK}\0{config}"
    ));
    bytes[6] = (bytes[6] & 0x0f) | 0x80; // RFC UUID version 8, application-defined.
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{}-{}-{}-{}-{}",
        hex::encode(&bytes[..4]),
        hex::encode(&bytes[4..6]),
        hex::encode(&bytes[6..8]),
        hex::encode(&bytes[8..10]),
        hex::encode(&bytes[10..16])
    )
}
