//! Exercise the owner's private cold snapshot through the same import and
//! explicit approval protocol as UpgradeActivity. No Android runtime required.
use mcbtodo_application::workspace::Workspace;
use mcbtodo_domain::Id;
use mcbtodo_mobile::{
    dispatch,
    handoff::{self, Failure},
};
use mcbtodo_platform::private_file::open_private_file;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
use tempfile::TempDir;

const VAULT: &str = ".mcbtodo/vault";
const RECORD: &str = ".mcbtodo/android-handoff/android-handoff.json";
const OUTPUT: &str = "workspace.out.tar";
const INPUT: &str = "workspace.in.tar";

fn accepted(reply: String) -> Value {
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    reply
}

fn action(files: &Path, request: Value) -> Value {
    accepted(handoff::dispatch(files, &request.to_string()))
}

fn fresh() -> TempDir {
    let files = tempfile::tempdir().unwrap();
    let view = action(files.path(), json!({"op":"prepare","pending":null}));
    assert_eq!(view["status"], "fresh");
    files
}

fn board(root: &Path) -> Value {
    accepted(dispatch(root, r#"{"op":"list"}"#))
}

fn add(before: &Value, title: &str) -> Value {
    json!({"op":"add","request_id":Id::new_v4(),"cursor":before["cursor"],"title":title})
}

fn write(root: &Path, title: &str) -> Value {
    accepted(dispatch(root, &add(&board(root), title).to_string()))
}

fn cursor(board: &Value) -> Value {
    serde_json::from_str(board["cursor"].as_str().unwrap()).unwrap()
}

fn record(files: &Path) -> Value {
    serde_json::from_slice(&fs::read(files.join(RECORD)).unwrap()).unwrap()
}

fn snapshot(files: &Path, owner: &Workspace) -> TempDir {
    let work = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(files.join(".mcbtodo"))
        .unwrap();
    owner.backup(&work.path().join("backup")).unwrap();
    work
}

fn stage(from: &Path, files: &Path, export: &Value) -> Value {
    let input = files.join(INPUT);
    fs::copy(from.join(OUTPUT), &input).unwrap();
    let digest = hex::encode(Sha256::digest(fs::read(&input).unwrap()));
    assert_eq!(export["sha256"], digest);
    let view = action(files, json!({"op":"import","pending":null}));
    // The SAF adapter removes the input immediately, before approval.
    fs::remove_file(input).unwrap();
    assert_eq!(view["status"], "review");
    assert_eq!(view["count"], export["count"]);
    assert_eq!(view["sha256"], digest);
    assert_eq!(view["source"]["root"], view["target"]["root"]);
    assert_ne!(view["source"]["epoch"], view["target"]["epoch"]);
    assert!(!files.join(VAULT).exists());
    assert_eq!(action(files, json!({"op":"prepare","pending":null})), view);
    view
}

fn approve(files: &Path, view: &Value) {
    let request = json!({"op":"confirm","token":view["token"],"pending":null});
    assert_eq!(action(files, request)["status"], "ready");
    assert_eq!(record(files)["approved"], true);
    assert_eq!(cursor(&board(&files.join(VAULT))), view["target"]);
}

// Each archived step is an immutable account of a previous approval. Neither
// its old confirmation token nor a nested copy of its history should survive.
fn check_trace(step: &Value, prior: &Value) {
    for key in ["package", "cursor", "selection", "decisions"] {
        assert_eq!(step[key], prior["source"][key], "{key}");
    }
    for key in [
        "sha256",
        "target",
        "count",
        "receipt",
        "source_seal",
        "target_seal",
    ] {
        assert_eq!(step[key], prior[key], "{key}");
    }
    assert!(step.get("token").is_none());
    assert!(step.get("history").is_none());
}

fn round_trip(from: &Path, prior: &[Value]) -> TempDir {
    let vault = from.join(VAULT);
    let before = board(&vault);
    let owner = Workspace::open(&vault).unwrap();
    let work = snapshot(from, &owner);
    // Keep the live SQLite owner open throughout packaging.
    let export = handoff::export_gpui(from, &work.path().join("backup")).unwrap();
    assert_eq!(export["ok"], true);
    assert_eq!(export["count"], before["items"].as_array().unwrap().len());
    drop(owner);
    work.close().unwrap();
    assert_eq!(board(&vault), before);

    let destination = fresh();
    let files = destination.path();
    let view = stage(from, files, &export);
    assert_eq!(view["source"], cursor(&before));
    assert_eq!(view["history_count"], prior.len());
    assert_eq!(view.get("pending"), Some(&Value::Null));
    assert_eq!(view["receipt"], "none");
    let message = view["message"].as_str().unwrap();
    assert!(message.contains("正式版备份"));
    assert!(message.contains(export["sha256"].as_str().unwrap()));
    approve(files, &view);
    assert_eq!(board(&files.join(VAULT))["items"], before["items"]);
    let review = action(files, json!({"op":"review"}));
    assert_eq!(review["history_count"], prior.len());
    assert_eq!(review["receipt"], "none");
    assert!(review["pending"].is_null());
    if let Some(first) = prior.first()
        && let Some(raw) = first["source"]["decisions"]["pending"].as_str()
    {
        assert!(message.contains(raw));
        assert!(review["message"].as_str().unwrap().contains(raw));
    }
    let source = &record(files)["source"];
    assert_eq!(source["package"], "gpui");
    assert!(source["selection"].is_null());
    assert_eq!(
        source["decisions"],
        json!({"pending":null,"retired":null,"acknowledged":null})
    );
    let steps = source["history"].as_array().map_or(&[][..], Vec::as_slice);
    assert_eq!(steps.len(), prior.len());
    for (step, original) in steps.iter().zip(prior) {
        check_trace(step, original);
    }
    destination
}

#[test]
fn fresh_empty_vault_can_be_backed_up_without_a_migration_record() {
    let source = fresh();
    let before = board(&source.path().join(VAULT));
    assert_eq!(before["items"], json!([]));
    let restored = round_trip(source.path(), &[]);
    assert!(!source.path().join(RECORD).exists());
    let after = write(&restored.path().join(VAULT), "首次恢复后新增");
    assert_eq!(after["items"].as_array().unwrap().len(), 1);
}

#[test]
fn same_package_unreadable_request_is_only_archival_after_restore() {
    let original = fresh();
    let files = original.path();
    let legacy = files.join("workspace");
    let before = write(&legacy, "旧版已保存的任务");
    // Malformed JSON must survive without parsing, trimming or replay.
    let raw = "  {坏请求\n  \"title\":\"原文 & 空白\"  ";
    let view = action(files, json!({"op":"prepare","pending":raw}));
    assert_eq!(view["status"], "review");
    assert_eq!(view["receipt"], "unverified");
    assert_eq!(view["pending"], raw);
    let confirm = json!({"op":"confirm","token":view["token"],"pending":raw});
    assert_eq!(action(files, confirm)["status"], "ready");
    let approved = record(files);
    assert_eq!(approved["source"]["package"], "native");
    assert_eq!(approved["source"]["decisions"]["pending"], raw);
    assert_eq!(approved["receipt"], "unverified");
    assert!(approved["source_seal"].is_string());
    assert!(approved["sha256"].is_null());

    let restored = round_trip(files, &[approved]);
    let target = restored.path();
    let vault = target.join(VAULT);
    assert_eq!(board(&vault)["items"], before["items"]);
    let after = write(&vault, "新世代可以继续写入");
    let journal = fs::read(target.join(RECORD)).unwrap();
    let review = action(target, json!({"op":"review"}));
    assert_eq!(review["status"], "ready");
    let message = review["message"].as_str().unwrap();
    assert!(message.contains(raw));
    assert!(message.contains("无法核对原请求"));
    assert_eq!(review["receipt"], "none");
    assert!(review["pending"].is_null());
    assert_eq!(fs::read(target.join(RECORD)).unwrap(), journal);
    assert_eq!(board(&vault), after);
    assert_eq!(board(&legacy), before);
}

fn approved_preview(matched: bool) -> (TempDir, String) {
    let preview = tempfile::tempdir().unwrap();
    let root = preview.path().join("workspace");
    let before = write(&root, "从预览版迁入");
    let change = add(&before, "回复未知，不能重发");
    let pending = serde_json::to_string_pretty(&change).unwrap();
    if matched {
        accepted(dispatch(&root, &pending));
    }
    let acknowledged = Id::new_v4();
    let export = accepted(dispatch(
        &root,
        &json!({
            "op":"export_preview", "pending":pending,
            "retired":"第一次核对\n\n第二次核对", "acknowledged":acknowledged
        })
        .to_string(),
    ));
    let owner = fresh();
    let files = owner.path();
    let view = stage(preview.path(), files, &export);
    let receipt = if matched { "matched" } else { "missing" };
    assert_eq!(view["pending"], pending);
    assert_eq!(view["receipt"][receipt], change["request_id"]);
    approve(files, &view);
    assert_eq!(board(&files.join(VAULT))["items"], board(&root)["items"]);
    let decisions = &record(files)["source"]["decisions"];
    assert_eq!(decisions["pending"], pending);
    assert_eq!(decisions["retired"], "第一次核对\n\n第二次核对");
    assert_eq!(decisions["acknowledged"], json!(acknowledged));
    (owner, pending)
}

#[test]
fn two_restores_keep_the_original_decision_read_only_and_include_new_work() {
    for matched in [false, true] {
        let (first, pending) = approved_preview(matched);
        let mut prior = vec![record(first.path())];
        let second = round_trip(first.path(), &prior);
        prior.push(record(second.path()));
        let expected = write(&second.path().join(VAULT), "第一次恢复后新增");
        let third = round_trip(second.path(), &prior);
        let root = third.path().join(VAULT);
        let restored = board(&root);
        assert_eq!(restored["items"], expected["items"]);
        assert_ne!(cursor(&restored)["epoch"], prior[0]["target"]["epoch"]);
        let check = json!({"op":"pending","change":pending});
        assert_eq!(
            accepted(dispatch(&root, &check.to_string()))["receipt"],
            matched
        );
        let replay: Value = serde_json::from_str(&dispatch(&root, &pending)).unwrap();
        assert_eq!(replay["ok"], false);
        assert_eq!(board(&root), restored);
    }
}

fn rejected(files: &Path, backup: &Path, expected: Failure) {
    let error = handoff::export_gpui(files, backup).unwrap_err();
    assert_eq!(error.downcast_ref::<Failure>(), Some(&expected));
    assert!(
        fs::symlink_metadata(files.join(OUTPUT))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    );
}

#[test]
fn changed_archived_receipt_after_import_prevents_approval() {
    let (owner, _) = approved_preview(false);
    let files = owner.path();
    let db = Workspace::open(&files.join(VAULT)).unwrap();
    let work = snapshot(files, &db);
    let export = handoff::export_gpui(files, &work.path().join("backup")).unwrap();
    let target = fresh();
    let dest = target.path();
    let view = stage(files, dest, &export);
    // The archive has passed all checks and the SAF adapter removed it.
    // Reopening this private review must still check the restored ledger.
    let journal = dest.join(RECORD);
    let original = fs::read(&journal).unwrap();
    let mut review = record(dest);
    let receipt = &mut review["source"]["history"][0]["receipt"];
    assert!(receipt["missing"].is_string());
    *receipt = json!({"matched":receipt["missing"]});
    fs::write(&journal, review.to_string()).unwrap();
    let confirm = json!({"op":"confirm","token":view["token"],"pending":null});
    let failed: Value =
        serde_json::from_str(&handoff::dispatch(dest, &confirm.to_string())).unwrap();
    assert_eq!(failed["ok"], false);
    assert!(!dest.join(VAULT).exists());
    assert_eq!(record(dest)["approved"], false);
    fs::write(journal, original).unwrap();
    approve(dest, &view);
}

#[test]
fn unapproved_or_inconsistent_history_cannot_be_exported() {
    let (owner, _) = approved_preview(false);
    let files = owner.path();
    let db = Workspace::open(&files.join(VAULT)).unwrap();
    let work = snapshot(files, &db);
    let backup = work.path().join("backup");
    let original = record(files);
    let mut unapproved = original.clone();
    unapproved["approved"] = json!(false);
    let mut wrong_epoch = original.clone();
    wrong_epoch["target"]["epoch"] = json!(Id::new_v4());
    let mut false_receipt = original.clone();
    false_receipt["receipt"] = json!({"matched":original["receipt"]["missing"]});
    for (bad, expected) in [
        (unapproved, Failure::WrongInstallation),
        (wrong_epoch, Failure::WrongInstallation),
        (false_receipt, Failure::Verification),
    ] {
        fs::write(files.join(RECORD), bad.to_string()).unwrap();
        rejected(files, &backup, expected);
    }
    fs::write(files.join(RECORD), original.to_string()).unwrap();
    assert!(handoff::export_gpui(files, &backup).is_ok());
}

#[test]
fn foreign_damaged_expired_or_busy_snapshots_publish_no_document() {
    let owner = fresh();
    let files = owner.path();
    let db = Workspace::create(&files.join(VAULT), "本机").unwrap();
    let other = tempfile::tempdir().unwrap();
    let foreign = Workspace::create(&other.path().join("other"), "其他库").unwrap();
    let unrelated = snapshot(files, &foreign);
    rejected(
        files,
        &unrelated.path().join("backup"),
        Failure::WrongInstallation,
    );

    let work = snapshot(files, &db);
    let backup = work.path().join("backup");
    let lock = open_private_file(&files.join(".mcbtodo/state/android-open.lock")).unwrap();
    lock.lock().unwrap();
    rejected(files, &backup, Failure::VerifyBusy);
    drop(lock);
    fs::write(files.join(INPUT), b"incomplete").unwrap();
    rejected(files, &backup, Failure::WrongInstallation);
    fs::remove_file(files.join(INPUT)).unwrap();
    fs::write(backup.join("workspace.sqlite3"), b"truncated").unwrap();
    rejected(files, &backup, Failure::Verification);
    work.close().unwrap();
    rejected(files, &backup, Failure::Verification);
}

#[test]
fn capture_never_replays_an_uncertain_owner_or_exposes_private_errors() {
    use anyhow::Context;
    let home = fresh();
    let files = home.path();
    let _db = Workspace::create(&files.join(VAULT), "private fixture").unwrap();
    let original = files.join(OUTPUT);
    fs::write(&original, "previous export").unwrap();
    let raw = handoff::with_owner(files, r#"{"op":"backup"}"#, |paths, _| {
        for name in ["android-backup.lock", "android-open.lock", ".settings.lock"] {
            let lock = open_private_file(&paths.state_dir().join(name))?;
            assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
        }
        // A duplicate attempt would find this marker and fail the test.
        fs::File::create_new(paths.home_dir().join("once"))?;
        Err(std::io::Error::other("private URI, token, and request"))
            .context(Failure::RecoveryRequired)
    });
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap(),
        json!({
            "ok":false, "stage":"owner", "code":"recovery_required"
        })
    );
    assert!(files.join("once").is_file());
    assert_eq!(fs::read(original).unwrap(), b"previous export");
}
