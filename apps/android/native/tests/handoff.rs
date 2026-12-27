use mcbtodo_application::workspace::Workspace;
use mcbtodo_domain::Id;
use mcbtodo_mobile::{dispatch, handoff};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path};

fn run(home: &Path, data: Value) -> Value {
    serde_json::from_str(&handoff::dispatch(home, &data.to_string())).unwrap()
}

fn ok(home: &Path, data: Value) -> Value {
    let result = run(home, data.clone());
    assert_eq!(result["ok"], true, "{data} => {result}");
    result
}

fn mobile(root: &Path, data: Value) -> Value {
    let out: Value = serde_json::from_str(&dispatch(root, &data.to_string())).unwrap();
    assert_eq!(out["ok"], true, "{data} => {out}");
    out
}
fn add(before: &Value, title: &str) -> Value {
    json!({"op":"add","title":title,"cursor":before["cursor"],"request_id":Id::new_v4()})
}
fn prepare() -> Value {
    json!({"op":"prepare","pending":null})
}
fn import() -> Value {
    json!({"op":"import","pending":null})
}
fn confirm(view: &Value) -> Value {
    json!({"op":"confirm","pending":null,"token":view["token"]})
}
fn list(root: &Path) -> Value {
    mobile(root, json!({"op":"list"}))
}

#[test]
fn fresh_requires_no_history_or_stranded_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    assert_eq!(ok(h, prepare())["status"], "fresh");
    for data in [
        json!({"op":"prepare"}),
        json!({"op":"prepare","pending":null,"has_history":true}),
        json!({"op":"prepare","pending":"unreadable"}),
        json!({"op":"prepare","pending":false}),
    ] {
        assert_eq!(run(h, data)["ok"], false);
    }
    for name in [
        "workspace.preview",
        "workspace.selected",
        "workspace.copy-orphan",
        "workspace",
        "workspace.in.tar",
    ] {
        fs::write(h.join(name), b"damaged").unwrap();
        assert_eq!(run(h, prepare())["ok"], false, "{name}");
        fs::remove_file(h.join(name)).unwrap();
    }
    let root = h.join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(h.join("workspace.copy-orphan")).unwrap();
    let reply: Value = serde_json::from_str(&dispatch(&root, r#"{"op":"list"}"#)).unwrap();
    assert_eq!(reply["ok"], false);
    fs::remove_dir(&root).unwrap();
    fs::remove_dir(h.join("workspace.copy-orphan")).unwrap();
    symlink(h.join("missing"), h.join("workspace")).unwrap();
    assert_eq!(run(h, prepare())["ok"], false);
    assert!(!h.join(".mcbtodo/vault").exists());
}

#[test]
fn pending_is_a_read_only_exact_lookup_in_the_original_epoch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    let before = list(&root);
    let mut change = add(&before, "不要重发");
    let check = |change: &Value| json!({"op":"pending","change":change.to_string()});
    assert_eq!(mobile(&root, check(&change))["receipt"], false);
    assert_eq!(list(&root), before);
    let after = mobile(&root, change.clone());
    assert_eq!(mobile(&root, check(&change))["receipt"], true);
    change["title"] = json!("同号不同内容");
    let answer: Value =
        serde_json::from_str(&dispatch(&root, &check(&change).to_string())).unwrap();
    assert_eq!(answer["ok"], false);
    assert_eq!(list(&root), after);
}

#[test]
fn native_confirmation_binds_source_journal_and_staged_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let root = h.join("workspace");
    let change = add(&list(&root), "已经写入");
    let before = mobile(&root, change.clone());
    let mut req = json!({"op":"prepare","pending":change.to_string(),"has_history":true});
    let view = ok(h, req.clone());
    assert_eq!(view["receipt"]["matched"], change["request_id"]);
    assert_eq!(view["pending"], change.to_string());
    assert_eq!(view["status"], "review");
    assert_eq!(ok(h, req.clone()), view);
    assert_eq!(run(h, confirm(&view))["ok"], false);
    assert_eq!(run(h, import())["ok"], false);
    req["op"] = json!("confirm");
    req["token"] = json!(Id::new_v4());
    assert_eq!(run(h, req.clone())["ok"], false);
    req["token"] = view["token"].clone();
    let addition = mobile(&root, add(&before, "核对后增加"));
    assert_eq!(run(h, req)["ok"], false);
    assert!(!h.join(".mcbtodo/vault").exists());
    assert_eq!(list(&root), addition);
    let refreshed = ok(h, json!({"op":"prepare","pending":change.to_string()}));
    assert_ne!(refreshed["token"], view["token"]);
    assert_eq!(refreshed["count"], 2);
    assert_eq!(refreshed["pending"], change.to_string());
    assert_eq!(refreshed["receipt"]["matched"], change["request_id"]);
}

#[test]
fn preview_exports_selected_copy_switch_history_and_unresolved_request() {
    let old = tempfile::tempdir().unwrap();
    let root = old.path().join("workspace");
    let original = mobile(&root, add(&list(&root), "原工作区"));
    mobile(&root, json!({"op":"export","cursor":original["cursor"]}));
    fs::rename(
        root.with_added_extension("out.tar"),
        root.with_added_extension("in.tar"),
    )
    .unwrap();
    let preview = mobile(&root, json!({"op":"restore","cursor":original["cursor"]}));
    mobile(&root, json!({"op":"activate","token":preview["token"]}));
    let selected = mobile(&root, add(&list(&root), "仅在已选副本"));
    let missing = add(&selected, "仍未核对");
    let pending = serde_json::to_string_pretty(&missing).unwrap();
    let export = mobile(
        &root,
        json!({"op":"export_preview","pending":pending,"retired":"原先已核对","acknowledged":Id::new_v4()}),
    );
    let new = tempfile::tempdir().unwrap();
    let h = new.path();
    let input = h.join("workspace.in.tar");
    fs::copy(root.with_added_extension("out.tar"), &input).unwrap();
    let view = ok(h, import());
    assert_eq!(view["count"], 2);
    assert_eq!(view["selection"]["current"]["Copy"], preview["token"]);
    assert_eq!(view["selection"]["history"], json!(["Initial"]));
    assert_eq!(view["pending"], pending);
    assert_eq!(view["receipt"]["missing"], missing["request_id"]);
    assert_eq!(view["sha256"], export["sha256"]);
    assert!(view["message"].as_str().unwrap().contains(&pending));
    fs::remove_file(&input).unwrap();
    assert_eq!(ok(h, prepare()), view);
    assert_eq!(run(h, import())["ok"], false);
    assert_eq!(ok(h, confirm(&view))["status"], "ready");
    let vault = h.join(".mcbtodo/vault");
    let board = list(&vault);
    assert_eq!(board["items"], selected["items"]);
    assert_eq!(list(&root), selected);
    assert_eq!(ok(h, json!({"op":"review"}))["pending"], pending);
    let filename = h.join(".mcbtodo/android-handoff/android-handoff.json");
    assert!(fs::read_to_string(filename).unwrap().contains("原先已核对"));
    assert_eq!(run(h, import())["ok"], false);
    assert_eq!(list(&vault), board);
}

#[test]
fn lab_import_can_resume_after_process_death_cancel_or_finish_without_overwrite() {
    let lab = tempfile::tempdir().unwrap();
    let old = lab.path();
    ok(old, prepare());
    let root = old.join(".mcbtodo/vault");
    let original = mobile(&root, add(&list(&root), "实验包"));
    ok(old, json!({"op":"export_lab"}));
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let copy = || fs::copy(old.join("workspace.out.tar"), h.join("workspace.in.tar")).unwrap();
    copy();
    let view = ok(h, prepare());
    assert_eq!(view["imported"], true);
    assert_eq!(
        ok(h, json!({"op":"cancel","token":view["token"]}))["status"],
        "fresh"
    );
    assert_eq!(ok(h, prepare())["status"], "fresh");
    copy();
    let new = ok(h, import());
    assert_eq!(run(h, confirm(&view))["ok"], false);
    // Simulate interruption after persisting approval but before rename.
    let f = h.join(".mcbtodo/android-handoff/android-handoff.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&f).unwrap()).unwrap();
    record["approved"] = json!(true);
    fs::write(&f, record.to_string()).unwrap();
    assert_eq!(ok(h, prepare())["status"], "ready");
    let dest = h.join(".mcbtodo/vault");
    assert_eq!(list(&dest)["items"], original["items"]);
    let owner = Workspace::open(&dest).unwrap();
    assert_eq!(ok(h, confirm(&new))["status"], "ready");
    assert_eq!(ok(h, prepare())["status"], "ready");
    assert_eq!(
        run(h, json!({"op":"cancel","token":new["token"]}))["ok"],
        false
    );
    drop(owner);
    let after = mobile(&dest, add(&list(&dest), "切换后"));
    assert_eq!(run(h, import())["ok"], false);
    assert_eq!(ok(h, prepare())["status"], "ready");
    assert_eq!(list(&dest), after);
    assert_eq!(list(&root), original);
}

#[test]
fn damaged_or_swapped_bundle_does_not_publish_or_replay() {
    let source = tempfile::tempdir().unwrap();
    let root = source.path().join("workspace");
    let change = add(&list(&root), "sent");
    let written = mobile(&root, change.clone());
    let mut forged = change.clone();
    forged["title"] = json!("different");
    for pending in [forged.to_string(), "broken request".to_owned()] {
        mobile(
            &root,
            json!({"op":"export_preview","pending":pending,"retired":null,"acknowledged":null}),
        );
        let scratch = tempfile::tempdir().unwrap();
        let h = scratch.path();
        let mut bytes = fs::read(root.with_added_extension("out.tar")).unwrap();
        let path = h.join("workspace.in.tar");
        let pos = bytes
            .windows(7)
            .position(|window| window == b"pending")
            .unwrap();
        bytes[pos] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert_eq!(run(h, import())["ok"], false);
        assert!(!h.join(".mcbtodo/vault").exists());
        fs::copy(root.with_added_extension("out.tar"), &path).unwrap();
        let view = ok(h, import());
        assert_eq!(view["receipt"], "unverified");
        assert_eq!(view["pending"], pending);
        let stage = h.join(".mcbtodo/android-handoff/candidate");
        mobile(&stage, add(&list(&stage), "changed after review"));
        assert_eq!(run(h, confirm(&view))["ok"], false);
        assert!(!h.join(".mcbtodo/vault").exists());
        assert_eq!(list(&root), written);
    }
    // Ordinary archives do not include pending decisions. Do not guess.
    mobile(&root, json!({"op":"export","cursor":written["cursor"]}));
    let dest = tempfile::tempdir().unwrap();
    fs::copy(
        root.with_added_extension("out.tar"),
        dest.path().join("workspace.in.tar"),
    )
    .unwrap();
    assert_eq!(run(dest.path(), import())["ok"], false);
}

#[test]
fn no_publication_over_an_existing_destination_or_damaged_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let root = h.join("workspace");
    let old = mobile(&root, add(&list(&root), "旧库"));
    let selected = root.with_added_extension("selected");
    let nil = Id::nil();
    fs::write(
        &selected,
        json!({"current":"Initial","history":[],"activated":nil}).to_string(),
    )
    .unwrap();
    assert_eq!(run(h, prepare())["ok"], false);
    fs::remove_file(selected).unwrap();
    let review = ok(h, prepare());
    let dst = h.join(".mcbtodo/vault");
    let other = mobile(&dst, add(&list(&dst), "正式库"));
    assert_eq!(run(h, confirm(&review))["ok"], false);
    assert_eq!(run(h, prepare())["ok"], false);
    assert_eq!(list(&dst), other);
    assert_eq!(list(&root), old);
}

#[test]
#[ignore = "run only inside the isolated 8 MiB tmpfs described in the Android README"]
fn no_space_during_review_leaves_the_original_retryable() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let space = rustix::fs::statvfs(h).unwrap();
    assert_eq!(space.f_blocks * space.f_frsize, 8 * 1024 * 1024);
    let root = h.join("workspace");
    let change = add(&list(&root), "故障恢复");
    let original = mobile(&root, change.clone());
    let req = json!({"op":"prepare","pending":change.to_string()});
    let filler = tempfile::NamedTempFile::new_in(h).unwrap();
    let error = filler
        .as_file()
        .write_all(&vec![0; 8 * 1024 * 1024])
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
    assert_eq!(run(h, req.clone())["ok"], false);
    assert!(!h.join(".mcbtodo/vault").exists());
    drop(filler);
    let view = ok(h, req);
    assert_eq!(view["receipt"]["matched"], change["request_id"]);
    let mut request = confirm(&view);
    request["pending"] = json!(change.to_string());
    let filler = tempfile::NamedTempFile::new_in(h).unwrap();
    let error = filler
        .as_file()
        .write_all(&vec![0; 8 * 1024 * 1024])
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
    assert_eq!(run(h, request.clone())["ok"], false);
    assert!(!h.join(".mcbtodo/vault").exists());
    drop(filler);
    assert_eq!(ok(h, request)["status"], "ready");
    assert_eq!(list(&root), original);
}

#[test]
fn oversized_journal_is_never_published_as_an_unreadable_review() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let root = h.join("workspace");
    let old = list(&root);
    let pending = "x".repeat(8 * 1024 * 1024);
    assert_eq!(
        run(h, json!({"op":"prepare","pending":pending}))["ok"],
        false
    );
    assert!(!h.join(".mcbtodo/android-handoff").exists());
    assert_eq!(list(&root), old);
    assert_eq!(ok(h, prepare())["status"], "review");
}

#[test]
fn handoff_rejects_unknown_fields_without_echoing_input() {
    let home = tempfile::tempdir().unwrap();
    let rejected = run(home.path(), json!({"op":"review","token":"private"}));
    assert_eq!(
        rejected,
        json!({"ok":false,"code":"invalid_request","stage":"request"})
    );
    let unavailable = run(home.path(), json!({"op":"review"}));
    assert_eq!(
        unavailable,
        json!({"ok":false,"code":"migration_failed","stage":"migration"})
    );
}

#[test]
fn missing_gpui_root_with_device_history_never_offers_a_new_install() {
    use mcbtodo_platform::WorkspacePaths;

    for (name, data) in [
        ("desktop-daily-original", "private request\n"),
        ("desktop-daily-original", ""),
        ("workspace.json", "unreadable selection"),
    ] {
        let files = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(files.path().to_owned());
        paths.prepare_state().unwrap();
        let state = paths.state_dir().join(name);
        paths.write_state_file(&state, data.as_bytes()).unwrap();
        for operation in [prepare(), import()] {
            assert_eq!(
                run(files.path(), operation),
                json!({"ok":false,"code":"workspace_changed","stage":"setup"})
            );
        }
        assert_eq!(fs::read(&state).unwrap(), data.as_bytes());
        assert!(!paths.vault_root().exists());
        assert!(!paths.data_dir().join("android-handoff").exists());
    }
}

#[test]
fn keep_the_review_if_an_earlier_workspace_surfaces_before_confirmation() {
    use mcbtodo_platform::WorkspacePaths;

    let files = tempfile::tempdir().unwrap();
    let home = files.path();
    let paths = WorkspacePaths::from_home(home.to_owned());
    let original = home.join("workspace");
    let before = mobile(&original, add(&list(&original), "保留记录"));
    let review = ok(home, prepare());
    let journal = paths.state_dir().join("desktop-daily-original");
    paths.write_state_file(&journal, b"unconfirmed\n").unwrap();
    assert_eq!(
        run(home, confirm(&review)),
        json!({"ok":false,"code":"workspace_changed","stage":"setup"})
    );
    assert!(!paths.vault_root().exists());
    assert_eq!(ok(home, json!({"op":"review"})), review);
    assert_eq!(list(&original), before);
    assert_eq!(fs::read(journal).unwrap(), b"unconfirmed\n");
}
