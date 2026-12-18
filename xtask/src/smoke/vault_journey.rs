use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{RUST_OS_PROJECT, Smoke, copy_fixture, path_arg};

const INBOX: &str = "60000000-0000-4000-8000-000000000021";
const APPLY: &str = "60000000-0000-4000-8000-000000000022";
const STALE: &str = "60000000-0000-4000-8000-000000000023";
const OTHER_PROJECT: &str = "60000000-0000-4000-8000-000000000024";
const INTERRUPTED: &str = "60000000-0000-4000-8000-000000000025";
// This is the Task UUID derived from INBOX by the Inbox conversion contract.
const TASK: &str = "066286fa-8aac-5a97-8d11-9567a6c2fb99";
const TITLE: &str = "Verify the page-table journal";
const BODY: &str = "Keep the original review notes.";
const TAG: &str = "follow-up";
const TRIAGE: &str = "propose_triage_inbox";

pub(crate) fn run(root: &Path, bin_dir: &Path, baseline_bin_dir: Option<&Path>) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: temp.path().join("source"),
    };
    fs::create_dir(&smoke.home)?;
    smoke.cli(&["init"])?;
    let vault = smoke.paths().vault_root();
    copy_fixture(&root.join("tests/fixtures/vault"), &vault)?;
    // Exercise backup of user content outside the Markdown schema as well.
    fs::write(vault.join("calendar/.review-attachment"), b"fixture\0\xff")?;
    smoke.cli(&[
        "vault",
        "create-project",
        "--id",
        OTHER_PROJECT,
        "--slug",
        "alternate-review",
        "--title",
        "Alternate review",
    ])?;
    let capture = smoke.cli(&[
        "vault",
        "capture-inbox",
        "--id",
        INBOX,
        "--title",
        TITLE,
        "--body",
        BODY,
        "--tag",
        TAG,
    ])?;
    ensure!(
        capture.starts_with(&format!("{INBOX} ")),
        "capture returned {capture:?}"
    );

    let inbox_path = PathBuf::from(format!("inbox/{INBOX}.md"));
    let before = vault_files(&vault)?;
    let captured_markdown = before
        .get(&inbox_path)
        .context("captured Markdown missing")?;
    let inbox = read_inbox(&smoke)?;
    let revision = inbox["revision"]
        .as_str()
        .context("Inbox revision missing")?;
    ensure!(
        inbox["id"] == INBOX
            && inbox["title"] == TITLE
            && inbox["project_id"].is_null()
            && inbox["tags"] == json!([TAG])
            && inbox["captured_at"].is_string()
            && revision == digest(captured_markdown),
        "unexpected captured Inbox entry: {inbox}"
    );
    let projects = smoke.mcp_call("list_projects", json!({}))?;
    let tasks = smoke.mcp_call("list_tasks", json!({}))?;
    let initial_tasks = tasks["tasks"].as_array().context("tasks missing")?;

    let arguments = |id, project| {
        json!({
            "request_id": id, "inbox_id": INBOX, "project_id": project, "expected_revision": revision,
        })
    };
    let apply = arguments(APPLY, RUST_OS_PROJECT);
    let competing = arguments(STALE, OTHER_PROJECT);
    let receipt = json!({"proposal_id": APPLY, "status": "queued"});
    let intake = Smoke {
        bin_dir: baseline_bin_dir.unwrap_or(bin_dir),
        home: smoke.home.clone(),
    };
    ensure!(
        intake.mcp_call(TRIAGE, apply.clone())? == receipt
            && intake.mcp_call(TRIAGE, competing.clone())?["proposal_id"] == STALE,
        "intake did not queue both requests"
    );
    let proposals = intake.json(&["proposal", "list"])?;
    let queue = smoke.paths().proposals_dir();
    let records = [APPLY, STALE].map(|id| queue.join(format!("{id}.json")));
    let [first, second] = &records;
    let pending_bytes = [fs::read(first)?, fs::read(second)?];
    for _ in 0..2 {
        ensure!(
            smoke.mcp_call(TRIAGE, apply.clone())? == receipt,
            "MCP changed the request receipt"
        );
    }
    ensure!(
        smoke.mcp_call(TRIAGE, competing.clone())?["proposal_id"] == STALE,
        "missing competing proposal receipt"
    );
    ensure!(
        smoke.json(&["proposal", "list"])? == proposals
            && [fs::read(first)?, fs::read(second)?] == pending_bytes,
        "candidate reads or replays changed the original pending records"
    );
    let pending = proposals.as_array().context("proposal list missing")?;
    ensure!(
        pending.len() == 2,
        "queue contains unexpected records: {proposals}"
    );
    for (proposal, id, project) in [
        (&pending[0], APPLY, RUST_OS_PROJECT),
        (&pending[1], STALE, OTHER_PROJECT),
    ] {
        ensure!(
            proposal["id"] == id
                && proposal["status"] == "pending"
                && proposal["target_title"] == TITLE
                && proposal["expected_revision"] == revision
                && proposal["operation"]
                    == json!({
                        "kind": "triage_inbox", "inbox_id": INBOX, "project_id": project,
                        "expected_revision": revision,
                    }),
            "review differs from submitted request: {proposal}"
        );
    }
    assert_files(&before, &vault_files(&vault)?, "MCP submission and replay")?;

    let mut daemon = smoke.start_daemon()?;
    let applied_message = format!("Applied proposal {APPLY}");
    smoke.drive_tui(
        "UTC",
        &[
            ("NORMAL", ":inbox\r"),
            (TITLE, ":proposals\r"),
            ("Enter review", "\r"),
            (&format!("\"inbox_id\": \"{INBOX}\""), ""),
            (&format!("\"project_id\": \"{RUST_OS_PROJECT}\""), ""),
            (&format!("\"expected_revision\": \"{revision}\""), "a"),
            ("Type 'apply' to confirm: ", "apply\n"),
            (&applied_message, "\x1b"),
            ("NORMAL", "q"),
        ],
    )?;
    daemon.stop()?;

    let after = vault_files(&vault)?;
    let assigned = read_inbox(&smoke)?;
    let mut expected_inbox = inbox.clone();
    expected_inbox["project_id"] = json!(RUST_OS_PROJECT);
    let inbox_markdown = after
        .get(&inbox_path)
        .context("triage lost the Inbox source")?;
    expected_inbox["revision"] = json!(digest(inbox_markdown));
    ensure!(
        assigned == expected_inbox
            && assigned["revision"] != revision
            && str::from_utf8(inbox_markdown)?.contains(BODY),
        "triage changed the source identity or lost its capture metadata: {assigned}"
    );
    let after_tasks = smoke.mcp_call("list_tasks", json!({}))?;
    let rows = after_tasks["tasks"]
        .as_array()
        .context("tasks missing after triage")?;
    let created = rows
        .iter()
        .find(|row| row["id"] == TASK)
        .context("triaged Task missing")?;
    ensure!(
        rows.len() == initial_tasks.len() + 1
            && initial_tasks.iter().all(|row| rows.contains(row))
            && created["project_id"] == RUST_OS_PROJECT
            && created["title"] == TITLE,
        "triage produced unexpected Task relations: {after_tasks}"
    );
    let task_path = PathBuf::from(format!("projects/rust-os/tasks/{TASK}.md"));
    let task = after
        .get(&task_path)
        .context("triaged Task Markdown missing")?;
    let task_text = str::from_utf8(task)?;
    ensure!(
        created["revision"] == digest(task)
            && task_text.lines().any(|line| line == "status: todo")
            && task_text.contains(TAG)
            && task_text.contains(BODY),
        "triaged Task lost its content or initial status: {task_text}"
    );
    let mut expected_files = before;
    expected_files.insert(inbox_path, inbox_markdown.clone());
    expected_files.insert(task_path, task.clone());
    assert_files(&expected_files, &after, "approved Inbox triage")?;

    let mut decided = proposals;
    decided[0]["status"] = json!("applied");
    ensure!(
        smoke.json(&["proposal", "list"])? == decided,
        "approval changed the wrong proposal"
    );
    let failure = smoke.approve_proposal(STALE, false)?;
    ensure!(
        failure.contains(&format!("stale revision for document {INBOX}")),
        "old Inbox revision did not produce a visible conflict: {failure}"
    );
    assert_files(&after, &vault_files(&vault)?, "stale decision")?;
    ensure!(
        smoke.json(&["proposal", "list"])? == decided,
        "stale decision changed the queue"
    );
    for _ in 0..2 {
        smoke.cli(&["proposal", "reject", STALE])?;
    }
    decided[1]["status"] = json!("rejected");
    for (arguments, id) in [(apply.clone(), APPLY), (competing.clone(), STALE)] {
        ensure!(
            smoke.mcp_call(TRIAGE, arguments)? == json!({"proposal_id": id, "status": "queued"}),
            "decided request {id} lost its receipt"
        );
    }
    smoke.cli(&["proposal", "apply", APPLY])?;
    assert_files(&after, &vault_files(&vault)?, "decided request replay")?;
    ensure!(
        smoke.json(&["proposal", "list"])? == decided,
        "replay altered proposal decisions"
    );

    let interrupted = json!({
        "request_id": INTERRUPTED, "project_id": RUST_OS_PROJECT, "title": "Interrupted capture",
    });
    smoke.mcp_call("propose_capture_task", interrupted.clone())?;
    let name = format!("{INTERRUPTED}.json");
    let path = smoke.paths().proposals_dir().join(&name);
    let mut record = smoke.json(&["proposal", "show", INTERRUPTED])?;
    ensure!(record["status"] == "pending", "missing capture proposal");
    // Model a restart with a durable intent and no final receipt.
    record["status"] = json!("applying");
    let applying_bytes = serde_json::to_vec(&record)?;
    fs::write(&path, &applying_bytes)?;
    decided
        .as_array_mut()
        .context("proposal list missing")?
        .push(record);
    assert_uncertain_capture(&smoke, &after, &name, &applying_bytes, &interrupted)?;

    let bundle = temp.path().join("backup");
    let restored = Smoke {
        bin_dir,
        home: temp.path().join("restored"),
    };
    smoke.cli(&["backup", path_arg(&bundle)?])?;
    restored.cli(&["restore", path_arg(&bundle)?, path_arg(&restored.home)?])?;
    restored.cli(&["validate"])?;
    let restored_vault = restored.paths().vault_root();
    assert_files(&after, &vault_files(&restored_vault)?, "backup/restore")?;
    ensure!(
        read_inbox(&restored)? == assigned
            && restored.mcp_call("list_projects", json!({}))? == projects
            && restored.mcp_call("list_tasks", json!({}))? == after_tasks
            && restored.json(&["proposal", "list"])? == decided,
        "restored Inbox, Projects, Tasks or proposal decisions differ"
    );
    ensure!(
        restored.mcp_call(TRIAGE, apply)? == receipt,
        "restored request lost its receipt"
    );
    ensure!(
        restored.mcp_call(TRIAGE, competing)? == json!({"proposal_id": STALE, "status": "queued"}),
        "restored rejected request lost its receipt"
    );
    restored.cli(&["proposal", "apply", APPLY])?;
    restored.cli(&["proposal", "reject", STALE])?;
    assert_uncertain_capture(&restored, &after, &name, &applying_bytes, &interrupted)?;
    ensure!(
        restored.json(&["proposal", "list"])? == decided,
        "restored replay changed the queue"
    );
    let _daemon = restored.start_daemon()?;
    restored.drive_tui(
        "UTC",
        &[
            ("NORMAL", ":inbox\r"),
            ("Inbox is empty", ":outline\r"),
            (TITLE, "q"),
        ],
    )?;
    assert_files(
        &after,
        &vault_files(&restored_vault)?,
        "restored Vault replay and reopen",
    )?;
    println!(
        "Vault journey preserved Inbox {INBOX}, Task {TASK} and applied/rejected/Applying proposals"
    );
    Ok(())
}

fn assert_uncertain_capture(
    smoke: &Smoke<'_>,
    expected_vault: &VaultFiles,
    record_name: &str,
    expected_record: &[u8],
    request: &Value,
) -> Result<()> {
    let output = smoke
        .command("mcbtodo")
        .args(["proposal", "apply", INTERRUPTED])
        .output()?;
    let failure = String::from_utf8(output.stderr)?;
    ensure!(
        !output.status.success() && failure.contains("a prior apply has an uncertain outcome"),
        "Apply replay did not report uncertainty: {failure}"
    );
    ensure!(
        smoke.mcp_call("propose_capture_task", request.clone())?
            == json!({"proposal_id": INTERRUPTED, "status": "queued"})
            && fs::read(smoke.paths().proposals_dir().join(record_name))? == expected_record,
        "a replay changed the Applying proposal"
    );
    assert_files(
        expected_vault,
        &vault_files(&smoke.paths().vault_root())?,
        "Applying proposal replay",
    )
}

fn read_inbox(smoke: &Smoke<'_>) -> Result<Value> {
    let cli: Value = serde_json::from_str(&smoke.cli(&["vault", "list-inbox"])?)
        .context("expected exactly one Inbox entry in CLI JSON Lines")?;
    let mcp = smoke.mcp_call("list_inbox", json!({}))?;
    ensure!(
        mcp["inbox"] == json!([cli]),
        "CLI and MCP disagree on Inbox identity or revision"
    );
    Ok(cli)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

type VaultFiles = BTreeMap<PathBuf, Vec<u8>>;

fn vault_files(root: &Path) -> Result<VaultFiles> {
    fn visit(root: &Path, relative: &Path, files: &mut VaultFiles) -> Result<()> {
        for entry in fs::read_dir(root.join(relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                visit(root, &path, files)?;
            } else {
                ensure!(kind.is_file(), "unexpected Vault entry {}", path.display());
                if path != Path::new(".mcbtodo-vault.lock") {
                    files.insert(path, fs::read(entry.path())?);
                }
            }
        }
        Ok(())
    }
    let mut files = VaultFiles::new();
    visit(root, Path::new(""), &mut files)?;
    Ok(files)
}

fn assert_files(expected: &VaultFiles, actual: &VaultFiles, step: &str) -> Result<()> {
    for (path, bytes) in expected {
        ensure!(
            actual.get(path) == Some(bytes),
            "{step}: changed or missing {}",
            path.display()
        );
    }
    for path in actual.keys() {
        ensure!(
            expected.contains_key(path),
            "{step}: unexpected file {}",
            path.display()
        );
    }
    Ok(())
}
