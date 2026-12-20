use super::*;

#[cfg(target_os = "linux")]
pub(crate) fn exercise_codex_workflow(bin_dir: &Path, codex: &Path) -> Result<()> {
    use crate::codex_probe::{
        FIXTURE_CAPABILITY, FIXTURE_PROMPT, FIXTURE_TITLE, read_model_request, write_model_reply,
    };

    const GRAPH: &str = r#"
schema: mcbtodo.workflow/v1
id: codex-workflow-probe
name: Codex Workflow probe
entry: agent
capabilities:
  - {kind: agent.invoke, scope: codex-fixture}
nodes:
  agent:
    kind: agent
    capability: codex-fixture
    inputs: {sample: string}
    outputs: {title: string}
  review: {kind: approval}
  report: {kind: action, action: report.create}
  declined: {kind: action, action: report.create}
edges:
  - {from: agent, to: review}
  - {from: review, to: report, when: approved}
  - {from: review, to: declined, when: rejected}
bindings:
  - {from: {node: agent, port: title}, to: {node: report, port: summary}}
literals:
  - {to: {node: agent, port: sample}, value: "混合 text"}
  - {to: {node: declined, port: summary}, value: "Declined"}
"#;

    let temp = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: temp.path().join("home"),
    };
    fs::create_dir(&smoke.home)?;
    smoke.cli(&["init"])?;
    let graph_path = temp.path().join("codex.yaml");
    let graph_arg = path_arg(&graph_path)?;
    fs::write(&graph_path, GRAPH)?;
    let revision = smoke.cli(&["workflow", "publish", graph_arg])?;
    let revision = revision.trim();
    fs::write(
        &graph_path,
        GRAPH.replace(
            "name: Codex Workflow probe",
            "name: Codex Workflow revision 2",
        ),
    )?;
    let revised = smoke.cli(&["workflow", "publish", graph_arg])?;
    let revised = revised.trim();
    ensure!(revision != revised, "fixture publications share a revision");
    fs::write(
        &graph_path,
        GRAPH.replace(
            "name: Codex Workflow probe",
            "name: Unix Agent Workflow revision 3",
        ),
    )?;
    let unix_revision = smoke.cli(&["workflow", "publish", graph_arg])?;
    let unix_revision = unix_revision.trim();
    ensure!(
        revision != unix_revision && revised != unix_revision,
        "fixture publications share a revision"
    );

    let paths = smoke.paths();
    let listener = UnixListener::bind(paths.state_dir().join("codex-probe.sock"))?;
    listener.set_nonblocking(true)?;
    let unix_listener = UnixListener::bind(paths.state_dir().join("agent-probe.sock"))?;
    unix_listener.set_nonblocking(true)?;
    let assert_no_connection = || {
        ensure!(
            listener
                .accept()
                .is_err_and(|error| error.kind() == ErrorKind::WouldBlock),
            "an unauthorized or already executed run reached the Agent socket"
        );
        Ok(())
    };
    let assert_no_unix_connection = || {
        ensure!(
            unix_listener
                .accept()
                .is_err_and(|error| error.kind() == ErrorKind::WouldBlock),
            "a failed selected-provider call reached the Unix Agent socket"
        );
        Ok(())
    };
    let policy = format!(
        "timeout_seconds = 5\n[providers]\nunix_socket = \"state/agent-probe.sock\"\n\
             codex = \"state/codex-probe.sock\"\n\
             [[allow]]\ncapability = \"{FIXTURE_CAPABILITY}\"\n\
             revision = \"{revision}\"\nprovider = \"codex\"\n\
             [[allow]]\ncapability = \"{FIXTURE_CAPABILITY}\"\n\
             revision = \"{unix_revision}\"\nprovider = \"unix_socket\"\n"
    );
    let policy_path = paths.agent_policy_path();
    let output_bytes = json!({"title": FIXTURE_TITLE}).to_string().len();
    fs::write(
        &policy_path,
        format!(
            "max_output_bytes = {output_bytes}\n{}",
            policy.replace("state/codex-probe.sock", "state/old-codex.sock")
        ),
    )?;
    let codex_config = |executable: &Path| -> Result<String> {
        toml::to_string(&json!({
            "executable": executable.to_str().context("Codex path must be UTF-8")?,
            "capability": FIXTURE_CAPABILITY,
            "instructions": FIXTURE_PROMPT,
            "outputs": {"title": "string"}
        }))
        .context("serialize Codex probe configuration")
    };
    let provider_path = paths.codex_provider_path();
    fs::write(&provider_path, codex_config(codex)?)?;
    let mut daemon = smoke.start_daemon()?;
    let queue = |revision| -> Result<String> {
        let run = smoke.json(&["workflow", "run", revision])?;
        Ok(run["id"]
            .as_str()
            .context("Codex run has no ID")?
            .to_owned())
    };
    let denied = queue(revised)?;
    smoke.await_run(&denied, "failed")?;
    let denial = smoke.json(&["workflow", "trace", &denied, "0"])?;
    ensure!(
        denial["trace"]["reason"]
            .as_str()
            .is_some_and(|detail| detail.contains("not authorized for this revision")),
        "unexpected Codex denial: {denial}"
    );
    assert_no_connection()?;
    assert_no_unix_connection()?;

    // The running Daemon must use the newly saved endpoint on the next attempt.
    smoke.drive_tui(
        "UTC",
        &[
            ("NORMAL", " \r"),
            ("Settings", "\x1bOR"),
            ("unix_socket Default", "\x1b[B"),
            ("codex 0 grants move", "\x1b[17~"),
            ("state/old-codex.sock", "\x1b[3~state/codex-probe.sock\r"),
            ("Agent endpoint saved", "\x1b"),
            ("Settings", "\x1b"),
            ("Actions", "\x1b"),
            ("NORMAL", "q"),
        ],
    )?;

    let accept = || -> Result<UnixStream> {
        let mut stream = None;
        poll("Codex model connection", || match listener.accept() {
            Ok((client, _)) => {
                stream = Some(client);
                Ok(true)
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(false),
            Err(error) => Err(error.into()),
        })?;
        let stream = stream.context("Codex model connection is missing")?;
        stream.set_read_timeout(Some(Duration::from_secs(4)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(stream)
    };
    let receive = || -> Result<UnixStream> {
        let mut stream = accept()?;
        read_model_request(&mut stream)?;
        Ok(stream)
    };

    fs::write(&provider_path, "unrecognized = true\n")?;
    let invalid_config = queue(revision)?;
    smoke.await_run(&invalid_config, "failed")?;
    let trace = smoke.json(&["workflow", "trace", &invalid_config, "0"])?;
    ensure!(
        trace["trace"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("Invalid codex.toml")),
        "missing configuration failure: {trace}"
    );
    assert_no_connection()?;
    assert_no_unix_connection()?;

    // An executable that exits before answering initialize must fail without
    // sending a model request or reaching the Unix Agent endpoint.
    // On NixOS /run/current-system points through a group-writable store.
    // Stage only this negative fixture in a protected directory like a plugin.
    let negative_dir;
    let negative = Path::new("/usr/bin/true");
    let negative = if negative.is_file() {
        negative.to_owned()
    } else {
        negative_dir = crate::journeys::private_dir(
            &std::env::home_dir().context("missing private home for Codex probe")?,
        )?;
        let copy = negative_dir.path().join("true");
        fs::copy("/run/current-system/sw/bin/true", &copy)?;
        copy
    };
    fs::write(&provider_path, codex_config(&negative)?)?;
    let no_handshake = queue(revision)?;
    let mut model_stream = accept()?;
    ensure!(
        model_stream.read(&mut [0])? == 0,
        "an executable that skipped initialize reached model dispatch"
    );
    smoke.await_run(&no_handshake, "failed")?;
    assert_no_connection()?;
    assert_no_unix_connection()?;
    fs::write(&provider_path, codex_config(codex)?)?;

    // The same production policy can select the Unix adapter for a distinct
    // revision. This verifies exact routing and keeps the selected-provider
    // failure path from falling back to another endpoint.
    let unix_id = queue(unix_revision)?;
    let (mut unix_stream, unix_request) = receive_agent_request(&unix_listener)?;
    ensure!(
        unix_request
            == json!({
                "schema": "mcbtodo.agent/v1",
                "capability": FIXTURE_CAPABILITY,
                "inputs": {"sample": "混合 text"}
            }),
        "Unix Agent received unexpected input: {unix_request}"
    );
    send_agent_result(&mut unix_stream, json!({"title": FIXTURE_TITLE}))?;
    let unix_waiting = smoke.await_run(&unix_id, "waiting")?;
    ensure!(
        unix_waiting["revision"] == unix_revision,
        "Unix Agent run used the wrong revision: {unix_waiting}"
    );
    smoke.approve_workflow(&unix_id, "review", &unix_waiting)?;
    let unix_succeeded = smoke.await_run(&unix_id, "succeeded")?;
    let unix_report_index = unix_succeeded["step_count"]
        .as_u64()
        .and_then(|count| count.checked_sub(1))
        .context("Unix Agent workflow did not record a final report step")?
        .to_string();
    ensure!(
        smoke.cli(&["workflow", "artifact", &unix_id, &unix_report_index])? == FIXTURE_TITLE,
        "approved Unix Agent report lost the result"
    );

    let id = queue(revision)?;
    let mut stream = receive()
        .with_context(|| format!("initial production Codex model request for run {id}"))?;
    write_model_reply(&mut stream)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    drop(stream);
    let waiting = smoke.await_run(&id, "waiting")?;
    let trace = smoke.json(&["workflow", "trace", &id, "0"])?;
    ensure!(
        waiting["revision"] == revision
            && trace["trace"]["node"] == "agent"
            && trace["trace"]["outputs"] == json!({"title": FIXTURE_TITLE}),
        "Workflow did not record the correlated Codex result before approval: {waiting}, {trace}"
    );
    smoke.approve_workflow(&id, "review", &waiting)?;
    let succeeded = smoke.await_run(&id, "succeeded")?;
    let report_index = succeeded["step_count"]
        .as_u64()
        .and_then(|count| count.checked_sub(1))
        .context("Codex workflow did not record a final report step")?
        .to_string();
    ensure!(
        smoke.cli(&["workflow", "artifact", &id, &report_index])? == FIXTURE_TITLE,
        "approved report lost the Codex result"
    );

    let mut uncertain_runs = Vec::new();
    fs::write(
        &policy_path,
        format!("max_output_bytes = {}\n{policy}", output_bytes - 1),
    )?;
    let over_budget_id = queue(revision)?;
    {
        let mut stream = receive().context("receive the over-budget Codex request")?;
        write_model_reply(&mut stream)?;
        stream.shutdown(std::net::Shutdown::Write)?;
    }
    let over_budget = smoke.await_run(&over_budget_id, "outcome_unknown")?;
    ensure!(
        over_budget["step_count"] == 0
            && over_budget["detail"]
                == "Agent provider mcbtodo-codex did not yield a trustworthy result",
        "over-budget Codex output must leave the run uncertain without committing a step: {over_budget}"
    );
    uncertain_runs.push((over_budget_id, over_budget));
    fs::write(&policy_path, policy)?;

    for mode in ["disconnect", "stall", "crash"] {
        let uncertain_id = queue(revision)?;
        let stream = receive()?;
        let keep_open = match mode {
            "disconnect" => {
                drop(stream);
                None
            }
            "crash" => {
                let server = process_tree(daemon.0.id())?
                    .into_iter()
                    .find(|pid| {
                        fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|cmdline| {
                            cmdline.starts_with(b"/bin/codex\0")
                                && cmdline
                                    .split(|byte| *byte == 0)
                                    .any(|arg| arg == b"stdio://")
                        })
                    })
                    .context("find the production Codex app-server")?;
                kill_process(
                    Pid::from_raw(server.try_into()?).context("invalid Codex PID")?,
                    Signal::KILL,
                )?;
                poll("Codex app-server exit", || Ok(!process_is_running(server)))?;
                Some(stream)
            }
            _ => Some(stream),
        };
        let uncertain = smoke.await_run(&uncertain_id, "outcome_unknown")?;
        ensure!(
            uncertain["step_count"] == 0,
            "uncertain Codex run produced a step for {mode:?}: {uncertain}"
        );
        if matches!(mode, "disconnect" | "crash") {
            ensure!(
                uncertain["detail"]
                    == "Agent provider mcbtodo-codex did not yield a trustworthy result",
                "expected an Agent outcome diagnostic for {mode:?}: {uncertain}"
            );
        }
        drop(keep_open);
        uncertain_runs.push((uncertain_id, uncertain));
    }

    let cancelled_id = queue(revision)?;
    let mut stream = receive()?;
    smoke.cli(&["workflow", "cancel", &cancelled_id])?;
    let cancelled = smoke.await_run(&cancelled_id, "outcome_unknown")?;
    ensure!(
        cancelled["step_count"] == 0,
        "cancelling a dispatched Codex call produced a step: {cancelled}"
    );
    ensure!(
        stream.read(&mut [0])? == 0,
        "the cancelled attempt still has an open model connection"
    );
    let write = write_model_reply(&mut stream);
    ensure!(
        write.is_err_and(
            |error| error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
                )
            })
        ) && smoke.await_run(&cancelled_id, "outcome_unknown")? == cancelled,
        "the host did not fence a late Codex result"
    );
    drop(stream);

    let interrupted_id = queue(revision)?;
    let mut stream = receive()?;
    let descendants = process_tree(daemon.0.id())?;
    ensure!(
        descendants.len() >= 3,
        "missing Worker, namespace supervisor or app-server at model dispatch"
    );
    daemon.stop()?;
    poll("orphaned Codex process tree to exit", || {
        Ok(descendants.iter().all(|pid| !process_is_running(*pid)))
    })?;
    ensure!(
        stream.read(&mut [0])? == 0,
        "daemon death left the Codex model connection open"
    );
    let _daemon = smoke.start_daemon()?;
    uncertain_runs.push((cancelled_id, cancelled));
    let interrupted = smoke.await_run(&interrupted_id, "outcome_unknown")?;
    ensure!(
        interrupted["step_count"] == 0,
        "daemon death produced a Codex step: {interrupted}"
    );
    uncertain_runs.push((interrupted_id, interrupted));
    for (id, original) in uncertain_runs {
        smoke.json(&["workflow", "run", revision, "--run-id", &id])?;
        ensure!(
            smoke.await_run(&id, "outcome_unknown")? == original,
            "Codex result uncertainty was lost after restart and submission of run {id}"
        );
    }
    assert_no_connection()
}
