//! Durable behaviors from the original WorkspaceTest and TransferTest instruments.
//! Exercise the real owners. Android views and platform preferences stay in device QA.

use mcbtodo_domain::Id;
use mcbtodo_mobile::{dispatch, handoff};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn accepted(reply: String) -> Value {
    let v: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    v
}

fn mobile(root: &Path, command: Value) -> Value {
    accepted(dispatch(root, &command.to_string()))
}

fn list(root: &Path) -> Value {
    mobile(root, json!({"op":"list"}))
}

fn add(board: &Value, title: &str) -> Value {
    json!({"op":"add","cursor":board["cursor"],"request_id":Id::new_v4(),"title":title})
}

#[test]
fn conflicted_title_can_be_resubmitted_as_a_new_decision_after_refresh() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().join("workspace");
    let start = mobile(&root, add(&list(&root), "核对行程"));
    let id = &start["items"][0]["id"];
    let edit = |board: &Value, title: &str| {
        json!({
            "op":"edit", "cursor":board["cursor"], "request_id":Id::new_v4(), "id":id,"title":title
        })
    };
    let draft = "核对行程 🌱";
    let stale = edit(&start, draft);
    let other = mobile(&root, edit(&start, "确认行程"));
    let rejected: Value = serde_json::from_str(&dispatch(&root, &stale.to_string())).unwrap();
    assert_eq!(rejected["code"], "conflict");
    let refresh = list(&root);
    assert_eq!(refresh, other);
    let retry = edit(&refresh, draft);
    let after = mobile(&root, retry.clone());
    assert_eq!(
        after["items"],
        json!([{"id":id,"title":draft,"ready":true,"done":false}])
    );
    for (request, matched) in [(stale, false), (retry, true)] {
        let lookup = mobile(&root, json!({"op":"pending","change":request.to_string()}));
        assert_eq!(lookup["request_id"], request["request_id"]);
        assert_eq!(lookup["receipt"], matched);
    }
    assert_eq!(list(&root), after);
}

#[test]
fn receipt_arriving_during_review_requires_a_new_token_and_the_original_journal() {
    let files = tempfile::tempdir().unwrap();
    let home = files.path();
    let root = home.join("workspace");
    let before = list(&root);
    let request = add(&before, "唯一一次");
    let raw = serde_json::to_string_pretty(&request).unwrap();
    let prepare = || {
        accepted(handoff::dispatch(
            home,
            &json!({"op":"prepare","pending":raw}).to_string(),
        ))
    };
    let confirm = |view: &Value, pending: &str| -> Value {
        let command = json!({"op":"confirm","token":view["token"],"pending":pending});
        serde_json::from_str(&handoff::dispatch(home, &command.to_string())).unwrap()
    };

    let missing = prepare();
    assert_eq!(missing["receipt"]["missing"], request["request_id"]);
    assert_eq!(prepare(), missing);
    assert_eq!(list(&root), before);
    // A separate old owner commits after the first lookup. A stale "missing"
    // decision must not activate the copy without the committed work.
    let current = mobile(&root, request.clone());
    assert_eq!(confirm(&missing, &raw)["ok"], false);
    let found = prepare();
    assert_ne!(found["token"], missing["token"]);
    assert_eq!(found["receipt"]["matched"], request["request_id"]);
    assert_eq!(confirm(&missing, &raw)["ok"], false);
    let mut changed = request.clone();
    changed["title"] = json!("另一个请求");
    for changed_text in [changed.to_string(), request.to_string()] {
        // Even reformatting the JSON changes the original journal bytes.
        assert_eq!(confirm(&found, &changed_text)["ok"], false);
        assert!(!home.join(".mcbtodo/vault").exists());
        assert_eq!(prepare(), found);
    }
    assert_eq!(confirm(&found, &raw)["status"], "ready");
    assert_eq!(
        list(&home.join(".mcbtodo/vault"))["items"],
        current["items"]
    );
    assert_eq!(list(&root), current);
}

#[test]
fn archived_requests_stay_archived_and_keep_only_the_last_known_acknowledgement() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().join("workspace");
    let sent = add(&list(&root), "整理车票");
    let before = mobile(&root, sent.clone());
    let missing = add(&before, "不能重发");
    // This is the exact journal shape left by the old explicit close action.
    // The exporter must never parse the retired entries as new pending work.
    let retired = format!("{sent}\n\n{missing}");
    let decisions = json!({"pending":null,"retired":retired,"acknowledged":sent["request_id"]});
    let mut export = decisions.clone();
    export["op"] = json!("export_preview");
    mobile(&root, export);
    let target = tempfile::tempdir().unwrap();
    let home = target.path();
    let input = home.join("workspace.in.tar");
    fs::rename(root.with_added_extension("out.tar"), &input).unwrap();
    let review = accepted(handoff::dispatch(home, r#"{"op":"import","pending":null}"#));
    fs::remove_file(input).unwrap();
    assert_eq!(review["receipt"], "none");
    assert!(review["pending"].is_null());
    let approve = json!({"op":"confirm","token":review["token"],"pending":null});
    assert_eq!(
        accepted(handoff::dispatch(home, &approve.to_string()))["status"],
        "ready"
    );
    let file = home.join(".mcbtodo/android-handoff/android-handoff.json");
    let record: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(record["source"]["decisions"], decisions);
    let vault = home.join(".mcbtodo/vault");
    assert_eq!(list(&vault)["items"], before["items"]);
    assert_eq!(list(&root), before);
}

#[test]
fn restore_survives_input_removal_and_rejects_the_exact_source_write() {
    let files = tempfile::tempdir().unwrap();
    let a = files.path().join("a");
    let b = files.path().join("b");
    let request = add(&list(&a), "从另一份备份恢复");
    let source = mobile(&a, request.clone());
    let export = mobile(&a, json!({"op":"export","cursor":source["cursor"]}));
    let input = b.with_added_extension("in.tar");
    fs::rename(a.with_added_extension("out.tar"), &input).unwrap();
    let empty = list(&b);
    let view = mobile(&b, json!({"op":"restore","cursor":empty["cursor"]}));
    fs::remove_file(input).unwrap();
    assert_eq!(view["sha256"], export["sha256"]);
    assert_eq!(list(&b), empty);
    assert_eq!(mobile(&b, json!({"op":"resume"})), view);
    let activate = |choice: &Value| {
        let cmd = json!({"op":"activate","token":choice["token"]});
        assert_eq!(mobile(&b, cmd.clone()), mobile(&b, cmd));
    };
    activate(&view);
    let restored = list(&b);
    assert_eq!(restored["items"], source["items"]);
    // The original UUID has a valid receipt in the restored copy. Its old
    // epoch is eligible for lookup but must still be rejected for writes.
    let lookup = mobile(&b, json!({"op":"pending","change":request.to_string()}));
    assert_eq!(lookup["receipt"], true);
    let replay: Value = serde_json::from_str(&dispatch(&b, &request.to_string())).unwrap();
    assert_eq!(replay["code"], "conflict");
    assert_eq!(list(&b), restored);
    let previous = mobile(&b, json!({"op":"previous","cursor":restored["cursor"]}));
    activate(&previous);
    assert_eq!(list(&b), empty);
    assert_eq!(list(&a), source);
}

#[test]
fn damaged_pending_without_acknowledgement_requires_the_original_text() {
    let files = tempfile::tempdir().unwrap();
    let home = files.path();
    let root = home.join("workspace");
    let request = add(&list(&root), "唯一一次");
    let retired = request.to_string();
    let original = mobile(&root, request);
    let damaged = "{原文未写完\n🔎";
    let exported = mobile(
        &root,
        json!({"op":"export_preview", "pending":damaged, "retired":retired, "acknowledged":null}),
    );
    assert_eq!(exported["count"], 1);
    let target = tempfile::tempdir().unwrap();
    fs::copy(
        root.with_added_extension("out.tar"),
        target.path().join("workspace.in.tar"),
    )
    .unwrap();
    let imported = accepted(handoff::dispatch(
        target.path(),
        r#"{"op":"import","pending":null}"#,
    ));
    assert_eq!(imported["pending"], damaged);
    assert_eq!(imported["receipt"], "unverified");
    let record: Value = serde_json::from_slice(
        &fs::read(
            target
                .path()
                .join(".mcbtodo/android-handoff/android-handoff.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        record["source"]["decisions"],
        json!({
            "pending":damaged, "retired":retired, "acknowledged":null
        })
    );

    // A same-package approval must still present the journal's exact contents.
    // Treating malformed text as a missing preference would lose that evidence.
    let prepare = || {
        accepted(handoff::dispatch(
            home,
            &json!({"op":"prepare","pending":damaged}).to_string(),
        ))
    };
    let review = prepare();
    assert_eq!(review["receipt"], "unverified");
    let confirm = |pending: Value| -> Value {
        let request = json!({"op":"confirm","token":review["token"],"pending":pending});
        serde_json::from_str(&handoff::dispatch(home, &request.to_string())).unwrap()
    };
    assert_eq!(confirm(Value::Null)["ok"], false);
    assert!(!home.join(".mcbtodo/vault").exists());
    assert_eq!(prepare(), review);
    assert_eq!(confirm(json!(damaged))["status"], "ready");
    assert_eq!(
        list(&home.join(".mcbtodo/vault"))["items"],
        original["items"]
    );
    assert_eq!(list(&root), original);
}
