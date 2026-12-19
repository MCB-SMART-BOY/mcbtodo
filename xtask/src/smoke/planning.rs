use super::*;

pub(super) fn exercise_planning(smoke: &Smoke<'_>, rust_os: &Path) -> Result<(String, String)> {
    let projects = smoke.mcp_call("list_projects", json!({}))?;
    ensure!(
        projects["projects"]
            .as_array()
            .is_some_and(|items| items.iter().any(|project| project["id"] == RUST_OS_PROJECT)),
        "MCP did not expose the Rust OS project"
    );
    // This phase runs before daemon startup. Exercise the offline calendar
    // here and the default, daemon-backed path after creating a time block.
    let vault = smoke.paths().vault_root();
    let calendar = |day| {
        smoke.json(&[
            "--vault",
            path_arg(&vault)?,
            "--timezone",
            "Asia/Shanghai",
            "calendar",
            "--date",
            day,
            "--json",
        ])
    };
    let opening = calendar("2026-11-20")?;
    ensure!(
        opening
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| {
                entry["id"] == RUST_OS_PROJECT
                    && entry["kind"] == "active_period"
                    && entry["busy"] == false
            })),
        "the Rust OS project did not appear as a non-busy activity period"
    );
    let deadline = calendar("2027-03-01")?;
    ensure!(
        deadline
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| {
                entry["id"] == RUST_OS_PROJECT
                    && entry["kind"] == "deadline"
                    && entry["busy"] == false
            })),
        "the project deadline did not appear on 2027-03-01"
    );

    let units = json!([
        {"id": READ_SPEC_UNIT, "title": "Read Sv39", "estimated_minutes": 60,
         "body": "- [ ] Record PTE flags and virtual address layout."},
        {"id": MAPPING_UNIT, "title": "Implement page mapping", "estimated_minutes": 120,
         "body": "- [ ] Map a virtual page to the requested physical page.", "depends_on": [READ_SPEC_UNIT]},
        {"id": TRANSLATION_UNIT, "title": "Implement address translation", "estimated_minutes": 90,
         "body": "- [ ] Resolve a mapped address with its page offset intact.", "depends_on": [READ_SPEC_UNIT]},
        {"id": TEST_UNIT, "title": "Test the page table", "estimated_minutes": 45,
         "body": "- [ ] Cover mapped and unmapped addresses and invalid page flags.", "depends_on": [MAPPING_UNIT, TRANSLATION_UNIT]}
    ]);
    let draft = json!({"task_id": MEMORY_TASK, "units": units});
    let diff = smoke.mcp_call("preview_work_unit_graph_diff", draft.clone())?;
    let edges = diff["added_edges"]
        .as_array()
        .context("missing Graph Diff edges")?;
    ensure!(
        diff["added_nodes"]
            .as_array()
            .is_some_and(|units| units.len() == 4)
            && diff["ready"] == json!([READ_SPEC_UNIT])
            && edges.len() == 4
            && [
                (READ_SPEC_UNIT, MAPPING_UNIT),
                (READ_SPEC_UNIT, TRANSLATION_UNIT),
                (MAPPING_UNIT, TEST_UNIT),
                (TRANSLATION_UNIT, TEST_UNIT)
            ]
            .iter()
            .all(|(from, to)| edges
                .iter()
                .any(|edge| edge["prerequisite"] == *from && edge["dependent"] == *to)),
        "Graph Diff did not expose the two parallel branches and their join: {diff}"
    );
    let propose = || -> Result<String> {
        let result = smoke.mcp_call("propose_work_unit_graph_diff", draft.clone())?;
        ensure!(
            result["graph_diff"] == diff,
            "queued Graph Diff differs from the validated preview"
        );
        Ok(result["proposal_id"]
            .as_str()
            .context("MCP did not return a proposal UUID")?
            .to_owned())
    };
    let work_units = || smoke.mcp_call("list_work_units", json!({"task_id": MEMORY_TASK}));

    let rejected = propose()?;
    smoke.cli(&["proposal", "reject", &rejected])?;
    let stale = propose()?;
    let task_path = rust_os.join("tasks/memory.md");
    let mut task = fs::read_to_string(&task_path)?;
    task.push_str("\nReviewed the acceptance plan.\n");
    fs::write(&task_path, task)?;
    let conflict = smoke.approve_proposal(&stale, false)?;
    ensure!(
        conflict.contains(&format!("stale revision for document {MEMORY_TASK}")),
        "proposal did not report the edited task's revision conflict: {conflict}"
    );
    let approved = propose()?;
    ensure!(
        work_units()?["work_units"] == json!([]),
        "pending, rejected, or stale proposals changed the Vault"
    );
    smoke.approve_proposal_in_tui(&approved)?;
    ensure!(
        work_units()?["work_units"]
            .as_array()
            .is_some_and(|units| units.len() == 4),
        "approval did not publish all four WorkUnits"
    );
    exercise_completion_parity(smoke, rust_os)?;

    let workflow_proposal = smoke.mcp_call(
        "propose_workflow_draft",
        json!({
            "graph": MCP_WORKFLOW_GRAPH,
            "sources": {
                "scripts/check.nu": STANDARD.encode(MCP_WORKFLOW_SOURCE.as_bytes())
            }
        }),
    )?;
    ensure!(
        workflow_proposal["status"] == "queued"
            && workflow_proposal["execution_authorized"] == false,
        "MCP workflow proposal was not queued for review only: {workflow_proposal}"
    );
    let workflow_proposal_id = workflow_proposal["proposal_id"]
        .as_str()
        .context("MCP workflow proposal has no ID")?;
    let workflow_revision = workflow_proposal["workflow_revision"]
        .as_str()
        .context("MCP workflow proposal has no revision")?
        .to_owned();
    ensure!(
        workflow_revision.len() == 64
            && !smoke
                .cli(&["workflow", "revisions"])?
                .lines()
                .any(|revision| revision == workflow_revision),
        "queued MCP workflow snapshot was published before human review"
    );
    smoke.approve_workflow_proposal_in_tui(workflow_proposal_id)?;
    ensure!(
        smoke
            .cli(&["workflow", "revisions"])?
            .lines()
            .any(|revision| revision == workflow_revision),
        "TUI approval did not publish the reviewed MCP workflow revision"
    );

    Ok((approved, workflow_revision))
}

fn exercise_completion_parity(smoke: &Smoke<'_>, project: &Path) -> Result<()> {
    let default_vault = smoke.paths().vault_root();
    let cli_vault = tempfile::tempdir()?;
    copy_fixture(&default_vault, cli_vault.path())?;
    let unit_path = format!("units/{READ_SPEC_UNIT}.md");
    let mcp_document = project.join(&unit_path);
    let cli_document = cli_vault.path().join("projects/rust-os").join(&unit_path);

    let before = fs::read(&mcp_document)?;
    let proposal = smoke.mcp_call(
        "propose_complete_work_unit",
        json!({"work_unit_id": READ_SPEC_UNIT}),
    )?;
    let proposal_id = proposal["proposal_id"]
        .as_str()
        .context("MCP did not return a completion proposal UUID")?;
    ensure!(
        fs::read(&mcp_document)? == before
            && smoke.cli(&["vault", "completion-events"])?.is_empty(),
        "pending completion proposal changed the Vault"
    );
    smoke.approve_proposal(proposal_id, true)?;
    smoke.cli(&["proposal", "apply", proposal_id])?;

    let cli_root = path_arg(cli_vault.path())?;
    let complete = [
        "--vault",
        cli_root,
        "vault",
        "complete",
        "--unit",
        READ_SPEC_UNIT,
    ];
    smoke.cli(&complete)?;
    smoke.cli(&complete)?;
    ensure!(
        fs::read(&mcp_document)? == fs::read(cli_document)?,
        "direct and approved completion wrote different Markdown"
    );

    let normalize = |output: String| -> Result<Value> {
        let mut event: Value = serde_json::from_str(&output)
            .context("expected exactly one completion event after a retry")?;
        ensure!(
            event["work_unit_id"] == READ_SPEC_UNIT,
            "unexpected event: {event}"
        );
        let fields = event
            .as_object_mut()
            .context("completion event isn't an object")?;
        ensure!(
            fields.remove("event_id").is_some() && fields.remove("occurred_at").is_some(),
            "missing completion event identity or timestamp"
        );
        Ok(event)
    };
    ensure!(
        normalize(smoke.cli(&["vault", "completion-events"])?)?
            == normalize(smoke.cli(&["--vault", cli_root, "vault", "completion-events"])?)?,
        "direct and approved completion recorded different event data"
    );
    Ok(())
}

pub(super) fn exercise_schedules(smoke: &Smoke<'_>, revision: &str) -> Result<()> {
    let due = (Utc::now() + TimeDelta::seconds(1)).to_rfc3339();
    let run = smoke.json(&["workflow", "run", revision, "--at", &due])?;
    let id = run["id"].as_str().context("one-time run has no ID")?;
    smoke.await_run(id, "waiting")?;
    smoke.cli(&["workflow", "reject", id, "review"])?;
    smoke.await_run(id, "succeeded")?;
    ensure!(
        smoke.cli(&["workflow", "artifact", id, "1"])? == "# Declined",
        "one-time run did not follow the rejection branch"
    );

    let interval = smoke.json(&[
        "workflow",
        "schedule",
        "interval",
        revision,
        "--from",
        &Utc::now().to_rfc3339(),
        "--seconds",
        "1",
    ])?;
    let schedule_id = interval["id"].as_str().context("interval has no ID")?;
    poll("first interval run", || {
        let page = smoke.json(&["workflow", "runs"])?;
        let runs = page["runs"].as_array().context("missing run page")?;
        Ok(runs.iter().any(|run| run["schedule_id"] == schedule_id))
    })?;
    smoke.cli(&["workflow", "schedule", "disable", schedule_id])?;
    Ok(())
}

pub(super) fn exercise_cron(smoke: &Smoke<'_>, revision: &str) -> Result<()> {
    let cron = smoke.json(&[
        "workflow",
        "schedule",
        "cron",
        revision,
        "0 23 * * *",
        "--zone",
        "Asia/Tokyo",
        "--missed",
        "run-once",
    ])?;
    let schedule_id = cron["id"].as_str().context("cron schedule has no ID")?;
    let persisted = smoke.json(&["workflow", "schedule", "inspect", schedule_id])?;
    ensure!(
        persisted["revision"] == revision
            && persisted["trigger"]["expression"] == "0 23 * * *"
            && persisted["trigger"]["timezone"] == "Asia/Tokyo"
            && persisted["missed"]["policy"] == "run_once"
            && persisted["next_at"]
                .as_str()
                .is_some_and(|time| time.ends_with("T14:00:00Z")),
        "cron did not persist the nightly 23:00 Asia/Tokyo schedule: {persisted}"
    );
    smoke.cli(&["workflow", "schedule", "disable", schedule_id])?;
    Ok(())
}

pub(super) fn exercise_dependency(
    temp: &Path,
    smoke: &Smoke<'_>,
    upstream: &str,
    daemon: &mut Daemon,
) -> Result<String> {
    let graph = temp.join("after-review.yaml");
    fs::write(
        &graph,
        r##"
schema: mcbtodo.workflow/v1
id: after-review
name: After review
entry: report
nodes:
  report: {kind: action, action: report.create}
literals:
  - {to: {node: report, port: summary}, value: "# Review finished"}
"##,
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    let schedule = smoke.json(&["workflow", "schedule", "dependency", revision, upstream])?;
    let schedule_id = schedule["id"].as_str().context("dependency has no ID")?;
    ensure!(
        schedule["trigger"]["upstream_revision"] == upstream
            && schedule["revision"] == revision
            && schedule["next_at"].is_null(),
        "dependency did not retain its pinned revisions: {schedule}"
    );

    let source = smoke.json(&["workflow", "run", upstream])?;
    let source_id = source["id"].as_str().context("upstream run has no ID")?;
    let waiting = smoke.await_run(source_id, "waiting")?;
    smoke.approve_workflow(source_id, "review", &waiting)?;
    smoke.await_run(source_id, "succeeded")?;

    let find_child = || -> Result<String> {
        let page = smoke.json(&["workflow", "runs"])?;
        let runs = page["runs"].as_array().context("missing run page")?;
        let mut children = runs.iter().filter(|run| run["schedule_id"] == schedule_id);
        let child = children.next().context("dependency did not queue a run")?;
        ensure!(
            children.next().is_none()
                && child["source_run_id"] == source_id
                && child["revision"] == revision,
            "unexpected dependency runs: {runs:?}"
        );
        Ok(child["id"]
            .as_str()
            .context("downstream run has no ID")?
            .to_owned())
    };
    let child = find_child()?;
    smoke.await_run(&child, "succeeded")?;
    daemon.stop()?;
    *daemon = smoke.start_daemon()?;
    smoke.cli(&["workflow", "run", upstream, "--run-id", source_id])?;
    ensure!(
        child == find_child()?
            && smoke.cli(&["workflow", "artifact", &child, "0"])? == "# Review finished",
        "dependency receipt or report changed after restart and repeated submission"
    );
    smoke.cli(&["workflow", "schedule", "disable", schedule_id])?;
    Ok(child)
}

pub(super) fn exercise_completion_trigger(
    smoke: &Smoke<'_>,
    downstream: &str,
    daemon: &mut Daemon,
) -> Result<(String, String)> {
    let run = smoke.json(&["workflow", "inspect", downstream])?;
    let revision = run["revision"].as_str().context("run has no revision")?;
    let rule = smoke.json(&[
        "workflow",
        "schedule",
        "work-unit-completed",
        revision,
        MAPPING_UNIT,
    ])?;
    let rule_id = rule["id"].as_str().context("completion rule has no ID")?;
    daemon.stop()?;
    smoke.cli(&["vault", "complete", "--unit", MAPPING_UNIT])?;
    let events = smoke.cli(&["vault", "completion-events"])?;
    let mut event_id = None;
    for line in events.lines() {
        let event: Value = serde_json::from_str(line)?;
        if event["work_unit_id"] == MAPPING_UNIT {
            ensure!(event_id.is_none(), "duplicate mapping completion");
            event_id = event["event_id"].as_str().map(str::to_owned);
        }
    }
    let event_id = event_id.context("offline completion did not write an event")?;
    *daemon = smoke.start_daemon()?;
    let find_run = || -> Result<Option<String>> {
        let page = smoke.json(&["workflow", "runs"])?;
        let runs = page["runs"].as_array().context("missing run page")?;
        let mut runs = runs.iter().filter(|run| run["schedule_id"] == rule_id);
        let Some(run) = runs.next() else {
            return Ok(None);
        };
        ensure!(
            runs.next().is_none()
                && run["source_event_id"] == event_id
                && run["revision"] == revision
                && run["source_run_id"].is_null(),
            "unexpected WorkUnit completion run: {run}"
        );
        Ok(Some(
            run["id"]
                .as_str()
                .context("completion run has no ID")?
                .to_owned(),
        ))
    };
    let mut completion = None;
    poll("offline WorkUnit completion trigger", || {
        completion = find_run()?;
        Ok(completion.is_some())
    })?;
    let completion = completion.context("completion trigger did not enqueue")?;
    smoke.await_run(&completion, "succeeded")?;
    daemon.stop()?;
    *daemon = smoke.start_daemon()?;
    smoke.cli(&["vault", "complete", "--unit", MAPPING_UNIT])?;
    ensure!(
        find_run()?.as_ref() == Some(&completion),
        "completion trigger lost its run on restart"
    );
    smoke.cli(&["workflow", "schedule", "disable", rule_id])?;
    Ok((completion, event_id))
}
