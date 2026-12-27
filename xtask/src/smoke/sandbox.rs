use super::*;

pub(super) fn exercise_sandbox(root: &Path, temp: &Path, smoke: &Smoke<'_>) -> Result<String> {
    let fixture = temp.join("fixture/examples/workflow");
    fs::create_dir_all(&fixture)?;
    copy_fixture(&root.join("examples/workflow"), &fixture)?;
    let fixture_root = temp.join("fixture");
    let graph = crate::example::build(&fixture_root, &temp.join("nightly"), false)?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    exercise_worker_failure(temp, smoke)?;
    // The worker must use the published bytes when the draft is unavailable.
    fs::remove_file(graph.with_file_name("page-table-check"))?;
    let revision = revision.trim();
    let refused = smoke.json(&["workflow", "run", revision])?;
    let id = refused["id"]
        .as_str()
        .context("unauthorized run has no ID")?;
    let refused = smoke.await_run(id, "failed")?;
    ensure!(
        refused["detail"]
            .as_str()
            .is_some_and(|s| s.contains("authorization")),
        "unauthorized script did not fail its authorization check"
    );
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;
    exercise_cron(smoke, revision)?;

    let binding = smoke.cli(&[
        "vault",
        "bind-workflow",
        "--unit",
        TEST_UNIT,
        "--revision",
        revision,
    ])?;
    let test_file = binding
        .strip_prefix(&format!("{TEST_UNIT} "))
        .context("binding did not return the Test WorkUnit's document")?
        .trim_end();
    let failed_check = exercise_agent(&fixture_root, &temp.join("nightly-fail"), smoke, test_file)?;
    exercise_stdio_plugin(smoke, temp)?;

    let due = (Utc::now() + TimeDelta::seconds(1)).to_rfc3339();
    let run = smoke.json(&["workflow", "run", revision, "--at", &due])?;
    let id = run["id"].as_str().context("authorized run has no ID")?;
    let finished = smoke.await_run(id, "succeeded")?;
    ensure!(
        finished["revision"] == revision
            && finished["due_at"] == run["due_at"]
            && finished["due_at"].is_string(),
        "the scheduled run lost its due time or pinned revision: {finished}"
    );
    let trace = smoke.json(&["workflow", "trace", id, "0"])?;
    ensure!(
        trace["trace"]["node"] == "test" && trace["trace"]["outputs"]["passed"] == true,
        "the scheduled check did not return a passing TestResult: {trace}"
    );
    let logs = smoke.json(&["workflow", "artifact", id, "0"])?;
    ensure!(
        logs["stdout"]
            .as_str()
            .is_some_and(|stdout| stdout.contains("ok preserve page offset"))
            && logs["stderr"].is_string(),
        "worker did not save the Rust test output: {logs}"
    );
    let mut command = smoke
        .command("mcbtodo")
        .args(["done", "--stdin", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    writeln!(
        command.stdin.take().context("completion input")?,
        "{TRANSLATION_UNIT}\n{MAPPING_UNIT}\n{TRANSLATION_UNIT}"
    )?;
    let result = command.wait_with_output()?;
    ensure!(result.status.success(), "batch completion failed");
    let receipt: Value = serde_json::from_slice(&result.stdout)?;
    ensure!(
        receipt["schema"] == "mcb.done_batch/v1"
            && receipt["items"]
                .as_array()
                .is_some_and(|items| items.len() == 2)
            && receipt["items"][0]["id"] == TRANSLATION_UNIT
            && receipt["items"][0]["event_id"].is_string()
            && receipt["items"][1]["id"] == MAPPING_UNIT
            && receipt["items"][1]["event_id"].is_null()
            && receipt
                .get("projection_warning")
                .is_some_and(|w| w.is_null())
            && receipt["unlocked"][0]["id"] == TEST_UNIT,
        "completion did not unlock the test branch: {receipt}"
    );
    ensure!(
        smoke
            .run_cli("mcbtodo", &["done", TRANSLATION_UNIT, "--ids"])?
            .is_empty(),
        "retry repeated unlocks"
    );
    let before = fs::read(test_file)?;
    let prior_events = smoke.cli(&["vault", "completion-events"])?;
    let wrong_revision = smoke
        .command("mcbtodo")
        .args([
            "vault",
            "complete",
            "--unit",
            TEST_UNIT,
            "--evidence",
            &format!("{failed_check}:0"),
        ])
        .output()?;
    ensure!(
        !wrong_revision.status.success()
            && String::from_utf8_lossy(&wrong_revision.stderr).contains("work unit is bound to")
            && fs::read(test_file)? == before
            && smoke.cli(&["vault", "completion-events"])? == prior_events,
        "completion with the failed check's different revision was not rejected cleanly: {}",
        String::from_utf8_lossy(&wrong_revision.stderr)
    );
    smoke.cli(&[
        "vault",
        "complete",
        "--unit",
        TEST_UNIT,
        "--evidence",
        &format!("{id}:0"),
    ])?;
    let test_work_unit = fs::read_to_string(test_file)?;
    ensure!(
        test_work_unit.contains("status: completed")
            && test_work_unit.contains(id)
            && test_work_unit.contains(revision),
        "completion did not persist the Test WorkUnit's revision and Evidence"
    );
    let events = smoke.cli(&["vault", "completion-events"])?;
    let events: Vec<Value> = events
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    ensure!(
        events
            .iter()
            .filter(|event| event["work_unit_id"] == TEST_UNIT)
            .count()
            == 1
            && events.iter().any(|event| {
                event["work_unit_id"] == TEST_UNIT
                    && event["evidence"] == json!([{"run_id": id, "step_index": 0}])
            }),
        "expected one completion event containing the Test WorkUnit's Evidence"
    );
    assert_failed_check(smoke, &failed_check)?;
    Ok(failed_check)
}

fn exercise_stdio_plugin(smoke: &Smoke<'_>, temp: &Path) -> Result<()> {
    const SUCCESS_CAPABILITY: &str = "stdio_plugin_smoke";
    const UNCERTAIN_CAPABILITY: &str = "stdio_plugin_uncertain";
    const MISMATCH_CAPABILITY: &str = "stdio_plugin_missing";
    const HANG_CAPABILITY: &str = "stdio_plugin_hang";
    const TITLE: &str = "stdio plugin result";

    let paths = smoke.paths();
    let plugin_dir = paths.home_dir().join("bin");
    fs::create_dir_all(&plugin_dir)?;
    fs::set_permissions(paths.home_dir(), fs::Permissions::from_mode(0o700))?;
    fs::set_permissions(&plugin_dir, fs::Permissions::from_mode(0o700))?;
    let source = temp.join("stdio-plugin-probe.rs");
    // The worker validates every ancestor. Extracted artifacts may be in
    // a shared temp directory or read-only. Keep the probe outside them.
    let build_dir = tempfile::Builder::new()
        .prefix(".mcb-plugin-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::home_dir().context("missing private home for plugin smoke")?)?;
    let executable = build_dir.path().join("mcbtodo-stdio-plugin-probe");
    let configured_executable = plugin_dir.join("probe");
    fs::write(&source, include_str!("../plugin_probe.rs"))?;
    let mut rustc = Command::new(
        std::env::var_os("RUSTC").unwrap_or_else(|| std::ffi::OsString::from("rustc")),
    );
    let status = rustc
        .args([
            "--edition=2024",
            "-C",
            "opt-level=z",
            "-C",
            "panic=abort",
            "-C",
            "lto=fat",
            "-C",
            "target-feature=+crt-static",
            "-C",
            "strip=symbols",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .context("building the stdio plugin probe")?;
    ensure!(
        status.success(),
        "stdio plugin probe build exited with {status}"
    );
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
    symlink(&executable, &configured_executable)?;

    let graph = |capability: &str, name: &str| {
        format!(
            r#"schema: mcbtodo.workflow/v1
id: stdio-plugin-smoke
name: {name}
entry: agent
capabilities:
  - {{kind: agent.invoke, scope: {capability}}}
nodes:
  agent:
    kind: agent
    capability: {capability}
    inputs: {{text: string}}
    outputs: {{title: string}}
  review: {{kind: approval}}
  report: {{kind: action, action: report.create}}
  rejected: {{kind: action, action: report.create}}
edges:
  - {{from: agent, to: review}}
  - {{from: review, to: report, when: approved}}
  - {{from: review, to: rejected, when: rejected}}
bindings:
  - {{from: {{node: agent, port: title}}, to: {{node: report, port: summary}}}}
literals:
  - {{to: {{node: agent, port: text}}, value: "stdio plugin probe"}}
  - {{to: {{node: rejected, port: summary}}, value: "Stdio plugin rejected"}}
"#
        )
    };
    let publish = |capability: &str, name: &str| -> Result<String> {
        let graph_path = temp.join(format!("{capability}.yaml"));
        fs::write(&graph_path, graph(capability, name))?;
        Ok(smoke
            .cli(&["workflow", "publish", path_arg(&graph_path)?])?
            .trim()
            .to_owned())
    };
    let success_revision = publish(SUCCESS_CAPABILITY, "Stdio plugin success")?;
    let uncertain_revision = publish(UNCERTAIN_CAPABILITY, "Stdio plugin uncertain")?;
    let mismatch_revision = publish(MISMATCH_CAPABILITY, "Stdio plugin mismatch")?;
    let hang_revision = publish(HANG_CAPABILITY, "Stdio plugin hangs after replying")?;
    let policy = paths.agent_policy_path();
    let base_policy = "timeout_seconds = 3\n[providers]\nstdio_plugin = 'bin/probe'\n";
    fs::write(&policy, base_policy)?;

    let unauthorized = smoke.json(&["workflow", "run", &success_revision])?;
    let unauthorized_id = unauthorized["id"]
        .as_str()
        .context("stdio plugin authorization run has no ID")?;
    let unauthorized = smoke.await_run(unauthorized_id, "failed")?;
    let unauthorized_trace = smoke.json(&["workflow", "trace", unauthorized_id, "0"])?;
    ensure!(
        unauthorized_trace["trace"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("not authorized for this revision")),
        "stdio plugin authorization rejection was not enforced before dispatch: {unauthorized}; trace: {unauthorized_trace}"
    );

    fs::write(
        &policy,
        format!(
            "{base_policy}\
             [[allow]]\ncapability = \"{SUCCESS_CAPABILITY}\"\nrevision = \"{success_revision}\"\n\
             [[allow]]\ncapability = \"{UNCERTAIN_CAPABILITY}\"\nrevision = \"{uncertain_revision}\"\n\
             [[allow]]\ncapability = \"{MISMATCH_CAPABILITY}\"\nrevision = \"{mismatch_revision}\"\n\
             [[allow]]\ncapability = \"{HANG_CAPABILITY}\"\nrevision = \"{hang_revision}\"\n"
        ),
    )?;

    let mismatch = smoke.json(&["workflow", "run", &mismatch_revision])?;
    let mismatch_id = mismatch["id"]
        .as_str()
        .context("stdio plugin capability mismatch run has no ID")?;
    let mismatch = smoke.await_run(mismatch_id, "failed")?;
    let mismatch_trace = smoke.json(&["workflow", "trace", mismatch_id, "0"])?;
    ensure!(
        mismatch_trace["trace"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.to_ascii_lowercase().contains("capability")),
        "stdio plugin capability mismatch was not rejected during handshake: {mismatch}; trace: {mismatch_trace}"
    );

    let success = smoke.json(&["workflow", "run", &success_revision])?;
    let success_id = success["id"]
        .as_str()
        .context("stdio plugin success run has no ID")?;
    let waiting = smoke.await_run(success_id, "waiting")?;
    ensure!(
        waiting["revision"] == success_revision,
        "stdio plugin success run used the wrong revision: {waiting}"
    );
    let agent_trace = smoke.json(&["workflow", "trace", success_id, "0"])?;
    ensure!(
        agent_trace["trace"]["outputs"] == json!({"title": TITLE}),
        "stdio plugin result was not recorded by the Worker: {agent_trace}"
    );
    smoke.approve_workflow(success_id, "review", &waiting)?;
    let succeeded = smoke.await_run(success_id, "succeeded")?;
    let report_index = succeeded["step_count"]
        .as_u64()
        .and_then(|count| count.checked_sub(1))
        .context("stdio plugin workflow did not record a report step")?
        .to_string();
    ensure!(
        smoke.cli(&["workflow", "artifact", success_id, &report_index])? == TITLE,
        "stdio plugin report lost the typed result"
    );

    let uncertain = smoke.json(&["workflow", "run", &uncertain_revision])?;
    let uncertain_id = uncertain["id"]
        .as_str()
        .context("stdio plugin uncertain run has no ID")?;
    let uncertain = smoke.await_run(uncertain_id, "outcome_unknown")?;
    ensure!(
        uncertain["step_count"] == 0
            && uncertain["detail"]
                .as_str()
                .is_some_and(|detail| detail.to_ascii_lowercase().contains("plugin")),
        "stdio plugin malformed post-dispatch result was not recorded as uncertain: {uncertain}"
    );
    let hanging = smoke.json(&["workflow", "run", &hang_revision])?;
    let hanging_id = hanging["id"]
        .as_str()
        .context("hanging stdio plugin run has no ID")?;
    let hanging = smoke.await_run(hanging_id, "outcome_unknown")?;
    ensure!(
        hanging["step_count"] == 0
            && hanging["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("mcbtodo-stdio-plugin")),
        "stdio plugin that failed to exit should not commit its result: {hanging}"
    );
    Ok(())
}
