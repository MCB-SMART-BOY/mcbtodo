use super::*;

pub(super) const FAILED_CHECK_SUMMARY: &str = "FAIL preserve page offset";

pub(super) fn assert_failed_check(smoke: &Smoke<'_>, id: &str) -> Result<()> {
    let step = smoke.json(&["workflow", "trace", id, "0"])?;
    let trace = &step["trace"];
    let logs = smoke.json(&["workflow", "artifact", id, "0"])?;
    ensure!(
        trace["node"] == "test"
            && trace["outputs"] == json!({"passed": false, "summary": FAILED_CHECK_SUMMARY})
            && logs["stdout"]
                .as_str()
                .is_some_and(|stdout| stdout.lines().any(|line| line == FAILED_CHECK_SUMMARY))
            && logs["stderr"].is_string(),
        "failed check {id} lost its TestResult or log: {trace}, {logs}"
    );
    Ok(())
}

pub(super) fn exercise_agent(
    fixture_root: &Path,
    draft: &Path,
    smoke: &Smoke<'_>,
    test_file: &str,
) -> Result<String> {
    const TITLE: &str = "Investigate the page-table mapping test";

    let graph = crate::example::build(fixture_root, draft, true)?;
    let watched = [
        fixture_root.join("examples/workflow/page_table.rs"),
        draft.join("scripts/check.nu"),
        graph.clone(),
        PathBuf::from(test_file),
    ];
    let before = watched
        .iter()
        .map(fs::read)
        .collect::<std::io::Result<Vec<_>>>()?;
    let assert_unchanged = || -> Result<()> {
        for (path, bytes) in watched.iter().zip(&before) {
            ensure!(
                fs::read(path)? == *bytes,
                "Agent workflow changed {}",
                path.display()
            );
        }
        Ok(())
    };
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;

    let paths = smoke.paths();
    let listener = UnixListener::bind(paths.state_dir().join("agent.sock"))?;
    listener.set_nonblocking(true)?;
    let policy = paths.agent_policy_path();
    let providers = "[providers]\nunix_socket = \"state/agent.sock\"\n";
    fs::write(&policy, providers)?;
    let run = smoke.json(&["workflow", "run", revision])?;
    let id = run["id"].as_str().context("denied Agent run has no ID")?;
    let denied = smoke.await_run(id, "failed")?;
    assert_failed_check(smoke, id)?;
    let steps = denied["step_count"]
        .as_u64()
        .context("denied Agent run has no step count")?;
    let mut triage = Value::Null;
    for index in 1..steps {
        let step = smoke.json(&["workflow", "trace", id, &index.to_string()])?;
        if step["trace"]["node"] == "triage" {
            triage = step;
            break;
        }
    }
    ensure!(
        triage["trace"]["status"] == "failed"
            && triage["trace"]["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("not authorized for this revision")),
        "denied Agent run did not reach the revision authorization boundary: {triage}"
    );
    ensure!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == ErrorKind::WouldBlock),
        "an unauthorized run reached the Agent adapter"
    );
    assert_unchanged()?;

    fs::write(
        policy,
        format!(
            "timeout_seconds = 5\n{providers}\
             [[allow]]\ncapability = \"analyze_test_failure\"\nrevision = \"{revision}\"\n"
        ),
    )?;

    let mut approved = None;
    for approve in [false, true] {
        let run = smoke.json(&["workflow", "run", revision])?;
        let id = run["id"].as_str().context("Agent run has no ID")?;
        mock_agent(&listener, FAILED_CHECK_SUMMARY, TITLE)?;
        let waiting = smoke.await_run(id, "waiting")?;
        ensure!(
            waiting["detail"].as_str().is_some_and(|review| {
                review.contains(TITLE) && review.contains(RUST_OS_PROJECT)
            }),
            "approval review did not include the actual project and title"
        );
        assert_failed_check(smoke, id)?;
        assert_unchanged()?;
        ensure!(
            !smoke.cli(&["outline"])?.contains(TITLE),
            "Agent changed the Vault before approval"
        );
        smoke.decide_workflow_in_tui(id, approve)?;
        smoke.await_run(id, "succeeded")?;
        assert_unchanged()?;
        ensure!(
            smoke.cli(&["outline"])?.contains(TITLE) == approve,
            "Vault contents do not match the workflow approval decision"
        );
        if approve {
            approved = Some(id.to_owned());
        }
    }
    approved.context("Agent follow-up did not reach approval")
}

fn mock_agent(listener: &UnixListener, summary: &str, title: &str) -> Result<()> {
    let (mut stream, request) = receive_agent_request(listener)?;
    ensure!(
        request
            == json!({
                "schema": "mcbtodo.agent/v1",
                "capability": "analyze_test_failure",
                "inputs": {"summary": summary}
            }),
        "Agent received unexpected input: {request}"
    );
    send_agent_result(&mut stream, json!({"title": title}))
}

pub(super) fn receive_agent_request(listener: &UnixListener) -> Result<(UnixStream, Value)> {
    let mut stream = None;
    poll("workflow Agent connection", || match listener.accept() {
        Ok((client, _)) => {
            stream = Some(client);
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(false),
        Err(error) => Err(error.into()),
    })?;
    let mut stream = stream.context("missing Agent connection")?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    ensure!((1..=16_384).contains(&length), "invalid Agent request size");
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    Ok((stream, serde_json::from_slice(&payload)?))
}

pub(super) fn send_agent_result(stream: &mut UnixStream, outputs: Value) -> Result<()> {
    let reply = serde_json::to_vec(&json!({
        "schema": "mcbtodo.agent/v1",
        "outputs": outputs
    }))?;
    ensure!(reply.len() <= 16_384, "Agent response exceeds wire limit");
    stream.write_all(&(reply.len() as u32).to_be_bytes())?;
    stream.write_all(&reply)?;
    Ok(())
}
