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

mod agents;
mod codex;
mod daily;
mod planning;
mod proposals;
mod sandbox;
mod work_items;
#[path = "smoke/worker.rs"]
mod worker_checks;

use agents::*;
pub(crate) use codex::exercise_codex_workflow;
use daily::*;
use planning::*;
use proposals::*;
use sandbox::*;
pub(crate) use work_items::{DEEP_WORK_ITEM, exercise_work_item_capture, work_item_rows};
use worker_checks::*;
pub(crate) use worker_checks::{ensure_fixture_home, worker_fixture};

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

pub(crate) const MAPPING_UNIT: &str = "30000000-0000-4000-8000-000000000002";
const READ_SPEC_UNIT: &str = "30000000-0000-4000-8000-000000000001";
pub(crate) const TRANSLATION_UNIT: &str = "30000000-0000-4000-8000-000000000003";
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
    workflow_history(root, bin_dir)?;
    action_registry(root, bin_dir)?;
    vault_journey(root, bin_dir)?;
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir(&home)?;
    let smoke = Smoke { bin_dir, home };
    let empty_path = temp.path().join("empty-path");
    fs::create_dir(&empty_path)?;
    // The empty home now offers SQLite. Exercise that real first launch
    // separately, then explicitly initialise the Markdown-only timer cases.
    crate::journeys::first_tui(bin_dir)?;
    smoke.cli(&["init"])?;
    let mut first_run = smoke.command("mcbtodo");
    first_run.env("PATH", &empty_path);
    drive_default_tui(
        first_run,
        &[
            ("Start mcbtodo serve", " t"),
            ("i status", "i"),
            ("Timer failed", "q"),
        ],
    )?;
    verify_markdown_init(&smoke)?;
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
    drive_default_tui(smoke.command("mcbtodo"), &[("Start mcbtodo serve", "q")])?;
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
    )
    .context("compact terminal in an offline workspace")?;
    exercise_packaged_worker_rejects_malformed_prepare(bin_dir)
        .context("packaged worker preparation")?;
    let paths = smoke.paths();
    let vault = paths.vault_root();
    copy_fixture(&root.join("tests/fixtures/vault"), &vault)?;
    let rust_os = vault.join("projects/rust-os");
    fs::remove_dir_all(rust_os.join("units"))
        .with_context(|| format!("resetting units in {}", rust_os.display()))?;
    smoke.cli(&["validate"])?;
    exercise_supervisor_rejects_malformed_worker(temp.path(), bin_dir, root)
        .context("rejecting a malformed worker readiness frame")?;
    exercise_supervisor_rejects_malformed_result(temp.path(), bin_dir, root)
        .context("rejecting a malformed worker result")?;
    let (applied_proposal, mcp_workflow_revision) = exercise_planning(&smoke, &rust_os)
        .with_context(|| format!("planning in {}", rust_os.display()))?;

    let graph = temp.path().join("graph.yaml");
    fs::write(&graph, GRAPH)?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    ensure!(revision.len() == 64, "publication did not return a SHA-256");
    let mut daemon = smoke.start_daemon()?;
    smoke
        .watch_vault_in_tui(&mut daemon)
        .context("checking TUI reload across external edits and restart")?;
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
    smoke.cli(&["backup", "--verify", path_arg(&bundle)?])?;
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
        command
            .env("HOME", &self.home)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("MCBTODO_TEST_EFFECT_CRASH");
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
            reply["id"] == 1
                && reply["result"]["isError"] != true
                && reply["result"]["structuredContent"].is_object(),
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
            (
                paths.keymap_path(),
                "[keys.normal]\n'k' = 'navigation.up'\n",
            ),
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
            fs::read_to_string(paths.keymap_path())?.contains("Q = \"app.quit\""),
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

        let invalid_keymap = "[keys.normal]\nF5 = 'app.quit'\n";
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
            fs::read_to_string(paths.keymap_path())?.contains("Q = \"app.quit\""),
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
        wait("Start mcbtodo serve")?;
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
        self.start_daemon_command(self.command("mcbtodo").arg("serve"))
    }

    fn start_daemon_command(&self, command: &mut Command) -> Result<Daemon> {
        let mut daemon = Daemon(command.spawn().context("starting mcbtodo serve")?);
        poll("daemon socket", || {
            if let Some(status) = daemon.0.try_wait()? {
                bail!("mcbtodo serve quit with {status}");
            }
            if self.cli(&["timer", "status"]).is_err() {
                return Ok(false);
            }
            if let Some(status) = daemon.0.try_wait()? {
                bail!("mcbtodo serve exited during its readiness handshake with {status}");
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

pub(crate) struct Daemon(pub(crate) Child);

impl Daemon {
    pub(crate) fn stop(&mut self) -> Result<()> {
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

pub(crate) fn poll(label: &str, predicate: impl FnMut() -> Result<bool>) -> Result<()> {
    poll_for(label, Duration::from_secs(5), predicate)
}

pub(crate) fn poll_for(
    label: &str,
    timeout: Duration,
    mut predicate: impl FnMut() -> Result<bool>,
) -> Result<()> {
    let end = Instant::now() + timeout;
    loop {
        if predicate()? {
            return Ok(());
        }
        ensure!(Instant::now() < end, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(25));
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalSize {
    pub(crate) rows: NonZeroU16,
    pub(crate) columns: NonZeroU16,
}

const TERMINAL_SIZE: TerminalSize = TerminalSize {
    rows: NonZeroU16::new(30).unwrap(),
    columns: NonZeroU16::new(100).unwrap(),
};

pub(crate) fn drive_default_tui(command: Command, steps: &[(&str, &str)]) -> Result<()> {
    Smoke::drive_terminal(command, TERMINAL_SIZE, steps)?;
    Ok(())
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
    for entry in fs::read_dir(source).with_context(|| format!("listing {}", source.display()))? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir(&target).with_context(|| format!("creating {}", target.display()))?;
            copy_fixture(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).with_context(|| {
                format!(
                    "copying {} into {}",
                    entry.path().display(),
                    target.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Real PTY and terminal emulator, shared by business and proposal journeys.
pub(crate) struct Terminal {
    child: Daemon,
    master: fs::File,
    screen: vt100::Parser,
}

impl Terminal {
    pub(crate) fn start(command: Command, size: TerminalSize) -> Result<Self> {
        let (child, master) = Smoke::terminal(command, size)?;
        Ok(Self {
            child,
            master,
            screen: size.parser(),
        })
    }

    pub(crate) fn step(&mut self, keys: &str, marker: &str) -> Result<String> {
        self.master.write_all(keys.as_bytes())?;
        wait_for_terminal_marker(&mut self.child, &mut self.master, &mut self.screen, marker)?;
        Ok(self.screen.screen().contents())
    }

    pub(crate) fn quit(&mut self) -> Result<()> {
        self.master.write_all(b":quit\r")?;
        poll("TUI exit", || {
            let Some(status) = self.child.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "TUI exited with {status}");
            Ok(true)
        })
    }
}
