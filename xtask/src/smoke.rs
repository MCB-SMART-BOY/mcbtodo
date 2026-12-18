use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read, Write, stdin, stdout},
    num::NonZeroU16,
    os::unix::{
        fs::{PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{TimeDelta, Utc};
use mcbtodo_platform::{HomeViewPolicy, TuiTheme, WorkspacePaths};
use mcbtodo_protocol::worker::{self, DaemonMessage, WorkerMessage};
use rustix::{
    fs::{OFlags, fcntl_setfl},
    io::Errno,
    process::{Pid, Signal, kill_process},
    pty::{OpenptFlags, ioctl_tiocgptpeer, openpt, unlockpt},
    termios::{Winsize, tcsetwinsize},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod action_registry;
mod effect_receipts;
mod vault_journey;
mod work_query;
mod workflow_case4;
mod workflow_history;
pub(crate) use action_registry::run as action_registry;
pub(crate) use effect_receipts::run as effect_receipts;
pub(crate) use vault_journey::run as vault_journey;
pub(crate) use work_query::run as work_query;
pub(crate) use workflow_case4::run as workflow_case4;
pub(crate) use workflow_history::run as workflow_history;

#[cfg(test)]
mod latency;

const GRAPH: &str = r##"
schema: mcbtodo.workflow/v1
id: smoke
name: Smoke workflow
entry: review
nodes:
  review: {kind: approval}
  report: {kind: action, action: report.create}
  declined: {kind: action, action: report.create}
edges:
  - {from: review, to: report, when: approved}
  - {from: review, to: declined, when: rejected}
literals:
  - {to: {node: report, port: summary}, value: "# Approved"}
  - {to: {node: declined, port: summary}, value: "# Declined"}
"##;

const MCP_WORKFLOW_GRAPH: &str = r##"
schema: mcbtodo.workflow/v1
id: mcp-review-smoke
name: MCP review smoke
entry: check
nodes:
  check:
    kind: script
    runner: nushell
    source: scripts/check.nu
    timeout_seconds: 30
    capabilities: []
    outputs: {summary: string}
  report: {kind: action, action: report.create}
edges:
  - {from: check, to: report}
bindings:
  - {from: {node: check, port: summary}, to: {node: report, port: summary}}
"##;
const MCP_WORKFLOW_SOURCE: &str = "print 'MCP reviewed workflow'\n";

const MAPPING_UNIT: &str = "30000000-0000-4000-8000-000000000002";
const READ_SPEC_UNIT: &str = "30000000-0000-4000-8000-000000000001";
const TRANSLATION_UNIT: &str = "30000000-0000-4000-8000-000000000003";
const TEST_UNIT: &str = "30000000-0000-4000-8000-000000000004";
const RUST_OS_PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const MEMORY_TASK: &str = "20000000-0000-4000-8000-000000000001";

pub(crate) fn run(root: &Path, bin_dir: &Path, sandbox: bool) -> Result<()> {
    exercise_proposal_registry_menu(root, bin_dir, false).context("standalone Proposal actions")?;
    exercise_proposal_registry_menu(root, bin_dir, true).context("connected Proposal actions")?;
    exercise_proposal_review_conflicts(root, bin_dir)?;
    exercise_proposal_refresh_recovery(root, bin_dir)?;
    for (label, size, approve) in [
        ("normal", TERMINAL_SIZE, "a"),
        (
            "compact",
            TerminalSize {
                rows: NonZeroU16::new(6).unwrap(),
                columns: NonZeroU16::new(28).unwrap(),
            },
            ":proposal approve\r",
        ),
    ] {
        exercise_applying_workflow_review(root, bin_dir, size, approve)
            .with_context(|| format!("{label} Applying workflow proposal review"))?;
        println!("Applying workflow review passed in the {label} terminal");
    }
    workflow_history(root, bin_dir, None)?;
    action_registry(root, bin_dir)?;
    vault_journey(root, bin_dir, None)?;
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir(&home)?;
    let smoke = Smoke { bin_dir, home };
    let empty_path = temp.path().join("empty-path");
    fs::create_dir(&empty_path)?;
    let mut first_run = smoke.command("mcbtodo");
    first_run.env("PATH", &empty_path);
    drive_default_tui(
        first_run,
        &[
            ("Start mcbtodo-daemon", " t"),
            ("i status", "i"),
            ("Timer failed", "q"),
        ],
    )?;
    verify_first_run(&smoke)?;
    verify_daily_edits(bin_dir, temp.path().join("daily"))?;
    let projects = smoke.paths().vault_root().join("projects");
    fs::create_dir(&projects)?;
    let invalid_project = projects.join("invalid");
    fs::create_dir(&invalid_project)?;
    fs::write(invalid_project.join("project.md"), "---\ninvalid: [\n---\n")?;
    ensure!(
        !smoke
            .command("mcbtodo")
            .arg("validate")
            .output()?
            .status
            .success(),
        "the malformed document must fail local Vault validation"
    );
    drive_default_tui(smoke.command("mcbtodo"), &[("Start mcbtodo-daemon", "q")])?;
    fs::remove_dir_all(invalid_project)?;
    fs::remove_dir(projects)?;
    let settings_home = temp.path().join("settings-home");
    fs::create_dir(&settings_home)?;
    Smoke {
        bin_dir,
        home: settings_home,
    }
    .edit_settings_in_tui()?;
    let external_vault = temp.path().join("offline-vault");
    fs::create_dir(&external_vault)?;
    let work_item_vault = temp.path().join("work-item-vault");
    fs::create_dir(&work_item_vault)?;
    copy_fixture(&root.join("tests/fixtures/vault"), &work_item_vault)?;
    let work_item_client = || {
        let mut command = smoke.command("mcbtodo");
        command.arg("--vault").arg(&work_item_vault);
        command
    };
    exercise_work_item_capture(&work_item_vault, "explicit Vault", work_item_client)?;
    let mut compact_tui = smoke.command("mcbtodo");
    compact_tui
        .env("PATH", empty_path)
        .env("NO_COLOR", "1")
        .arg("--vault")
        .arg(external_vault)
        .args(["tui", "--date", "2026-11-20"]);
    Smoke::drive_terminal(
        compact_tui,
        TerminalSize {
            rows: NonZeroU16::new(6).unwrap(),
            columns: NonZeroU16::new(28).unwrap(),
        },
        &[
            ("Fri 20", "?"),
            ("Search Projects", "\x1b[F"),
            ("q   Quit", "\x1b[H"),
            ("Search Projects", "\x1b"),
            ("Fri 20", " "),
            ("c create", "\x1b[F"),
            ("? help", "\x1b[H"),
            ("c create", "\x1b"),
            ("Fri 20", "q"),
        ],
    )?;
    exercise_packaged_worker_rejects_malformed_prepare(bin_dir)?;
    let paths = smoke.paths();
    let vault = paths.vault_root();
    copy_fixture(&root.join("tests/fixtures/vault"), &vault)?;
    let rust_os = vault.join("projects/rust-os");
    fs::remove_dir_all(rust_os.join("units"))?;
    smoke.cli(&["validate"])?;
    exercise_packaged_supervisor_rejects_malformed_worker(temp.path(), bin_dir, root)?;
    exercise_packaged_supervisor_rejects_malformed_result(temp.path(), bin_dir, root)?;
    let (applied_proposal, mcp_workflow_revision) = exercise_planning(&smoke, &rust_os)?;

    let graph = temp.path().join("graph.yaml");
    fs::write(&graph, GRAPH)?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    ensure!(revision.len() == 64, "publication did not return a SHA-256");
    let mut daemon = smoke.start_daemon()?;
    smoke.watch_vault_in_tui(&mut daemon)?;
    let planned = smoke.create_time_block_in_tui()?;
    verify_daily_queries(&smoke, &planned)?;
    ensure!(
        smoke.json(&["workflow", "runs"])?["runs"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "approving an MCP workflow proposal unexpectedly enqueued a run"
    );
    let unauthorized = smoke.json(&["workflow", "run", &mcp_workflow_revision])?;
    let unauthorized_id = unauthorized["id"]
        .as_str()
        .context("MCP workflow run has no ID")?;
    let unauthorized = smoke.await_run(unauthorized_id, "failed")?;
    ensure!(
        unauthorized["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("authorization")),
        "MCP workflow publication unexpectedly authorized script execution: {unauthorized}"
    );
    smoke.cli(&["timer", "start", "--unit", MAPPING_UNIT])?;
    let status = smoke.json(&["timer", "status", "--json"])?;
    ensure!(
        status["state"] == "running" && status["session"]["work_unit_id"] == MAPPING_UNIT,
        "timer did not start for the mapping WorkUnit: {status}"
    );
    let report_day = status["session"]["started_at"]
        .as_str()
        .and_then(|stamp| stamp.get(..10))
        .context("focus session has no start date")?;
    let session_id = status["session"]["id"]
        .as_str()
        .context("focus session has no ID")?;
    smoke.drive_tui("UTC", &[("NORMAL", " ti"), (session_id, "q")])?;
    let elapsed_at_exit = smoke.json(&["timer", "status", "--json"])?["session"]["elapsed_seconds"]
        .as_u64()
        .context("focus session has no elapsed time after TUI exit")?;
    poll("focus time to advance after TUI exit", || {
        let current = smoke.json(&["timer", "status", "--json"])?;
        ensure!(
            current["state"] == "running" && current["session"]["id"] == status["session"]["id"],
            "the focus session stopped or changed when the TUI exited: {current}"
        );
        Ok(current["session"]["elapsed_seconds"]
            .as_u64()
            .is_some_and(|elapsed| elapsed > elapsed_at_exit))
    })?;
    smoke.cli(&["timer", "pause"])?;
    let paused = smoke.json(&["timer", "status", "--json"])?;
    ensure!(paused["state"] == "paused", "timer did not pause: {paused}");
    smoke.cli(&["timer", "stop"])?;
    let report = smoke.json(&["timer", "report", "--date", report_day, "--json"])?;
    ensure!(
        report["session_count"] == 1
            && report["by_work_unit"][0]["work_unit_id"] == MAPPING_UNIT
            && report["total_elapsed_seconds"] == paused["session"]["elapsed_seconds"]
            && report["by_work_unit"][0]["elapsed_seconds"] == report["total_elapsed_seconds"],
        "focus report did not preserve the mapping session's paused duration: {report}"
    );
    ensure!(
        smoke
            .cli(&["timer", "report", "--date", report_day])?
            .contains(MAPPING_UNIT),
        "Markdown focus report is missing the WorkUnit"
    );
    let run = smoke.json(&["workflow", "run", revision])?;
    let id = run["id"].as_str().context("enqueued run has no ID")?;
    smoke.await_run(id, "waiting")?;
    daemon.stop()?;
    daemon = smoke.start_daemon()?;
    let waiting = smoke.await_run(id, "waiting")?;
    smoke.approve_workflow(id, "review", &waiting)?;
    smoke.await_run(id, "succeeded")?;
    let step = smoke.json(&["workflow", "trace", id, "2"])?;
    ensure!(
        step["trace"]["node"] == "report",
        "expected the approved report step, got {step}"
    );
    ensure!(
        smoke.cli(&["workflow", "artifact", id, "2"])? == "# Approved",
        "unexpected artifact content"
    );
    exercise_schedules(&smoke, revision)?;
    let downstream = exercise_dependency(temp.path(), &smoke, revision, &mut daemon)?;
    let (completion, source_event) = exercise_completion_trigger(&smoke, &downstream, &mut daemon)?;
    let failed_check = if sandbox {
        let failed_check = exercise_sandbox(root, temp.path(), &smoke)?;
        exercise_interrupted_worker(temp.path(), &smoke, &mut daemon)?;
        exercise_packaged_worker_crash_after_effect(temp.path(), &smoke, &mut daemon)?;
        Some(failed_check)
    } else {
        exercise_cron(&smoke, revision)?;
        None
    };
    let completion_events = smoke.cli(&["vault", "completion-events"])?;
    let bundle = temp.path().join("backup");
    let restored_home = temp.path().join("restored");
    daemon.stop()?;
    smoke.cli(&["backup", path_arg(&bundle)?])?;
    smoke.cli(&["restore", path_arg(&bundle)?, path_arg(&restored_home)?])?;
    let restored = Smoke {
        bin_dir,
        home: restored_home,
    };
    restored.cli(&["validate"])?;
    ensure!(
        restored.cli(&["vault", "completion-events"])? == completion_events,
        "backup did not preserve WorkUnit completion events"
    );
    let restored_proposal = restored.json(&["proposal", "show", &applied_proposal])?;
    ensure!(
        restored_proposal["status"] == "applied",
        "backup did not preserve the applied proposal"
    );
    restored.cli(&["proposal", "apply", &applied_proposal])?;
    let mut restored_daemon = restored.start_daemon()?;
    let restored_report = restored.json(&["timer", "report", "--date", report_day, "--json"])?;
    ensure!(
        restored_report == report,
        "backup changed the focus report: expected {report}, got {restored_report}"
    );
    restored.await_run(id, "succeeded")?;
    restored.await_run(&downstream, "succeeded")?;
    ensure!(
        restored.await_run(&completion, "succeeded")?["source_event_id"] == source_event,
        "backup did not preserve the completion trigger's source event"
    );
    let mut before: Option<String> = None;
    let mut found_notification = false;
    loop {
        let page = if let Some(cursor) = &before {
            restored.json(&["notifications", "--before", cursor])?
        } else {
            restored.json(&["notifications"])?
        };
        found_notification |= page["notifications"].as_array().is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry["run_id"] == id && entry["state"] == "succeeded")
        });
        let Some(cursor) = page["next_before"].as_str() else {
            break;
        };
        before = Some(cursor.to_owned());
    }
    ensure!(
        found_notification,
        "backup did not preserve the terminal workflow notification for run {id}"
    );
    ensure!(
        restored.cli(&["workflow", "artifact", id, "2"])? == "# Approved",
        "backup did not preserve the artifact"
    );
    if let Some(failed_check) = failed_check {
        assert_failed_check(&restored, &failed_check)?;
    }
    restored_daemon.stop()?;
    println!("Workspace smoke test passed");
    Ok(())
}

fn verify_first_run(smoke: &Smoke<'_>) -> Result<()> {
    let paths = smoke.paths();
    let config = paths.config_path();
    let workspace = paths.data_dir();
    let state = paths.state_dir();
    let vault = paths.vault_root();
    ensure!(config.is_file(), "init did not create the user config");
    let original_config = fs::read(&config)?;

    for path in [&workspace, &state, &vault] {
        ensure!(
            fs::metadata(path)?.permissions().mode() & 0o777 == 0o700,
            "{} is not private",
            path.display()
        );
    }
    ensure!(
        fs::metadata(&config)?.permissions().mode() & 0o777 == 0o600,
        "user config is not private"
    );

    smoke.cli(&["init"])?;
    ensure!(
        fs::read(&config)? == original_config,
        "repeated init overwrote the existing config"
    );
    let doctor = smoke.json(&["doctor", "--json"])?;
    ensure!(
        doctor["ok"].as_bool().unwrap_or(false)
            && doctor["checks"].as_array().is_some_and(|checks| checks
                .iter()
                .any(|check| { check["id"] == "daemon" && check["status"] == "offline" })),
        "fresh initialized workspace did not pass doctor: {doctor}"
    );
    Ok(())
}

fn verify_day_plan(smoke: &Smoke<'_>, before: &Value) -> Result<()> {
    let show = ["show", "起草", "--json"];
    let board = ["workbench", "--date", "2026-12-18", "--json"];
    let original = smoke.json(&board)?;
    let draft = smoke.json(&[
        "plan",
        "draft",
        "--schedule",
        "起草",
        "2026-12-18T11:30",
        "12:30",
        "--schedule",
        "查资料",
        "2026-12-18T14:00",
        "15:00",
        "--due",
        "复核",
        "2026-12-21",
        "--json",
    ])?;
    ensure!(
        draft["conflicts"].as_array().is_some_and(|v| !v.is_empty())
            && smoke.json(&board)? == original,
        "missing conflict or draft modified the board"
    );
    let id = draft["id"].as_str().context("expected plan ID")?;
    let revised = smoke.json(&[
        "plan",
        "revise",
        id,
        "--proof",
        draft["proof"].as_str().context("draft proof")?,
        "--only",
        "1,2",
        "--time",
        "1",
        "2026-12-18T12:00",
        "13:00",
        "--json",
    ])?;
    ensure!(
        revised["conflicts"] == json!([]) && revised["rows"][2]["selected"] == false,
        "bad selection"
    );
    let result = smoke.json(&[
        "plan",
        "apply",
        id,
        "--proof",
        revised["proof"].as_str().context("revised proof")?,
        "--json",
    ])?;
    ensure!(
        result["status"] == "applied"
            && smoke.json(&board)?["timeline"]
                .as_array()
                .is_some_and(|v| v.len() == 4),
        "wrong timeline after selected changes"
    );
    let preview = smoke.json(&["plan", "show", id, "--json"])?;
    let undone = smoke.json(&[
        "plan",
        "undo",
        id,
        "--proof",
        preview["proof"].as_str().context("undo proof")?,
        "--json",
    ])?;
    ensure!(
        undone["status"] == "undone"
            && smoke.json(&board)? == original
            && smoke.json(&show)?["data"] == before["data"],
        "batch undo lost original work"
    );
    Ok(())
}

fn verify_daily_edits(bin_dir: &Path, home: PathBuf) -> Result<()> {
    fs::create_dir(&home)?;
    let smoke = Smoke { bin_dir, home };
    let mcb = |args: &[&str]| smoke.run_cli("mcb", args);
    mcb(&["init"])?;
    let mut daemon = smoke.start_daemon()?;
    ensure!(
        mcb(&["next", "--ids"])?.is_empty(),
        "expected a fresh workspace"
    );
    let first = mcb(&["add", "起草", "--ids"])?;
    let review = mcb(&["add", "复核", "--after", first.trim(), "--ids"])?;
    ensure!(mcb(&["why", "复核", "--ids"])? == first, "missing blocker");
    mcb(&["inbox", "查资料"])?;
    mcb(&["inbox", "file", "查资料"])?;
    ensure!(
        mcb(&["inbox", "--ids"])?.is_empty(),
        "assigned note still visible"
    );
    mcb(&["due", "起草", "2026-12-20"])?;
    mcb(&["schedule", "起草", "2026-12-18T09:00", "10:00"])?;
    mcb(&["schedule", "查资料", "2026-12-18T11:00", "12:00"])?;
    let show = ["show", "起草", "--json"];
    let before = smoke.json(&show)?;
    verify_day_plan(&smoke, &before)?;
    // Batch apply and undo each advance the query version even after exact restoration.
    let before = smoke.json(&show)?;
    let preview = smoke.json(&[
        "move",
        "起草",
        "2026-12-18T10:30",
        "11:30",
        "--preview",
        "--json",
    ])?;
    ensure!(
        preview["preview"] == true
            && preview["conflicts"][0]["title"] == "查资料"
            && smoke.json(&show)? == before,
        "preview changed work or missed the conflict"
    );
    mcb(&["move", "起草", "2026-12-18T10:00", "11:00"])?;
    ensure!(
        mcb(&["why", "复核", "--ids"])? == first,
        "scheduling unlocked work"
    );
    ensure!(
        mcb(&["done", "起草", "--ids"])? == review,
        "wrong unlock set"
    );
    daemon.stop()?;
    let mut daemon = smoke.start_daemon()?;
    let work = smoke.json(&show)?;
    let data = &work["data"];
    ensure!(
        data["blocks"].as_array().is_some_and(|b| b.len() == 1)
            && data["blocks"][0]["when"]["start"]
                .as_str()
                .is_some_and(|s| s.contains("T10:00:"))
            && data["item"]["deadline"]["value"] == "2026-12-20"
            && data["item"]["status"] == "completed"
            && mcb(&["done", "起草", "--ids"])?.is_empty()
            && mcb(&["why", "复核", "--ids"])?.is_empty(),
        "restart lost schedule, deadline or completion state"
    );
    daemon.stop()?;
    Ok(())
}

fn verify_daily_queries(smoke: &Smoke<'_>, planned: &Value) -> Result<()> {
    let short = |args: &[&str]| smoke.run_cli("mcb", args);
    let expected = format!("{MAPPING_UNIT}\n{TRANSLATION_UNIT}\n");
    ensure!(
        short(&["next", "--ids"])? == expected
            && short(&["why", "Test the page table", "--ids"])? == expected,
        "the two ready branches must also be the test's direct blockers"
    );

    let mut batch = smoke
        .command("mcb")
        .args(["show", "--stdin", "--summary", "--ids"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    batch
        .stdin
        .take()
        .context("missing batch input")?
        .write_all(expected.as_bytes())?;
    let result = batch.wait_with_output()?;
    ensure!(
        result.status.success() && result.stdout == expected.as_bytes(),
        "batch did not preserve ordered ready IDs"
    );
    let show = ["show", MAPPING_UNIT, "--json"];
    let page: Value = serde_json::from_str(&short(&show)?)?;
    let data = &page["data"];
    ensure!(
        page == smoke.json(&show)?
            && data["item"]["id"] == MAPPING_UNIT
            && page["total"] == 3
            && data["blocks"][0]["when"]["start"].is_string()
            && data["prerequisites"][0]["id"] == READ_SPEC_UNIT
            && data["dependents"][0]["id"] == TEST_UNIT,
        "both CLI names must return the same version and direct links: {page}"
    );
    let today: Value = serde_json::from_str(&short(&["today", "--date", "2026-11-20", "--json"])?)?;
    // The storage projection groups by source. Today is chronological.
    let by_source = |rows: &Value| -> Result<Vec<String>> {
        let mut values = rows
            .as_array()
            .context("calendar items")?
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>();
        values.sort_unstable();
        Ok(values)
    };
    ensure!(
        today["version"].is_string()
            && today["version"] == page["version"]
            && by_source(&today["data"]["items"])? == by_source(planned)?,
        "the daemon's calendar must include the TUI time block at the same version: {today}"
    );
    Ok(())
}

fn exercise_proposal_review_conflicts(root: &Path, bin_dir: &Path) -> Result<()> {
    let mut failures = Vec::new();
    for (approve, change_at_prompt, keys) in [
        (true, false, "a"),
        (true, false, ":proposal approve\r"),
        (true, true, "a"),
        (true, true, ":proposal approve\r"),
        (false, false, "x"),
        (false, false, ":proposal reject\r"),
    ] {
        let timing = if change_at_prompt {
            "during confirmation"
        } else {
            "after showing detail"
        };
        match proposal_review_conflict(root, bin_dir, approve, change_at_prompt, keys) {
            Ok(()) => println!("Proposal review passed for {keys:?} with a change {timing}"),
            Err(error) => failures.push(format!("{keys:?}, change {timing}: {error:#}")),
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

fn proposal_review_conflict(
    root: &Path,
    bin_dir: &Path,
    approve: bool,
    change_at_prompt: bool,
    keys: &str,
) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: home.path().to_owned(),
    };
    let paths = smoke.paths();
    paths.initialize()?;
    let relative = "projects/rust-os/project.md";
    let source = paths.vault_root().join(relative);
    let project = source.parent().context("fixture project directory")?;
    fs::create_dir_all(project)?;
    fs::copy(root.join("tests/fixtures/vault").join(relative), &source)?;
    let original = fs::read(&source)?;
    let queued = smoke.mcp_call(
        "propose_capture_task",
        json!({"project_id": RUST_OS_PROJECT, "title": "Reviewed task", "body": "Fixture body."}),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let directory = paths.proposals_dir();
    let proposal_path = directory.join(format!("{id}.json"));
    let mut changed: Value = serde_json::from_slice(&fs::read(&proposal_path)?)?;
    let result_id = changed["result_id"].as_str().context("result UUID")?;
    let target = project.join("tasks").join(format!("{result_id}.md"));
    changed["operation"]["title"] = json!("Replacement task");
    let replacement = serde_json::to_vec(&changed)?;
    let replace_record = || -> Result<()> {
        let _lock = fs::OpenOptions::new()
            .write(true)
            .open(directory.join(".lock"))?;
        _lock.lock()?;
        fs::write(&proposal_path, &replacement)?;
        Ok(())
    };

    let mut command = smoke.command("mcbtodo");
    command.args(["--timezone", "UTC", "tui", "--date", "2026-11-20"]);
    let (mut child, mut master) = Smoke::terminal(command, TERMINAL_SIZE)?;
    let mut terminal = TERMINAL_SIZE.parser();
    let mut wait = |master: &mut fs::File, marker| {
        wait_for_terminal_marker(&mut child, master, &mut terminal, marker)
    };
    wait(&mut master, "Month")?;
    master.write_all(b":proposals\r")?;
    wait(&mut master, "Enter review")?;
    master.write_all(b"\r")?;
    wait(&mut master, "a approve")?;
    wait(&mut master, "Reviewed task")?;
    if !change_at_prompt {
        replace_record()?;
    }
    master.write_all(keys.as_bytes())?;
    if approve {
        wait(&mut master, "Type 'apply' to confirm: ")?;
        if change_at_prompt {
            replace_record()?;
        }
        master.write_all(b"apply\n")?;
    }
    let expected = "Enter to review again";
    poll("proposal decision result", || {
        let mut chunk = Vec::new();
        read_terminal(&mut master, &mut chunk)?;
        terminal.process(&chunk);
        let screen = terminal.screen().contents();
        Ok([
            expected,
            "Applied proposal",
            "Rejected proposal",
            "proposal changed during review",
        ]
        .iter()
        .any(|marker| screen.contains(marker)))
    })?;
    let after: Value = serde_json::from_slice(&fs::read(&proposal_path)?)?;
    ensure!(
        fs::read(&proposal_path)? == replacement
            && fs::read_dir(&directory)?.count() == 2
            && fs::read(&source)? == original
            && fs::read_dir(project)?.count() == 1,
        "stale decision changed the queue or Vault (status {}, task created {})",
        after["status"],
        target.exists()
    );
    let feedback = terminal.screen().contents();
    ensure!(
        feedback.contains(expected),
        "Missing review prompt:\n{feedback}"
    );

    master.write_all(b"\r")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "Replacement task")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "a approve")?;
    master.write_all(keys.as_bytes())?;
    if approve {
        wait_for_terminal_marker(
            &mut child,
            &mut master,
            &mut terminal,
            "Type 'apply' to confirm: ",
        )?;
        master.write_all(b"apply\n")?;
    }
    wait_for_terminal_marker(
        &mut child,
        &mut master,
        &mut terminal,
        if approve {
            "Applied proposal"
        } else {
            "Rejected proposal"
        },
    )?;
    let receipt = smoke.json(&["proposal", "show", id])?;
    if approve {
        ensure!(
            receipt["status"] == "applied"
                && fs::read_to_string(&target)?.contains("Replacement task"),
            "the current review did not apply the replacement task"
        );
    } else {
        ensure!(
            receipt["status"] == "rejected" && fs::read_dir(project)?.count() == 1,
            "the current review did not reject the replacement without a Vault write"
        );
    }
    master.write_all(b"\x1b")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "NORMAL")?;
    master.write_all(b"q")?;
    poll("TUI exit after proposal review", || {
        let Some(status) = child.0.try_wait()? else {
            return Ok(false);
        };
        ensure!(status.success(), "TUI exited with {status}");
        Ok(true)
    })
}

fn exercise_proposal_registry_menu(root: &Path, bin_dir: &Path, connected: bool) -> Result<()> {
    const F4: &str = "\x1bOS";
    const TITLE: &str = "提案 Café";
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let paths = smoke.paths();
    let vault = if connected {
        paths.vault_root()
    } else {
        let external = home.path().join("explicit-vault");
        fs::create_dir(&external)?;
        copy_fixture(&root.join("tests/fixtures/vault"), &external)?;
        fs::write(paths.config_path(), "tui_theme = \"high-contrast\"\n")?;
        fs::write(
            paths.keymap_path(),
            "[keys]\nspace = '空'\ncommand = '；'\n",
        )?;
        external
    };
    let client = || {
        let mut command = smoke.command("mcbtodo");
        if !connected {
            command.arg("--vault").arg(&vault);
        }
        command
    };
    let queued = Smoke::mcp_call_with(
        client(),
        "propose_capture_task",
        json!({"project_id": RUST_OS_PROJECT, "title": TITLE, "body": "Registry smoke fixture."}),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let mut command = client();
    command.env_remove("NO_COLOR");
    let (_daemon, size, label) = if connected {
        command.env("NO_COLOR", "1");
        (
            Some(smoke.start_daemon()?),
            TerminalSize {
                rows: NonZeroU16::new(8).unwrap(),
                columns: NonZeroU16::new(28).unwrap(),
            },
            "connected 28×8 NO_COLOR",
        )
    } else {
        (
            None,
            TERMINAL_SIZE,
            "explicit Vault 100×30 high contrast with Unicode keymap",
        )
    };

    let original = work_query::fingerprint(&vault)?;
    let mut tui = ProposalPty::open_command(command, size)?;
    tui.step("", "Month")?;
    if connected {
        tui.step(" ", "Actions")?;
    } else {
        tui.step(
            "；proposal approve\r",
            "Open the proposal list with :proposals first",
        )?;
        tui.step("空", "a AI proposals")?;
    }
    tui.step("a", "Enter review")?;
    let list_menu = tui.step(F4, "Refresh proposals")?;
    ensure!(list_menu.contains("Enter run  Esc back"), "{list_menu}");
    if !connected {
        ensure!(
            tui.screen.screen().cell(2, 0).is_some_and(|cell| {
                cell.contents() == "┌" && cell.fgcolor() == vt100::Color::Idx(15)
            }),
            "Proposal actions lost the high-contrast border:\n{list_menu}"
        );
    }
    tui.step("\r", "Enter review")?;
    tui.step(F4, "Review proposal")?;
    tui.step("j\r", "AI proposal")?;
    let detail_menu = tui.step(F4, "Approve proposal")?;
    ensure!(
        detail_menu.contains("Reject proposal"),
        "pending Proposal actions lost rejection:\n{detail_menu}"
    );
    tui.step("\x1b", "AI proposal")?;
    ensure!(
        work_query::fingerprint(&vault)? == original,
        "opening, refreshing, reviewing or closing the menu changed the Vault"
    );

    if connected {
        tui.step(F4, "Approve proposal")?;
        tui.step("\r", "Type 'apply' to confirm: ")?;
        ensure!(
            work_query::fingerprint(&vault)? == original
                && smoke.json(&["proposal", "show", id])?["status"] == "pending",
            "F4 approval wrote before the typed confirmation"
        );
        tui.step("apply\n", "Applied proposal")?;
        ensure!(
            smoke.json(&["proposal", "show", id])?["status"] == "applied"
                && smoke.cli(&["outline", "--daemon"])?.contains(TITLE),
            "approval was not reflected in the queue and Daemon Outline"
        );
    } else {
        let unicode = tui.step("", TITLE)?;
        println!("Proposal registry PTY ({label}) Unicode preview:\n{unicode}");
        tui.step(F4, "Reject proposal")?;
        tui.step("j\r", "Rejected proposal")?;
        let output = client().args(["proposal", "show", id]).output()?;
        ensure!(output.status.success(), "could not read rejection receipt");
        let receipt: Value = serde_json::from_slice(&output.stdout)?;
        ensure!(
            receipt["status"] == "rejected" && work_query::fingerprint(&vault)? == original,
            "F4 rejection did not record the decision with zero Vault writes"
        );
        ensure!(
            !paths.socket_path().exists(),
            "standalone smoke opened a socket"
        );
    }
    tui.quit()?;
    println!("Proposal registry PTY ({label}) list menu:\n{list_menu}");
    println!("Proposal registry PTY ({label}) detail menu:\n{detail_menu}");
    Ok(())
}

fn exercise_proposal_refresh_recovery(root: &Path, bin_dir: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let mut proposals = ["Refresh alpha", "Refresh beta", "Refresh gamma"]
        .into_iter()
        .map(|title| {
            let queued = smoke.mcp_call(
                "propose_capture_task",
                json!({"project_id": RUST_OS_PROJECT, "title": title, "body": "Refresh fixture."}),
            )?;
            let id = queued["proposal_id"].as_str().context("proposal UUID")?;
            Ok((id.to_owned(), title))
        })
        .collect::<Result<Vec<_>>>()?;
    proposals.sort_unstable();
    let (expected_id, expected_title) = &proposals[2];
    let broken = smoke
        .paths()
        .proposals_dir()
        .join(format!("{}.json", proposals[0].0));

    let mut tui = ProposalPty::open(&smoke, TERMINAL_SIZE)?;
    tui.step("", "Month")?;
    tui.step(":proposals\r", "Enter review")?;
    tui.step(
        "jj",
        &format!("› pending · Capture task · {expected_title}"),
    )?;
    fs::write(&broken, b"{")?;
    let unavailable = "Proposal list unavailable";
    let failed = tui.step("r", unavailable)?;
    ensure!(
        !failed.contains("Enter review") && !failed.contains("Capture task"),
        "stale rows or review hint after refresh:\n{failed}"
    );
    let command = tui.step("\r:proposal review", ":proposal review")?;
    ensure!(
        command.contains(unavailable),
        "Enter left the unavailable list:\n{command}"
    );
    let command = tui.step("\r:proposal refresh", ":proposal refresh")?;
    ensure!(
        command.contains(unavailable),
        ":proposal review left the unavailable list:\n{command}"
    );
    tui.step("\r", "r refresh  Esc back")?;
    fs::remove_file(broken)?;
    tui.step(":proposal refresh\r", "Enter review")?;
    tui.step("", &format!("› pending · Capture task · {expected_title}"))?;
    let detail = tui.step("\r", "x reject")?;
    ensure!(
        detail.contains(expected_title),
        "recovered review showed a different proposal:\n{detail}"
    );
    tui.step("x", "Rejected proposal")?;
    ensure!(
        smoke.json(&["proposal", "show", expected_id])?["status"] == "rejected",
        "the recovered list did not review and reject the previously selected proposal"
    );
    tui.quit()?;
    println!("Proposal refresh failure and UUID focus recovery passed");
    Ok(())
}

fn exercise_applying_workflow_review(
    root: &Path,
    bin_dir: &Path,
    size: TerminalSize,
    approve: &str,
) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let queued = smoke.mcp_call(
        "propose_workflow_draft",
        json!({
            "graph": MCP_WORKFLOW_GRAPH,
            "sources": { "scripts/check.nu": STANDARD.encode(MCP_WORKFLOW_SOURCE) }
        }),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let revision = queued["workflow_revision"]
        .as_str()
        .context("workflow revision")?;
    let path = smoke.paths().proposals_dir().join(format!("{id}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path)?)?;
    record["status"] = json!("applying");
    let applying = serde_json::to_vec(&record)?;
    fs::write(&path, &applying)?;

    let mut tui = ProposalPty::open(&smoke, size)?;
    tui.step("", "Month")?;
    tui.step(":proposals\r", "applying")?;
    let detail = tui.step("\r", "a approve")?;
    ensure!(
        detail.contains("Workflow snapshot") && !detail.contains("x reject"),
        "incorrect Applying detail actions:\n{detail}"
    );
    for (keys, marker) in [
        ("x:proposal reject", ":proposal reject"),
        ("\r", "a approve"),
    ] {
        let screen = tui.step(keys, marker)?;
        ensure!(
            screen.contains("Workflow snapshot") && !screen.contains("Proposal reject failed"),
            "Applying rejection left the detail or reached the queue:\n{screen}"
        );
    }
    ensure!(
        fs::read(&path)? == applying && smoke.cli(&["workflow", "revisions"])?.is_empty(),
        "an Applying rejection changed the proposal or published its revision"
    );
    tui.step(approve, "Type 'apply' to confirm: ")?;
    ensure!(
        fs::read(&path)? == applying,
        "Applying workflow was approved before confirmation"
    );
    tui.step("apply\n", "Enter review")?;
    ensure!(
        smoke.json(&["proposal", "show", id])?["status"] == "applied"
            && smoke.cli(&["workflow", "revisions"])?.trim() == revision,
        "Applying workflow did not publish the exact reviewed revision"
    );
    tui.quit()
}

struct ProposalPty {
    child: Daemon,
    master: fs::File,
    screen: vt100::Parser,
}

impl ProposalPty {
    fn open(smoke: &Smoke<'_>, size: TerminalSize) -> Result<Self> {
        Self::open_command(smoke.command("mcbtodo"), size)
    }

    fn open_command(mut command: Command, size: TerminalSize) -> Result<Self> {
        command.args(["--timezone", "UTC", "tui", "--date", "2026-11-20"]);
        let (child, master) = Smoke::terminal(command, size)?;
        Ok(Self {
            child,
            master,
            screen: size.parser(),
        })
    }

    fn step(&mut self, keys: &str, marker: &str) -> Result<String> {
        self.master.write_all(keys.as_bytes())?;
        wait_for_terminal_marker(&mut self.child, &mut self.master, &mut self.screen, marker)?;
        Ok(self.screen.screen().contents())
    }

    fn quit(&mut self) -> Result<()> {
        self.master.write_all(b":quit\r")?;
        poll("TUI exit after proposal review", || {
            let Some(status) = self.child.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "TUI exited with {status}");
            Ok(true)
        })
    }
}

fn exercise_planning(smoke: &Smoke<'_>, rust_os: &Path) -> Result<(String, String)> {
    let projects = smoke.mcp_call("list_projects", json!({}))?;
    ensure!(
        projects["projects"]
            .as_array()
            .is_some_and(|items| items.iter().any(|project| project["id"] == RUST_OS_PROJECT)),
        "MCP did not expose the Rust OS project"
    );
    let calendar = |day| {
        smoke.json(&[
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

fn exercise_schedules(smoke: &Smoke<'_>, revision: &str) -> Result<()> {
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

fn exercise_cron(smoke: &Smoke<'_>, revision: &str) -> Result<()> {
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

fn exercise_dependency(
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

fn exercise_completion_trigger(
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

fn exercise_sandbox(root: &Path, temp: &Path, smoke: &Smoke<'_>) -> Result<String> {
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
        .command("mcb")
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
            && receipt["projection_updated"] == true
            && receipt["unlocked"][0]["id"] == TEST_UNIT,
        "completion did not unlock the test branch: {receipt}"
    );
    ensure!(
        smoke
            .run_cli("mcb", &["done", TRANSLATION_UNIT, "--ids"])?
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
    let build_dir = tempfile::tempdir_in(smoke.bin_dir)?;
    let executable = build_dir.path().join("mcbtodo-stdio-plugin-probe");
    let configured_executable = plugin_dir.join("probe");
    fs::write(&source, include_str!("plugin_probe.rs"))?;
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

fn exercise_packaged_worker_rejects_malformed_prepare(bin_dir: &Path) -> Result<()> {
    let worker = bin_dir.join("mcbtodo-worker");
    let mut child = Command::new(&worker)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting packaged Worker at {}", worker.display()))?;
    child
        .stdin
        .as_mut()
        .context("packaged Worker stdin is unavailable")?
        .write_all(&[0, 0, 0, 1, b'x'])
        .context("sending malformed Prepare frame to packaged Worker")?;
    drop(child.stdin.take());

    let output = child
        .wait_with_output()
        .context("waiting for packaged Worker to reject malformed Prepare")?;
    ensure!(
        !output.status.success() && output.stdout.is_empty(),
        "packaged Worker accepted malformed Prepare or emitted readiness"
    );
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("reading worker preparation"),
        "packaged Worker rejection did not identify the preparation stage: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

fn exercise_worker_failure(temp: &Path, smoke: &Smoke<'_>) -> Result<()> {
    let graph_dir = temp.join("worker-failure");
    fs::create_dir_all(&graph_dir)?;
    fs::write(graph_dir.join("fail.sh"), b"exit 23\n")?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: packaged-worker-failure
name: Packaged Worker failure
entry: fail
nodes:
  fail: {kind: script, runner: bash, source: fail.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;

    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "fail"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("packaged Worker failure run has no ID")?;
    let failed = smoke.await_run(id, "failed")?;
    ensure!(
        failed["step_count"] == 1,
        "packaged Worker failure was not durably recorded: {failed}"
    );
    let trace = smoke.json(&["workflow", "trace", id, "0"])?;
    ensure!(
        trace["trace"]["node"] == "fail"
            && trace["trace"]["status"] == "failed"
            && trace["trace"]["reason"]
                .as_str()
                .is_some_and(packaged_worker_failure_reason_is_valid),
        "packaged Worker failure trace did not preserve the process failure: {trace}"
    );
    Ok(())
}

fn packaged_worker_failure_reason_is_valid(reason: &str) -> bool {
    reason.lines().next() == Some("script exited with exit status: 23")
}

fn exercise_packaged_supervisor_rejects_malformed_worker(
    temp: &Path,
    bin_dir: &Path,
    root: &Path,
) -> Result<()> {
    let fixture_dir = temp.join("malformed-worker-fixture");
    let home = fixture_dir.join("home");
    let fault_bin = fixture_dir.join("bin");
    fs::create_dir_all(&home)?;
    fs::create_dir(&fault_bin)?;
    for binary in ["mcbtodo", "mcbtodo-daemon"] {
        let source = bin_dir.join(binary);
        let target = fault_bin.join(binary);
        fs::copy(&source, &target).with_context(|| format!("copying {}", source.display()))?;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
    }

    let pid_file = home.join("worker.pid");
    let worker = fault_bin.join("mcbtodo-worker");
    fs::write(
        &worker,
        b"#!/bin/sh\nprintf '%s\\n' \"$$\" > \"$HOME/worker.pid\"\n\
          until [ -e \"$HOME/send-readiness\" ]; do sleep 0.05; done\n\
          printf '\\000\\000\\000\\001x'\nsleep 30\n",
    )?;
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700))?;

    let smoke = Smoke {
        bin_dir: &fault_bin,
        home,
    };
    smoke.cli(&["init"])?;
    copy_fixture(
        &root.join("tests/fixtures/vault"),
        &smoke.paths().vault_root(),
    )?;

    let graph_dir = fixture_dir.join("graph");
    fs::create_dir(&graph_dir)?;
    fs::write(graph_dir.join("noop.sh"), b"exit 0\n")?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: malformed-worker-supervision
name: Malformed Worker supervision
entry: run
nodes:
  run: {kind: script, runner: bash, source: noop.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    let mut daemon = smoke.start_daemon()?;
    smoke.cli(&["workflow", "authorize-script", revision, "run"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("malformed Worker run has no ID")?;
    let pid = wait_for_worker_pid(&pid_file)?;
    // Hold Ready until the CLI completes a timer round trip. A synchronous
    // handshake cannot process those IPC messages before its startup deadline.
    smoke.cli(&["timer", "start"])?;
    smoke.cli(&["timer", "pause"])?;
    let paused = smoke.json(&["timer", "status", "--json"])?;
    ensure!(
        paused["state"] == "paused"
            && smoke.json(&["workflow", "inspect", id])?["state"] == "running",
        "Daemon did not service timer IPC while awaiting Worker Ready"
    );
    fs::write(smoke.home.join("send-readiness"), b"")?;
    let failed = smoke.await_run(id, "failed")?;
    ensure!(
        failed["step_count"] == 0
            && failed["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("Worker failed readiness handshake")),
        "packaged Daemon accepted a malformed Worker readiness frame: {failed}"
    );
    let proc_entry = Path::new("/proc").join(pid.to_string());
    ensure!(
        !proc_entry.exists(),
        "packaged Daemon did not terminate and reap malformed Worker {pid}"
    );
    daemon.stop()?;
    Ok(())
}

fn wait_for_worker_pid(pid_file: &Path) -> Result<u32> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match fs::read_to_string(pid_file) {
            Ok(contents) if contents.ends_with('\n') => {
                return contents.trim().parse().context("parsing Worker pid");
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("reading Worker pid"),
        }
        ensure!(Instant::now() < deadline, "Worker did not write its pid");
        thread::sleep(Duration::from_millis(20));
    }
}

fn exercise_packaged_supervisor_rejects_malformed_result(
    temp: &Path,
    bin_dir: &Path,
    root: &Path,
) -> Result<()> {
    let fixture_dir = temp.join("malformed-result-fixture");
    let home = fixture_dir.join("home");
    let fault_bin = fixture_dir.join("bin");
    fs::create_dir_all(&home)?;
    fs::create_dir(&fault_bin)?;
    for binary in ["mcbtodo", "mcbtodo-daemon"] {
        let source = bin_dir.join(binary);
        let target = fault_bin.join(binary);
        fs::copy(&source, &target).with_context(|| format!("copying {}", source.display()))?;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
    }

    let pid_file = home.join("worker.pid");
    let xtask = std::env::current_exe().context("locating xtask worker fixture")?;
    let worker = fault_bin.join("mcbtodo-worker");
    fs::write(
        &worker,
        format!(
            "#!/bin/sh\nprintf '%s' \"$$\" > \"$HOME/worker.pid\"\nexec {} worker-fixture\n",
            shell_quote(&xtask)
        ),
    )?;
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700))?;

    let smoke = Smoke {
        bin_dir: &fault_bin,
        home,
    };
    smoke.cli(&["init"])?;
    copy_fixture(
        &root.join("tests/fixtures/vault"),
        &smoke.paths().vault_root(),
    )?;

    let graph_dir = fixture_dir.join("graph");
    fs::create_dir(&graph_dir)?;
    fs::write(graph_dir.join("noop.sh"), b"exit 0\n")?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: malformed-worker-result
name: Malformed Worker result
entry: run
nodes:
  run: {kind: script, runner: bash, source: noop.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    let mut daemon = smoke.start_daemon()?;
    smoke.cli(&["workflow", "authorize-script", revision, "run"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("malformed Result run has no ID")?;
    let uncertain = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        uncertain["step_count"] == 0
            && uncertain["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("Worker protocol failed")),
        "packaged Daemon accepted a malformed post-start Worker Result: {uncertain}"
    );
    let trace = smoke
        .command("mcbtodo")
        .args(["workflow", "trace", id, "0"])
        .output()
        .context("querying the step after malformed Worker Result")?;
    ensure!(
        !trace.status.success()
            && String::from_utf8_lossy(&trace.stderr).contains("No recorded step at index 0"),
        "malformed Worker Result produced or exposed a step trace: {}",
        String::from_utf8_lossy(&trace.stderr)
    );
    ensure!(pid_file.exists(), "malformed Result Worker did not start");
    let pid: u32 = fs::read_to_string(&pid_file)?.parse()?;
    ensure!(
        !Path::new("/proc").join(pid.to_string()).exists(),
        "packaged Daemon did not terminate and reap malformed Result Worker {pid}"
    );
    daemon.stop()?;
    Ok(())
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

pub(crate) fn worker_fixture_malformed_result() -> Result<()> {
    let mut input = stdin().lock();
    let DaemonMessage::Prepare { identity, .. } = worker::read(&mut input)? else {
        bail!("fixture expected a Prepare message");
    };
    worker::write(
        &mut stdout().lock(),
        &WorkerMessage::Ready {
            identity: identity.clone(),
        },
    )?;
    let DaemonMessage::Start {
        identity: started_identity,
    } = worker::read(&mut input)?
    else {
        bail!("fixture expected a Start message");
    };
    ensure!(
        started_identity == identity,
        "fixture Start identity did not match Prepare"
    );
    let mut output = stdout().lock();
    output.write_all(&[0, 0, 0, 1, b'x'])?;
    output.flush()?;
    Ok(())
}

fn exercise_interrupted_worker(temp: &Path, smoke: &Smoke<'_>, daemon: &mut Daemon) -> Result<()> {
    let graph = temp.join("interrupted.yaml");
    fs::write(
        &graph,
        "\
schema: mcbtodo.workflow/v1
id: interrupted
name: Interrupted worker
entry: test
nodes:
  test: {kind: script, runner: bash, source: slow.sh, timeout_seconds: 30, capabilities: []}
",
    )?;
    fs::write(
        temp.join("slow.sh"),
        "(printf '{}' > \"$PROD_OUTPUT_JSON\"; kill -STOP \"$BASHPID\") &\nwait\n",
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;
    let run = smoke.json(&["workflow", "run", revision])?;
    let id = run["id"].as_str().context("interrupted run has no ID")?;
    smoke.await_run(id, "running")?;
    let state = smoke.paths().state_dir();
    poll("script side effect in sandbox", || {
        let run = smoke.json(&["workflow", "inspect", id])?;
        ensure!(
            run["state"] == "running",
            "worker stopped before interruption: {run}"
        );
        for entry in fs::read_dir(&state)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("script-sandbox-")
                && fs::read(entry.path().join("output.json")).is_ok_and(|bytes| bytes == b"{}")
            {
                return Ok(true);
            }
        }
        Ok(false)
    })?;
    let descendants = process_tree(daemon.0.id())?;
    ensure!(
        !descendants.is_empty(),
        "daemon had no observable Worker process tree at interruption"
    );
    daemon.stop()?;
    poll("orphaned Worker process tree to exit", || {
        Ok(descendants.iter().all(|pid| !process_is_running(*pid)))
    })?;
    *daemon = smoke.start_daemon()?;
    let recovered = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        recovered["step_count"] == 0,
        "interrupted script was recorded as complete"
    );
    let retry = smoke.json(&["workflow", "run", revision, "--run-id", id])?;
    ensure!(
        retry == recovered && smoke.await_run(id, "outcome_unknown")? == recovered,
        "resubmitting the interrupted run changed its recovery state: {retry}"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn exercise_packaged_worker_crash_after_effect(
    temp: &Path,
    smoke: &Smoke<'_>,
    daemon: &mut Daemon,
) -> Result<()> {
    const MARKER: &[u8] = br#"{"marker":"worker-crash-after-effect"}"#;

    let graph = temp.join("worker-crash-after-effect.yaml");
    fs::write(
        &graph,
        "\
schema: mcbtodo.workflow/v1
id: worker-crash-after-effect
name: Worker crash after external effect
entry: test
nodes:
  test: {kind: script, runner: bash, source: worker-crash-after-effect.sh, timeout_seconds: 30, capabilities: []}
",
    )?;
    fs::write(
        temp.join("worker-crash-after-effect.sh"),
        b"(printf '{\"marker\":\"worker-crash-after-effect\"}' > \"$PROD_OUTPUT_JSON\" && kill -STOP \"$BASHPID\") &\nwait\n",
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("packaged Worker crash run has no ID")?;
    smoke.await_run(id, "running")?;

    let state = smoke.paths().state_dir();
    let find_markers = || -> Result<Vec<PathBuf>> {
        let mut markers = Vec::new();
        for entry in fs::read_dir(&state)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("script-sandbox-")
                && fs::read(entry.path().join("output.json")).is_ok_and(|bytes| bytes == MARKER)
            {
                markers.push(entry.path().join("output.json"));
            }
        }
        Ok(markers)
    };
    let mut marker_paths = Vec::new();
    poll("packaged Worker script side effect", || {
        marker_paths = find_markers()?;
        ensure!(
            marker_paths.len() <= 1,
            "packaged Worker repeated its external marker before fault injection"
        );
        Ok(marker_paths.len() == 1)
    })?;

    let worker_pid = process_tree(daemon.0.id())?
        .into_iter()
        .find(|pid| {
            fs::read_link(Path::new("/proc").join(pid.to_string()).join("exe"))
                .ok()
                .and_then(|path| path.file_name().map(|name| name == "mcbtodo-worker"))
                .unwrap_or(false)
        })
        .context("could not identify the packaged Worker in the Daemon process tree")?;
    let worker_pid_number = worker_pid;
    let worker_descendants = process_tree(worker_pid_number)?;
    ensure!(
        !worker_descendants.is_empty(),
        "packaged Worker had no observable sandbox process tree after the marker"
    );
    let worker_pid =
        Pid::from_raw(worker_pid_number as i32).context("invalid packaged Worker PID")?;
    kill_process(worker_pid, Signal::KILL)
        .context("killing packaged Worker after its side effect")?;

    ensure!(
        daemon.0.try_wait()?.is_none(),
        "Daemon exited when only the packaged Worker was killed"
    );
    let unknown = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        unknown["step_count"] == 0,
        "packaged Worker crash committed a step after its external side effect: {unknown}"
    );
    ensure!(
        marker_paths
            .iter()
            .all(|path| fs::read(path).is_ok_and(|bytes| bytes == MARKER)),
        "the external marker disappeared after the Worker crash"
    );

    poll("packaged Worker process tree to be reaped", || {
        Ok(!process_is_running(worker_pid_number)
            && worker_descendants
                .iter()
                .all(|pid| !process_is_running(*pid)))
    })?;
    daemon.stop()?;
    *daemon = smoke
        .start_daemon()
        .context("restarting daemon after packaged Worker crash")?;
    let recovered = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        recovered["step_count"] == 0,
        "restart recovery committed a step for the uncertain Worker attempt: {recovered}"
    );
    let retry = smoke.json(&["workflow", "run", revision, "--run-id", id])?;
    ensure!(
        retry == recovered && smoke.await_run(id, "outcome_unknown")? == recovered,
        "resubmitting the uncertain packaged Worker run changed its state: {retry}"
    );
    let markers_after_restart = find_markers()?;
    ensure!(
        markers_after_restart.len() == 1
            && markers_after_restart
                .iter()
                .all(|path| fs::read(path).is_ok_and(|bytes| bytes == MARKER)),
        "the packaged Worker side effect was replayed after Daemon restart"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn process_tree(root: u32) -> Result<Vec<u32>> {
    let mut pending = vec![root];
    let mut descendants = Vec::new();
    while let Some(parent) = pending.pop() {
        for entry in fs::read_dir("/proc")? {
            let entry = entry?;
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(status) = fs::read_to_string(entry.path().join("status")) else {
                continue;
            };
            let is_child = status.lines().any(|line| {
                line.strip_prefix("PPid:")
                    .and_then(|value| value.trim().parse::<u32>().ok())
                    == Some(parent)
            });
            if !is_child {
                continue;
            }
            if !descendants.contains(&pid) {
                descendants.push(pid);
                pending.push(pid);
            }
        }
    }
    Ok(descendants)
}

#[cfg(target_os = "linux")]
fn process_is_running(pid: u32) -> bool {
    let stat = Path::new("/proc").join(pid.to_string()).join("stat");
    let Ok(stat) = fs::read_to_string(stat) else {
        return false;
    };
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .is_some_and(|state| state != "Z" && state != "X")
}

const FAILED_CHECK_SUMMARY: &str = "FAIL preserve page offset";

fn assert_failed_check(smoke: &Smoke<'_>, id: &str) -> Result<()> {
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

fn exercise_agent(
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

fn receive_agent_request(listener: &UnixListener) -> Result<(UnixStream, Value)> {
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

fn send_agent_result(stream: &mut UnixStream, outputs: Value) -> Result<()> {
    let reply = serde_json::to_vec(&json!({
        "schema": "mcbtodo.agent/v1",
        "outputs": outputs
    }))?;
    ensure!(reply.len() <= 16_384, "Agent response exceeds wire limit");
    stream.write_all(&(reply.len() as u32).to_be_bytes())?;
    stream.write_all(&reply)?;
    Ok(())
}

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
    fs::write(&provider_path, codex_config(Path::new("/usr/bin/true"))?)?;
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

struct Smoke<'a> {
    bin_dir: &'a Path,
    home: PathBuf,
}

impl Smoke<'_> {
    fn with_fixture<'a>(root: &Path, bin_dir: &'a Path, home: &Path) -> Result<Smoke<'a>> {
        let smoke = Smoke {
            bin_dir,
            home: home.to_owned(),
        };
        let paths = smoke.paths();
        paths.initialize()?;
        copy_fixture(&root.join("tests/fixtures/vault"), &paths.vault_root())?;
        Ok(smoke)
    }

    fn paths(&self) -> WorkspacePaths {
        WorkspacePaths::from_home(self.home.clone())
    }

    fn command(&self, binary: &str) -> Command {
        let mut command = Command::new(self.bin_dir.join(binary));
        command.env("HOME", &self.home);
        command
    }

    fn cli(&self, args: &[&str]) -> Result<String> {
        self.run_cli("mcbtodo", args)
    }

    fn run_cli(&self, binary: &str, args: &[&str]) -> Result<String> {
        let Output {
            status,
            stdout,
            stderr,
        } = self
            .command(binary)
            .args(args)
            .output()
            .with_context(|| format!("starting {binary} {args:?}"))?;
        ensure!(
            status.success(),
            "{binary} {args:?}: {}",
            String::from_utf8_lossy(&stderr)
        );
        Ok(String::from_utf8(stdout)?)
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        let output = self.cli(args)?;
        serde_json::from_str(&output).with_context(|| format!("reading mcbtodo {args:?} JSON"))
    }

    fn mcp_call(&self, name: &str, arguments: Value) -> Result<Value> {
        Self::mcp_call_with(self.command("mcbtodo"), name, arguments)
    }

    fn mcp_call_with(mut command: Command, name: &str, arguments: Value) -> Result<Value> {
        let mut child = command
            .args(["mcp", "serve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().context("MCP server has no stdin")?;
        serde_json::to_writer(
            &mut input,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                        "io.modelcontextprotocol/clientCapabilities": {}
                    },
                    "name": name, "arguments": arguments
                }
            }),
        )?;
        input.write_all(b"\n")?;
        drop(input);
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "MCP server failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut reply: Value = serde_json::from_slice(&output.stdout)?;
        ensure!(
            reply["id"] == 1 && reply["result"]["structuredContent"].is_object(),
            "MCP tool {name} failed: {reply}"
        );
        Ok(reply["result"]["structuredContent"].take())
    }

    fn approve_proposal(&self, id: &str, expect_success: bool) -> Result<String> {
        let mut command = self.command("mcbtodo");
        command.args(["proposal", "apply", id]);
        let (mut child, mut master) = Self::terminal(command, TERMINAL_SIZE)?;
        let mut transcript = Vec::new();
        let mut sent = false;
        poll("interactive proposal approval", || {
            read_terminal(&mut master, &mut transcript)?;
            if !sent && transcript.ends_with(b"Type 'apply' to confirm: ") {
                master.write_all(b"apply\n")?;
                sent = true;
            }
            let Some(status) = child.0.try_wait()? else {
                return Ok(false);
            };
            read_terminal(&mut master, &mut transcript)?;
            ensure!(
                sent && status.success() == expect_success,
                "unexpected approval result {status}: {}",
                String::from_utf8_lossy(&transcript)
            );
            Ok(true)
        })?;
        Ok(String::from_utf8(transcript)?)
    }

    fn approve_proposal_in_tui(&self, id: &str) -> Result<()> {
        let proposals = self.json(&["proposal", "list"])?;
        let row = proposals
            .as_array()
            .and_then(|rows| rows.iter().position(|record| record["id"] == id))
            .context("approved proposal is absent from the queue")?;
        let select = format!("{}\r", "j".repeat(row));
        self.drive_tui(
            "UTC",
            &[
                ("NORMAL", " a"),
                ("Enter review", select.as_str()),
                ("Graph Diff", "a"),
                ("Type 'apply' to confirm: ", "apply\n"),
                ("Enter review", "\x1b"),
                ("NORMAL", "q"),
            ],
        )?;
        let record = self.json(&["proposal", "show", id])?;
        ensure!(record["status"] == "applied", "TUI did not apply {id}");
        Ok(())
    }

    fn approve_workflow_proposal_in_tui(&self, id: &str) -> Result<()> {
        let proposals = self.json(&["proposal", "list"])?;
        let row = proposals
            .as_array()
            .and_then(|rows| rows.iter().position(|record| record["id"] == id))
            .context("workflow proposal is absent from the queue")?;
        let select = format!("{}\r", "j".repeat(row));
        self.drive_tui(
            "UTC",
            &[
                ("NORMAL", " a"),
                ("Enter review", select.as_str()),
                ("snapshot", "a"),
                ("Type 'apply' to confirm: ", "apply\n"),
                ("Enter review", "\x1b"),
                ("NORMAL", "q"),
            ],
        )?;
        let record = self.json(&["proposal", "show", id])?;
        ensure!(
            record["status"] == "applied",
            "TUI did not publish workflow proposal {id}"
        );
        Ok(())
    }

    fn decide_workflow_in_tui(&self, id: &str, approve: bool) -> Result<()> {
        let page = self.json(&["workflow", "runs"])?;
        let row = page["runs"]
            .as_array()
            .and_then(|rows| rows.iter().position(|record| record["id"] == id))
            .context("the workflow run is absent from the first page")?;
        let open_trace = format!("{}\r", "j".repeat(row));
        let decision = if approve { "a" } else { "d" };
        self.drive_tui(
            "Asia/Shanghai",
            &[
                ("NORMAL", " ud"),
                ("09:00–11:00  Implement page mapping", " ug"),
                ("page table [blocked]", " uf"),
                ("Selected", &open_trace),
                ("\"FAIL", "\x1b"),
                ("Selected", decision),
                ("Confirm decision", "yq"),
            ],
        )
    }

    fn drive_tui(&self, timezone: &str, steps: &[(&str, &str)]) -> Result<()> {
        let mut command = self.command("mcbtodo");
        command.args(["--timezone", timezone, "tui", "--date", "2026-11-20"]);
        Self::drive_terminal(command, TERMINAL_SIZE, steps)?;
        Ok(())
    }

    fn edit_settings_in_tui(&self) -> Result<()> {
        let paths = self.paths();
        paths.initialize()?;
        fs::write(paths.config_path(), "home_view = 'month'\n")?;
        let separate_config = [
            (
                paths.agent_policy_path(),
                "[providers]\nunix_socket = 'state/agent.sock'\n",
            ),
            (
                paths.codex_provider_path(),
                "# Optional provider configuration\n",
            ),
            (paths.keymap_path(), "[keys]\nmove_up = 'k'\n"),
        ];
        for (path, contents) in &separate_config {
            fs::write(path, contents)?;
        }

        let mut command = self.command("mcbtodo");
        command
            .env_remove("NO_COLOR")
            // A stale environment setting must not block opening Settings.
            .env("MCBTODO_TUI_THEME", "unused")
            .args(["--timezone", "Asia/Shanghai", "tui", "--date", "2026-11-20"]);
        let terminal = Self::drive_terminal(
            command,
            TERMINAL_SIZE,
            &[
                ("Asia/Shanghai", " \r"),
                ("General", ""),
                ("Appearance", ""),
                ("Session timezone override active", ""),
                ("> TZ UTC", "\x1b[3~Asia/Tokyo\t"),
                ("Applies on restart", ""),
                ("> Home Month", "\x1b[C\t"),
                ("Applies on save", ""),
                ("> Theme Default", "\x1b[C\x1bOR"),
                ("unix_socket Default · 0 grants", "\r"),
                ("Health unchecked", "\x1b"),
                ("> Theme High contrast", "\t"),
                ("> Worker slots 1", "\x1b[C"),
                ("Daemon restart required", ""),
                ("> Worker slots 2", "\r"),
                ("Restart without --timezone to apply", " uw"),
                ("Week", "q"),
            ],
        )?;
        ensure!(
            terminal.screen().cell(2, 0).is_some_and(|cell| {
                cell.contents() == "┌" && cell.fgcolor() == vt100::Color::Idx(15)
            }),
            "TUI did not apply the high contrast theme in the current session"
        );
        let saved = paths.load_config()?;
        ensure!(
            saved.timezone.name() == "Asia/Tokyo"
                && saved.home_view == HomeViewPolicy::RestoreLastView
                && saved.tui_theme == TuiTheme::HighContrast
                && saved.worker_slots.get() == 2,
            "TUI did not save the selected settings"
        );
        ensure!(
            paths.read_state_file(&paths.last_view_path())? == "week",
            "TUI did not record Week after enabling restore last view"
        );
        let mut command = self.command("mcbtodo");
        command.env("NO_COLOR", "1");
        let terminal = Self::drive_terminal(
            command,
            TERMINAL_SIZE,
            &[
                ("Week", ""),
                ("Asia/Tokyo", " \r"),
                ("Applies on restart", ""),
                ("> TZ Asia/Tokyo", "\t\t"),
                ("> Theme High contrast", ""),
                ("NO_COLOR active", "\x1b[C"),
                ("> Theme Monochrome", "\x1b[C"),
                ("> Theme Default", "\r"),
                ("Settings saved", "q"),
            ],
        )?;
        ensure!(
            terminal.screen().cell(2, 0).is_some_and(
                |cell| cell.contents() == "┌" && cell.fgcolor() == vt100::Color::Default
            ),
            "TUI did not retain the monochrome session override after saving"
        );
        ensure!(
            paths.load_config()?.tui_theme == TuiTheme::Default,
            "TUI did not save the new theme preference under a session override"
        );
        for (path, contents) in &separate_config {
            ensure!(
                fs::read(path)? == contents.as_bytes(),
                "TUI Settings changed {}",
                path.display()
            );
        }

        let saved_preferences = fs::read(paths.config_path())?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Week", " \r"),
                ("Settings", "\x1bOQ"),
                ("> Quit q", "Q"),
                ("> Quit Q", "\r"),
                ("Key bindings saved", "\x1b"),
                ("Actions", "\x1b"),
                // The Actions menu also displays Week in its title.
                ("Calendar error", "Q"),
            ],
        )?;
        ensure!(
            fs::read_to_string(paths.keymap_path())?.contains("quit = \"Q\""),
            "the keyboard settings did not persist the new quit binding"
        );
        ensure!(
            fs::read(paths.config_path())? == saved_preferences,
            "keyboard settings changed config.toml"
        );
        for (path, contents) in &separate_config[..2] {
            ensure!(
                fs::read(path)? == contents.as_bytes(),
                "keyboard settings changed {}",
                path.display()
            );
        }
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Week", " \r"),
                ("Settings", "\x1bOR"),
                ("F4 Codex settings", "\x1bOS"),
                ("Enter replace", "/optional/codex\t"),
                ("Workflow capability name", "summary\t"),
                ("Instructions sent to the provider", "Summarize tasks\t"),
                ("name=type", "title=string\r"),
                ("Codex settings saved", "\x1b"),
                ("> TZ Asia/Tokyo", "\x1b"),
                ("Actions", "\x1b"),
                ("Calendar error", "Q"),
            ],
        )?;
        let provider_text = fs::read_to_string(paths.codex_provider_path())?;
        let provider: toml::Table = toml::from_str(&provider_text)?;
        ensure!(
            provider["executable"].as_str() == Some("/optional/codex")
                && provider["capability"].as_str() == Some("summary")
                && provider["instructions"].as_str() == Some("Summarize tasks")
                && provider["outputs"]["title"].as_str() == Some("string"),
            "TUI did not publish the edited Codex settings"
        );
        ensure!(
            fs::read(paths.config_path())? == saved_preferences
                && fs::read_to_string(paths.agent_policy_path())? == separate_config[0].1,
            "Codex settings changed preferences or Agent policy"
        );
        let revision = "a".repeat(64);
        let policy = format!(
            "{}codex = 'state/model.sock'\n[[allow]]\ncapability = 'summary'\nrevision = '{revision}'\n",
            separate_config[0].1
        );
        fs::write(paths.agent_policy_path(), policy)?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Week", " \r"),
                ("Settings", "\x1bOR"),
                ("unix_socket Default · 1 grants", "\x1b[B"),
                ("1 grant moves · Enter", "\r"),
                ("codex Default · 1 grants", "\x1b[17~"),
                ("state/model.sock", "\x1b[3~state/edited.sock\r"),
                ("Agent endpoint saved", "\x1b"),
                ("> TZ Asia/Tokyo", "\x1b"),
                ("Actions", "\x1b"),
                ("Calendar error", "Q"),
            ],
        )?;
        let policy: toml::Table = toml::from_str(&fs::read_to_string(paths.agent_policy_path())?)?;
        ensure!(
            policy["provider"].as_str() == Some("codex")
                && policy["providers"]["codex"].as_str() == Some("state/edited.sock")
                && policy["providers"]["unix_socket"].as_str() == Some("state/agent.sock")
                && policy["allow"][0]["revision"].as_str() == Some(revision.as_str())
                && fs::read(paths.config_path())? == saved_preferences
                && fs::read_to_string(paths.codex_provider_path())? == provider_text,
            "TUI did not save Agent routing independently"
        );
        fs::write(paths.agent_policy_path(), separate_config[0].1)?;

        let invalid_keymap = "[keys]\nquit = 'r'\n";
        fs::write(paths.keymap_path(), invalid_keymap)?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[("Default keys active", "q")],
        )?;
        ensure!(
            fs::read_to_string(paths.keymap_path())? == invalid_keymap,
            "opening the TUI rewrote the invalid keymap"
        );
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Default keys active", " \r"),
                ("Settings", "\x1bOQ"),
                ("Invalid keymap", ""),
                ("Enter replace", "Q\r"),
                ("Key bindings saved", "\x1b"),
                ("Actions", "\x1b"),
                ("Calendar error", "Q"),
            ],
        )?;
        Self::drive_terminal(self.command("mcbtodo"), TERMINAL_SIZE, &[("Week", "Q")])?;
        ensure!(
            fs::read_to_string(paths.keymap_path())?.contains("quit = \"Q\""),
            "the keyboard settings did not repair the invalid keymap"
        );

        let last_view = paths.last_view_path();
        fs::remove_file(&last_view)?;
        fs::create_dir(&last_view)?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[("Saved view unavailable", "Q")],
        )?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Month", " \r"),
                ("> TZ Asia/Tokyo", "\t"),
                ("> Home Restore last view", "\x1b[C\r"),
                ("Settings saved", "Q"),
            ],
        )?;
        ensure!(
            paths.load_config()?.home_view == HomeViewPolicy::Month && last_view.is_dir(),
            "TUI should let Settings disable restore without replacing unusable view state"
        );

        let invalid_config = "timezone = 'invalid'\n";
        fs::write(paths.config_path(), invalid_config)?;
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[("Invalid config.toml", "\x1b")],
        )?;
        ensure!(
            fs::read_to_string(paths.config_path())? == invalid_config,
            "cancelling startup repair rewrote config.toml"
        );
        Self::drive_terminal(
            self.command("mcbtodo"),
            TERMINAL_SIZE,
            &[
                ("Invalid config.toml", "\x1b[3~not-a-zone\r"),
                ("Invalid IANA timezone", "\x1b[15~"),
                ("Settings reloaded", "\x1b[3~Asia/Shanghai\r"),
                ("Month", ""),
                ("Asia/Shanghai", "Q"),
            ],
        )?;
        ensure!(
            paths.load_config()?.timezone.name() == "Asia/Shanghai",
            "startup repair did not persist the corrected timezone"
        );
        Ok(())
    }

    fn drive_terminal(
        command: Command,
        size: TerminalSize,
        steps: &[(&str, &str)],
    ) -> Result<vt100::Parser> {
        let (mut child, mut master) = Self::terminal(command, size)?;
        let mut terminal = size.parser();
        for &(marker, keys) in steps {
            wait_for_terminal_marker(&mut child, &mut master, &mut terminal, marker)?;
            master.write_all(keys.as_bytes())?;
        }
        poll("TUI exit", || {
            let Some(status) = child.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "TUI exited with {status}");
            Ok(true)
        })
        .with_context(|| {
            let mut remaining = Vec::new();
            if read_terminal(&mut master, &mut remaining).is_ok() {
                terminal.process(&remaining);
            }
            format!("TUI screen at exit wait: {}", terminal.screen().contents())
        })?;
        Ok(terminal)
    }

    fn watch_vault_in_tui(&self, daemon: &mut Daemon) -> Result<()> {
        let project = self.paths().vault_root().join("projects/watch-smoke");
        fs::create_dir(&project)?;
        let source = project.join("project.md");
        let document = |title: &str| {
            format!(
                "---\nschema: mcbtodo.project/v1\nid: 10000000-0000-4000-8000-000000000009\n---\n# {title}\n"
            )
        };
        fs::write(&source, document("Watch initial project"))?;
        let (mut child, mut master) = Self::terminal(self.command("mcbtodo"), TERMINAL_SIZE)?;
        let mut terminal = TERMINAL_SIZE.parser();
        wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "Month")?;
        master.write_all(b":outline\r")?;
        let mut wait =
            |marker| wait_for_terminal_marker(&mut child, &mut master, &mut terminal, marker);
        wait("Watch initial project")?;
        ensure!(
            self.cli(&["outline", "--daemon"])?
                .contains("Watch initial project"),
            "CLI did not return the same initial Outline as the TUI"
        );
        fs::write(&source, document("Watch updated project"))?;
        wait("Watch updated project")?;
        fs::write(&source, "invalid Markdown")?;
        wait("could not load the Vault views")?;
        fs::write(&source, document("Watch repaired project"))?;
        wait("Watch repaired project")?;
        daemon.stop()?;
        wait("Start mcbtodo-daemon")?;
        fs::write(&source, document("Watch project after restart"))?;
        *daemon = self.start_daemon()?;
        wait("Watch project after restart")?;
        ensure!(
            self.cli(&["outline", "--daemon"])?
                .contains("Watch project after restart"),
            "CLI did not return the updated Outline after the Daemon restarted"
        );
        master.write_all(b"q")?;
        poll("TUI exit after daemon restart", || {
            let Some(status) = child.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "TUI exited with {status}");
            Ok(true)
        })?;
        fs::remove_dir_all(project)?;
        Ok(())
    }

    fn create_time_block_in_tui(&self) -> Result<Value> {
        // The daemon uses the default UTC config. Later UI checks display
        // this same interval as 09:00–11:00 in Asia/Shanghai.
        self.drive_tui(
            "UTC",
            &[
                ("NORMAL", " tb"),
                ("Find WorkUnit", "Implement page mapping\r01:00\r03:00\r"),
                ("Time block saved", "q"),
            ],
        )?;
        let planned = self.json(&["calendar", "--date", "2026-11-20", "--json"])?;
        ensure!(
            planned
                .as_array()
                .is_some_and(|entries| entries.iter().any(|entry| {
                    entry["id"] == MAPPING_UNIT
                        && entry["kind"] == "time_block"
                        && entry["busy"] == true
                        && entry["occurrence"]["start"] == "2026-11-20T01:00:00Z"
                        && entry["occurrence"]["end"] == "2026-11-20T03:00:00Z"
                })),
            "the mapping time block did not appear in the calendar: {planned}"
        );
        Ok(planned)
    }

    fn terminal(mut command: Command, size: TerminalSize) -> Result<(Daemon, fs::File)> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let master = openpt(flags).context("opening a pseudoterminal for the smoke test")?;
        unlockpt(&master)?;
        let terminal = fs::File::from(ioctl_tiocgptpeer(&master, flags)?);
        tcsetwinsize(
            &terminal,
            Winsize {
                ws_col: size.columns.get(),
                ws_row: size.rows.get(),
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )?;
        fcntl_setfl(&master, OFlags::NONBLOCK)?;
        let child = command
            .env("TERM", "xterm-256color")
            .stdin(terminal.try_clone()?)
            .stdout(terminal.try_clone()?)
            .stderr(terminal)
            .spawn()?;
        Ok((Daemon(child), fs::File::from(master)))
    }

    fn start_daemon(&self) -> Result<Daemon> {
        self.start_daemon_command(&mut self.command("mcbtodo-daemon"))
    }

    fn start_daemon_command(&self, command: &mut Command) -> Result<Daemon> {
        let mut daemon = Daemon(command.spawn().context("starting mcbtodo-daemon")?);
        poll("daemon socket", || {
            if let Some(status) = daemon.0.try_wait()? {
                bail!("mcbtodo-daemon quit with {status}");
            }
            if self.cli(&["timer", "status"]).is_err() {
                return Ok(false);
            }
            if let Some(status) = daemon.0.try_wait()? {
                bail!("mcbtodo-daemon exited during its readiness handshake with {status}");
            }
            Ok(true)
        })?;
        Ok(daemon)
    }

    fn approve_workflow(&self, id: &str, node: &str, inspected: &Value) -> Result<()> {
        let review = inspected["approval_review"]
            .as_str()
            .context("waiting run is missing its approval review")?;
        self.cli(&["workflow", "approve", id, node, "--review", review])?;
        Ok(())
    }

    fn await_run(&self, id: &str, state: &str) -> Result<Value> {
        let mut result = Value::Null;
        poll(&format!("run {id} to become {state}"), || {
            let run = self.json(&["workflow", "inspect", id])?;
            if run["state"] == state {
                result = run;
                return Ok(true);
            }
            if matches!(
                run["state"].as_str(),
                Some("succeeded" | "failed" | "cancelled" | "outcome_unknown")
            ) {
                let first_step = if run["step_count"].as_u64().unwrap_or(0) > 0 {
                    self.json(&["workflow", "trace", id, "0"])
                        .map(|step| step["trace"].clone())
                        .map_err(|error| error.to_string())
                } else {
                    Ok(Value::Null)
                };
                bail!(
                    "run {id} ended while waiting for {state}: {run}; first step: {first_step:?}"
                );
            }
            Ok(false)
        })?;
        Ok(result)
    }
}

struct Daemon(Child);

impl Daemon {
    fn stop(&mut self) -> Result<()> {
        if self.0.try_wait()?.is_none() {
            self.0.kill()?;
            self.0.wait()?;
        }
        Ok(())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn wait_for_terminal_marker(
    child: &mut Daemon,
    master: &mut fs::File,
    terminal: &mut vt100::Parser,
    marker: &str,
) -> Result<()> {
    let mut chunk = Vec::new();
    poll(marker, || {
        read_terminal(master, &mut chunk)?;
        terminal.process(&chunk);
        chunk.clear();
        ensure!(child.0.try_wait()?.is_none(), "TUI exited early");
        Ok(terminal.screen().contents().contains(marker))
    })
    .with_context(|| {
        format!(
            "TUI screen waiting for {marker}: {}",
            terminal.screen().contents()
        )
    })
}

fn poll(label: &str, mut predicate: impl FnMut() -> Result<bool>) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if predicate()? {
            return Ok(());
        }
        ensure!(Instant::now() < end, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(25));
    }
}

#[derive(Clone, Copy)]
struct TerminalSize {
    rows: NonZeroU16,
    columns: NonZeroU16,
}

const TERMINAL_SIZE: TerminalSize = TerminalSize {
    rows: NonZeroU16::new(30).unwrap(),
    columns: NonZeroU16::new(100).unwrap(),
};

pub(crate) fn drive_default_tui(command: Command, steps: &[(&str, &str)]) -> Result<()> {
    Smoke::drive_terminal(command, TERMINAL_SIZE, steps)?;
    Ok(())
}

const CLI_WORK_ITEM: &str = "Independent from CLI";
const TUI_WORK_ITEM: &str = "Independent from TUI";
pub(crate) const DEEP_WORK_ITEM: &str = "Project leaf at depth 6";
const CLI_WORK_ITEM_ID: &str = "cf5a3db4-efaf-44fd-9238-d00aea4cec01";

pub(crate) fn exercise_work_item_capture(
    vault: &Path,
    label: &str,
    client: impl Fn() -> Command,
) -> Result<Vec<Value>> {
    let md = markdown_bytes(vault)?;
    ensure!(md.len() > 1, "expected mixed-vault regression inputs");
    let output = client()
        .args([
            "vault",
            "create-work-item",
            "--id",
            CLI_WORK_ITEM_ID,
            "--title",
            CLI_WORK_ITEM,
            "--body",
            "Capture details",
            "--priority",
            "high",
            "--tag",
            "smoke",
        ])
        .output()?;
    ensure!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).trim() == CLI_WORK_ITEM_ID,
        "CLI capture failed: {output:?}"
    );
    drive_default_tui(
        client(),
        &[
            ("Month", " cw"),
            ("New workitem", ""),
            ("Title", &format!("{TUI_WORK_ITEM}\r")),
            ("WorkItem saved", ":view month\r"),
            ("Month", "q"),
        ],
    )?;
    let independent = work_item_rows(client())?;
    ensure!(
        independent.len() == 2,
        "expected only two standalone rows: {independent:?}"
    );
    for row in &independent {
        let id = row["id"].as_str().context("missing WorkItem UUID")?;
        let title = row["title"].as_str().context("missing WorkItem title")?;
        ensure!(
            row["depth"] == 0 && row["project_id"].is_null() && row["task_id"].is_null(),
            "expected root Outline row: {row:?}"
        );
        let source = fs::read_to_string(vault.join(format!("work-items/{id}.md")))?;
        ensure!(
            source.contains("schema: mcbtodo.work-item/v2")
                && source.contains(&format!("id: {id}\n"))
                && source.contains(&format!("# {title}\n"))
                && row["revision"] == hex::encode(Sha256::digest(source.as_bytes())),
            "reopened row does not identify the published WorkItem: {row:?}"
        );
        if title == CLI_WORK_ITEM {
            ensure!(
                id == CLI_WORK_ITEM_ID
                    && source.contains("priority: high")
                    && source.contains("- smoke")
                    && source.contains("Capture details"),
                "CLI capture lost metadata: {source}"
            );
        }
        println!(
            "{label}: reopened {title} UUID {id} revision {}",
            row["revision"]
        );
    }
    drive_default_tui(
        client(),
        &[
            ("Month", ":view outline\r"),
            ("Rust OS", &format!(":search {CLI_WORK_ITEM_ID}\r")),
            (&format!("› {CLI_WORK_ITEM}"), "\r"),
            ("Outline  ", ":create task\r"),
            ("Select a Project in Outline", " cw"),
            (
                "New workitem under · Independent from CLI",
                "Standalone child\r",
            ),
            ("WorkItem saved", ":create work-item\r"),
            ("New workitem under · Standalone child", "\x1b"),
            ("jk move  g Graph", ":view month\r"),
            ("Month", "q"),
        ],
    )
    .context("creating and focusing an independent child")?;
    // Create a Project root and its first child through the contextual TUI form.
    drive_default_tui(
        client(),
        &[
            ("Month", ":view outline\r"),
            ("Rust OS", &format!(":search {RUST_OS_PROJECT}\r")),
            ("› Rust OS", "\r"),
            ("Outline  ", ":create work-item\r"),
            (
                "New workitem in Project · Rust OS",
                "Project WorkItem from TUI\r",
            ),
            ("WorkItem saved", " cw"),
            (
                "New workitem under · Project WorkItem from TUI",
                "Project child from TUI\r",
            ),
            // The parent's save message can still be visible during child capture.
            ("Project child from TUI  [todo]", ":view month\r"),
            ("Month", "q"),
        ],
    )?;
    let create_at = |title: &str, flag: &str, target: &str| -> Result<String> {
        let output = client()
            .args(["vault", "create-work-item", "--title", title, flag, target])
            .output()?;
        ensure!(
            output.status.success(),
            "scoped CLI create failed: {output:?}"
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    };
    let mut project_leaf = create_at("Project WorkItem from CLI", "--project", RUST_OS_PROJECT)?;
    for depth in 2..=6 {
        let title = if depth == 6 {
            DEEP_WORK_ITEM.to_owned()
        } else {
            format!("Project item at depth {depth}")
        };
        project_leaf = create_at(&title, "--parent", &project_leaf)?;
    }
    let task_child = create_at("Child of legacy Task", "--parent", MEMORY_TASK)?;
    let unit_child = create_at("Child of legacy WorkUnit", "--parent", MAPPING_UNIT)?;
    const INVALID_ITEM: &str = "cf5a3db4-efaf-44fd-9238-d00aea4cec02";
    const MISSING_PARENT: &str = "cf5a3db4-efaf-44fd-9238-d00aea4cec03";
    for (parent, diagnostic) in [
        (INVALID_ITEM, "cannot parent itself"),
        (MISSING_PARENT, "was not found"),
        (RUST_OS_PROJECT, "was not found"),
    ] {
        let output = client()
            .args([
                "vault",
                "create-work-item",
                "--id",
                INVALID_ITEM,
                "--title",
                "Invalid child",
                "--parent",
                parent,
            ])
            .output()?;
        ensure!(
            !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains(diagnostic),
            "invalid parent {parent} was not rejected: {output:?}"
        );
    }
    let rows = work_item_rows(client())?;
    ensure!(
        rows.len() == 13,
        "unexpected number of native rows: {}",
        rows.len()
    );
    for row in &rows {
        let id = row["id"].as_str().context("missing WorkItem UUID")?;
        let source = fs::read(vault.join(format!("work-items/{id}.md")))?;
        ensure!(
            row["revision"] == hex::encode(Sha256::digest(&source)),
            "reopened revision differs from published WorkItem {id}"
        );
    }
    let expected = [
        (&project_leaf[..], 6, Some(RUST_OS_PROJECT), None),
        (&task_child[..], 2, Some(RUST_OS_PROJECT), Some(MEMORY_TASK)),
        (
            &unit_child[..],
            3,
            Some(RUST_OS_PROJECT),
            Some(MAPPING_UNIT),
        ),
    ];
    for (id, depth, project, parent) in expected {
        let row = rows
            .iter()
            .find(|row| row["id"] == id)
            .context("missing native child")?;
        ensure!(
            row["depth"] == depth
                && row["project_id"].as_str() == project
                && parent.is_none_or(|parent| row["work_item"]["parent_id"] == parent)
                && work_item_rows_with(client(), &["--id", id])? == [row.clone()],
            "UUID lookup disagrees with inherited project and hierarchy: {row:?}"
        );
    }
    let standalone_child = rows
        .iter()
        .find(|row| row["title"] == "Standalone child")
        .context("missing standalone child")?;
    ensure!(
        standalone_child["depth"] == 1
            && standalone_child["project_id"].is_null()
            && standalone_child["work_item"]["parent_id"] == CLI_WORK_ITEM_ID,
        "standalone child scope was not inherited: {standalone_child:?}"
    );
    let mixed = work_item_rows_with(client(), &["--all-schemas"])?;
    for (id, kind) in [
        (MEMORY_TASK, "legacy_task"),
        (MAPPING_UNIT, "legacy_work_unit"),
    ] {
        let row = mixed
            .iter()
            .find(|row| row["id"] == id)
            .context("missing legacy row")?;
        ensure!(
            row["work_item"]["source"] == kind
                && work_item_rows_with(client(), &["--id", id])? == [row.clone()],
            "legacy row identity differs across queries: {row:?}"
        );
    }
    drive_default_tui(
        client(),
        &[
            ("Month", ":view outline\r"),
            ("Rust OS", &format!(":search {project_leaf}\r")),
            (&format!("[6] {DEEP_WORK_ITEM}"), "\r"),
            ("Outline  ", ":create work-item\r"),
            (&format!("New workitem under · {DEEP_WORK_ITEM}"), "\x1b"),
            ("jk move  g Graph", ":view month\r"),
            ("Month", "q"),
        ],
    )?;
    ensure!(
        work_item_rows(client())? == rows,
        "second read changed WorkItem rows"
    );
    let mut current = markdown_bytes(vault)?;
    current.retain(|path, _| !path.starts_with(vault.join("work-items")));
    ensure!(
        current == md,
        "{label}: existing mixed-vault Markdown changed"
    );
    println!(
        "{label}: CLI/TUI recursive capture and UUID reopen at depth 6 passed, {} original Markdown files byte-exact",
        md.len(),
    );
    let dependent = standalone_child["id"]
        .as_str()
        .context("missing standalone child UUID")?;
    exercise_work_item_lifecycle(vault, label, &client, dependent)?;
    exercise_work_item_planning(vault, label, &client)?;
    work_item_rows(client())
}

fn exercise_work_item_planning(
    vault: &Path,
    label: &str,
    client: &impl Fn() -> Command,
) -> Result<()> {
    const START: &str = "2026-11-20T15:00:00Z";
    const END: &str = "2026-11-20T16:00:00Z";
    const RUN: &str = "6195d444-f926-48b7-a484-527fe2abf3ac";
    let id = CLI_WORK_ITEM_ID;
    let native = vault.join(format!("work-items/{id}.md"));
    let legacy = vault.join("projects/rust-os/units/mapping.md");
    let legacy_original = fs::read_to_string(&legacy)?;
    let binding = "a".repeat(64);
    let recorded = format!(
        "workflow_revision: '{binding}'\nevidence: [{{run_id: {RUN}, step_index: 2}}, {{run_id: {RUN}, step_index: 0}}]\n"
    );
    for path in [&native, &legacy] {
        let document = fs::read_to_string(path)?;
        fs::write(
            path,
            document.replacen("\n---\n", &format!("\n{recorded}---\n"), 1),
        )?;
    }
    let original = markdown_bytes(vault)?;
    let item = || -> Result<Value> {
        work_item_rows_with(client(), &["--id", id])?
            .pop()
            .context("missing item")
    };
    let edit = |operation: &str,
                revision: &str,
                options: &[&str],
                diagnostic: Option<&str>|
     -> Result<()> {
        let args = ["vault", operation, "--id", id, "--revision", revision];
        let result = client().args(args).args(options).output()?;
        if let Some(text) = diagnostic {
            ensure!(
                !result.status.success()
                    && String::from_utf8_lossy(&result.stderr)
                        .to_ascii_lowercase()
                        .contains(text),
                "{label}: wrong rejection for {operation}: {result:?}"
            );
        } else {
            let current = item()?;
            let current_revision = current["revision"].as_str().context("missing revision")?;
            ensure!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).trim()
                        == format!("{id} {current_revision}"),
                "{label}: receipt does not match fresh lookup: {result:?}"
            );
        }
        println!(
            "{label}: {args:?} {options:?} exit {:?}",
            result.status.code()
        );
        Ok(())
    };
    let original_revision = item()?["revision"]
        .as_str()
        .context("missing revision")?
        .to_owned();
    edit(
        "set-work-item-estimate",
        &original_revision,
        &["--minutes", "0"],
        Some("non-zero"),
    )?;
    edit(
        "set-work-item-estimate",
        &original_revision,
        &["--minutes", "45"],
        None,
    )?;
    let current = item()?;
    let estimate_revision = current["revision"].as_str().context("missing revision")?;
    let estimate_bytes = fs::read(&native)?;
    let calendar_has_plan = || -> Result<bool> {
        let output = client()
            .args(["calendar", "--date", "2026-11-20", "--json"])
            .output()?;
        ensure!(output.status.success(), "calendar query failed: {output:?}");
        let rows: Vec<Value> = serde_json::from_slice(&output.stdout)?;
        Ok(rows
            .iter()
            .any(|row| row["id"] == id && row["kind"] == "time_block" && row["busy"] == true))
    };
    ensure!(
        !calendar_has_plan()?,
        "estimate alone reserved calendar time"
    );
    edit(
        "clear-work-item-estimate",
        &original_revision,
        &[],
        Some("revision"),
    )?;
    edit(
        "set-work-item-estimate",
        estimate_revision,
        &["--minutes", "45"],
        None,
    )?;
    edit(
        "set-work-item-plan",
        estimate_revision,
        &["--start", END, "--end", START],
        Some("start before"),
    )?;
    edit(
        "set-work-item-plan",
        estimate_revision,
        &["--start", "2026-11-20T15:00:00+08:00", "--end", END],
        Some("offset"),
    )?;
    ensure!(
        fs::read(&native)? == estimate_bytes,
        "rejected or same-value edit changed bytes"
    );
    edit(
        "set-work-item-plan",
        estimate_revision,
        &["--start", START, "--end", END],
        None,
    )?;
    let current = item()?;
    ensure!(
        current["work_item"]["estimated_minutes"] == 45
            && current["work_item"]["planned_time"]["start"]
                .as_str()
                .and_then(|start| chrono::DateTime::parse_from_rfc3339(start).ok())
                == Some(chrono::DateTime::parse_from_rfc3339(START)?)
            && calendar_has_plan()?,
        "fresh process did not read both planning values: {current:?}"
    );
    let evidence = |target: &str| -> Result<Value> {
        let args = ["vault", "work-item-evidence", "--id", target];
        let output = client().args(args).output()?;
        ensure!(output.status.success(), "Evidence query failed: {output:?}");
        println!("{label}: {args:?} exit {:?}", output.status.code());
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    let before_queries = markdown_bytes(vault)?;
    for (target, schema) in [(id, "native"), (MAPPING_UNIT, "legacy_work_unit")] {
        let found = evidence(target)?;
        let rows = work_item_rows_with(client(), &["--id", target])?;
        ensure!(
            found["id"] == target
                && found["source"] == schema
                && found["revision"] == rows[0]["revision"]
                && found["workflow_revision"] == binding
                && found["evidence"]
                    == serde_json::json!([
                        {"run_id": RUN, "step_index": 2}, {"run_id": RUN, "step_index": 0}
                    ]),
            "query lost binding, order, or revision: {found:?}"
        );
    }
    let task = evidence(MEMORY_TASK)?;
    ensure!(
        task["source"] == "legacy_task"
            && task["workflow_revision"].is_null()
            && task["evidence"] == serde_json::json!([]),
        "wrong legacy Task Evidence"
    );
    ensure!(
        markdown_bytes(vault)? == before_queries,
        "Evidence query changed Markdown"
    );
    drive_default_tui(
        client(),
        &[
            ("Month", &format!(":search {id}\r")),
            (&format!("› {CLI_WORK_ITEM}"), "\r"),
            ("45 min", ":work-item evidence\r"),
            ("step 2", ""),
            ("Workflow Binding", "\x1b"),
            ("45 min", ":work-item estimate clear\r"),
            (
                "WorkItem · estimate cleared",
                &format!(":work-item plan {START} {END}\r"),
            ),
            ("WorkItem · plan saved", ":work-item plan clear\r"),
            ("WorkItem · plan cleared", ":work-item estimate 25\r"),
            ("25 min", ":view month\r"),
            ("Month", "q"),
        ],
    )?;
    let current = item()?;
    ensure!(
        current["work_item"]["estimated_minutes"] == 25
            && current["work_item"]["planned_time"].is_null()
            && !calendar_has_plan()?,
        "fresh process did not read TUI edits: {current:?}"
    );
    let after_queries = markdown_bytes(vault)?;
    ensure!(
        after_queries
            .iter()
            .all(|(path, bytes)| path == &native || original.get(path) == Some(bytes))
            && before_queries.len() == after_queries.len()
            && evidence(id)?["workflow_revision"] == binding
            && fs::read_to_string(&native)?.contains(&recorded),
        "planning edits or Evidence queries changed unrelated Markdown"
    );
    ensure!(
        evidence(MAPPING_UNIT)?["evidence"]
            .as_array()
            .is_some_and(|refs| refs.len() == 2),
        "legacy recorded Evidence changed"
    );
    let events = client().args(["vault", "completion-events"]).output()?;
    ensure!(
        events.status.success() && events.stdout.is_empty(),
        "planning or Evidence emitted completion events: {events:?}"
    );
    fs::write(legacy, legacy_original)?;
    edit(
        "set-work-item-plan",
        current["revision"].as_str().context("missing revision")?,
        &["--start", START, "--end", END],
        None,
    )?;
    println!(
        "{label}: WorkItem planning and Evidence CLI/PTY passed (PTY exit 0), v1 bytes preserved"
    );
    Ok(())
}

fn exercise_work_item_lifecycle(
    vault: &Path,
    label: &str,
    client: &impl Fn() -> Command,
    dependent: &str,
) -> Result<()> {
    let item = |id: &str| -> Result<Value> {
        let mut rows = work_item_rows_with(client(), &["--id", id])?;
        ensure!(
            rows.len() == 1 && rows[0]["id"] == id,
            "unexpected rows {rows:?}"
        );
        Ok(rows.remove(0))
    };
    let revision = |id: &str| -> Result<String> {
        Ok(item(id)?["revision"]
            .as_str()
            .context("missing revision")?
            .into())
    };
    let set = |id: &str, expected: &str, status: &str, rejection: Option<&str>| -> Result<()> {
        let result = client()
            .args([
                "vault",
                "set-work-item-status",
                "--id",
                id,
                "--revision",
                expected,
                "--status",
                status,
            ])
            .output()?;
        if let Some(diagnostic) = rejection {
            ensure!(
                !result.status.success()
                    && String::from_utf8_lossy(&result.stderr)
                        .to_ascii_lowercase()
                        .contains(diagnostic),
                "expected {diagnostic}: {result:?}"
            );
            println!(
                "{label}: {status} rejected with exit {:?}: {diagnostic}",
                result.status.code()
            );
        } else {
            let observed = revision(id)?;
            ensure!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).trim() == format!("{id} {observed}"),
                "status update and fresh UUID lookup disagree: {result:?}"
            );
            ensure!(
                item(id)?["work_item"]["status"] == status,
                "wrong persisted status"
            );
        }
        Ok(())
    };
    let parent = vault.join(format!("work-items/{CLI_WORK_ITEM_ID}.md"));
    let child = vault.join(format!("work-items/{dependent}.md"));
    let parent_todo = fs::read_to_string(&parent)?;
    let child_todo = fs::read_to_string(&child)?.replacen(
        "status: todo",
        &format!("status: todo\ndepends_on: [{CLI_WORK_ITEM_ID}]"),
        1,
    );
    fs::write(&child, &child_todo)?;
    let child_revision = revision(dependent)?;
    let todo_revision = revision(CLI_WORK_ITEM_ID)?;
    set(dependent, &child_revision, "completed", Some("blocked"))?;
    set(CLI_WORK_ITEM_ID, &todo_revision, "todo", None)?;
    ensure!(
        fs::read_to_string(&parent)? == parent_todo,
        "same-value update changed bytes"
    );
    set(CLI_WORK_ITEM_ID, &todo_revision, "cancelled", None)?;
    set(
        CLI_WORK_ITEM_ID,
        &todo_revision,
        "cancelled",
        Some("revision"),
    )?;
    ensure!(
        item(dependent)?["work_item"]["readiness"]["kind"] == "blocked",
        "cancelled prerequisite unblocked child"
    );
    set(CLI_WORK_ITEM_ID, &revision(CLI_WORK_ITEM_ID)?, "todo", None)?;

    drive_default_tui(
        client(),
        &[
            ("Month", &format!(":search {CLI_WORK_ITEM_ID}\r")),
            (&format!("› {CLI_WORK_ITEM}"), "\r"),
            ("Outline  ", ":work-item complete\r"),
            ("WorkItem · completed", ":work-item history\r"),
            ("1. Completed", "\x1b"),
            ("Space menu", ":view month\r"),
            ("Month", "q"),
        ],
    )?;
    let completed = item(CLI_WORK_ITEM_ID)?;
    ensure!(
        completed["work_item"]["status"] == "completed"
            && item(dependent)?["work_item"]["readiness"]["kind"] == "ready",
        "completion was not visible from a fresh CLI read"
    );
    set(
        CLI_WORK_ITEM_ID,
        &revision(CLI_WORK_ITEM_ID)?,
        "cancelled",
        Some("transition"),
    )?;
    drive_default_tui(
        client(),
        &[
            ("Month", &format!(":search {CLI_WORK_ITEM_ID}\r")),
            (&format!("› {CLI_WORK_ITEM}"), "\r"),
            ("Outline  ", ":work-item reopen\r"),
            ("WorkItem · todo", ":work-item cancel\r"),
            ("WorkItem · cancelled", ":work-item reopen\r"),
            ("WorkItem · todo", ":work-item history\r"),
            ("2. Reopened", "\x1b"),
            ("Space menu", "q"),
        ],
    )?;
    let reopened = item(CLI_WORK_ITEM_ID)?;
    ensure!(
        reopened["work_item"]["status"] == "todo"
            && reopened["revision"] != todo_revision
            && item(dependent)?["work_item"]["readiness"]["prerequisite_ids"]
                == serde_json::json!([CLI_WORK_ITEM_ID])
            && fs::read_to_string(parent)?
                .lines()
                .filter(|line| !line.starts_with("# mcbtodo completion-history/v1 "))
                .eq(parent_todo.lines())
            && fs::read_to_string(child)? == child_todo,
        "PTY reopen did not restore the parent and reblock the same child"
    );
    let events = client().args(["vault", "completion-events"]).output()?;
    ensure!(
        events.status.success() && events.stdout.is_empty(),
        "native writes emitted legacy events: {events:?}"
    );
    println!("{label}: lifecycle CLI and PTY passed with persisted UUIDs, revisions and readiness");
    Ok(())
}

pub(crate) fn work_item_rows(command: Command) -> Result<Vec<Value>> {
    work_item_rows_with(command, &[])
}

fn work_item_rows_with(mut command: Command, options: &[&str]) -> Result<Vec<Value>> {
    let result = command
        .args(["vault", "list-work-items"])
        .args(options)
        .output()?;
    ensure!(
        result.status.success(),
        "reading WorkItems failed: {result:?}"
    );
    String::from_utf8(result.stdout)?
        .lines()
        .map(|line| serde_json::from_str(line).context("decoding WorkItem row"))
        .collect()
}

fn markdown_bytes(dir: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            files.extend(markdown_bytes(&path)?);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            files.insert(path.clone(), fs::read(path)?);
        }
    }
    Ok(files)
}

impl TerminalSize {
    fn parser(self) -> vt100::Parser {
        vt100::Parser::new(self.rows, self.columns, 0)
    }
}

#[test]
fn terminal_markers_follow_cursor_updates_and_current_screen() {
    let mut terminal = TERMINAL_SIZE.parser();
    terminal.process(b"\x1b[?1049h\x1b[3;3HGra h Diff");
    terminal.process(b"\x1b[3;6Hp");
    assert!(terminal.screen().contents().contains("Graph Diff"));
    terminal.process(b"\x1b[2J");
    assert!(!terminal.screen().contents().contains("Graph Diff"));
}

#[test]
fn packaged_worker_failure_requires_the_expected_script_exit() {
    assert!(packaged_worker_failure_reason_is_valid(
        "script exited with exit status: 23\nstdout: \nstderr: "
    ));
    assert!(!packaged_worker_failure_reason_is_valid(
        "sandbox could not start the script: Bubblewrap failed to start the isolated runner \
         (exit status: 1): bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted"
    ));
    assert!(!packaged_worker_failure_reason_is_valid(
        "script exited with exit status: 1"
    ));
    assert!(!packaged_worker_failure_reason_is_valid(
        "sandbox could not start the script: required isolation unavailable"
    ));
}

fn read_terminal(master: &mut fs::File, transcript: &mut Vec<u8>) -> Result<()> {
    const MAX_TRANSCRIPT: u64 = 128 * 1024;
    let remaining = MAX_TRANSCRIPT.saturating_sub(transcript.len() as u64);
    match master.take(remaining).read_to_end(transcript) {
        Ok(_) => (),
        Err(error)
            if error.kind() == ErrorKind::WouldBlock
                || error.raw_os_error() == Some(Errno::IO.raw_os_error()) => {}
        Err(error) => return Err(error.into()),
    }
    ensure!(
        (transcript.len() as u64) < MAX_TRANSCRIPT,
        "terminal transcript exceeded the smoke test limit"
    );
    Ok(())
}

fn path_arg(path: &Path) -> Result<&str> {
    path.to_str().context("expected a UTF-8 smoke test path")
}

pub(crate) fn copy_fixture(source: &Path, destination: &Path) -> Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir(&target)?;
            copy_fixture(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
