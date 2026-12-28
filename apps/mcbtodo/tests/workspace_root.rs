//! Real mcbtodo processes, real SQLite files. No daemon or in-process test hooks.
#![cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]

use anyhow::Result;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::{Command, Output, Stdio},
};

#[path = "workspace_root/transfer.rs"]
mod transfer;
#[path = "workspace_root/upgrade.rs"]
mod upgrade;

fn mcb(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mcbtodo"));
    cmd.current_dir(home)
        .env("HOME", home)
        .env_remove("MCB_SESSION")
        .env("XDG_CONFIG_HOME", home.join("config"));
    cmd
}

fn invoke(home: &Path, args: &[&str], input: &[u8], stdout: impl Into<Stdio>) -> Result<Output> {
    let mut child = mcb(home)
        .args(["--vault", "data", "workspace"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(input)?;
    Ok(child.wait_with_output()?)
}

fn output(home: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let out = invoke(home, args, input, Stdio::piped())?;
    assert!(out.status.success(), "{args:?}: {out:?}");
    Ok(out.stdout)
}

fn reject(home: &Path, args: &[&str], input: &[u8]) -> Result<()> {
    let out = invoke(home, args, input, Stdio::piped())?;
    assert!(
        !out.status.success() && out.stdout.is_empty(),
        "{args:?}: {out:?}"
    );
    assert!(!out.stderr.is_empty());
    Ok(())
}

fn read(home: &Path, args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_slice(&output(home, args, &[])?)?)
}

fn id(result: &Value) -> &str {
    result["created"][0].as_str().expect("creation receipt")
}

#[test]
fn scoped_apply_preserves_daily_attribution_and_replays_a_disconnected_undo() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    read(home, &["init", "Research"])?;
    let project = read(home, &["scope", "Project"])?;
    let scope = id(&project);
    let daily = |args: &[&str]| -> Result<Value> {
        let out = mcb(home)
            .args(["--vault", "data", "--scope", scope])
            .args(args)
            .output()?;
        assert!(out.status.success(), "{args:?}: {out:?}");
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let direct = daily(&["add", "Direct", "--json"])?;
    let prepared = daily(&["add", "Prepared", "--prepare"])?;
    let apply = ["--scope", scope, "apply"];
    let body = serde_json::to_vec(&prepared)?;
    let saved: Value = serde_json::from_slice(&output(home, &apply, &body)?)?;
    assert_eq!(saved["actor"]["scope"], scope);
    assert_eq!(saved["actor"], direct["actor"]);
    let key = prepared["request_id"].as_str().unwrap();
    assert_eq!(read(home, &["--scope", scope, "receipt", key])?, saved);
    let root = saved["cursor"]["root"].as_str().unwrap();
    reject(home, &["--scope", root, "receipt", key], b"")?;
    assert_eq!(read(home, &["receipt", key])?, saved); // Root-wide audit.
    reject(home, &["apply"], &body)?;

    let commit = saved["commit"].as_str().unwrap();
    reject(home, &["undo", commit], b"")?;
    let undo = daily(&["undo", commit, "--prepare"])?;
    let undo_key = undo["request_id"].as_str().unwrap();
    let undo_body = serde_json::to_vec(&undo)?;
    let (reader, writer) = io::pipe()?;
    drop(reader);
    let out = invoke(home, &apply, &undo_body, writer)?;
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr)?;
    assert!(error.contains(undo_key) && error.contains(scope), "{error}");
    let undone = read(home, &["--scope", scope, "receipt", undo_key])?;
    assert_eq!(undone["actor"], direct["actor"]);
    let mut changed = undo;
    changed["actions"][0]["commit"] = direct["commit"].clone();
    reject(home, &apply, &serde_json::to_vec(&changed)?)?;
    assert_eq!(
        serde_json::from_slice::<Value>(&output(home, &apply, &undo_body)?)?,
        undone
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output(home, &apply, &body)?)?,
        saved
    );
    let snapshot = read(home, &["show"])?;
    assert_eq!(snapshot["cursor"], undone["cursor"]);
    assert_eq!(snapshot["items"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["items"][0]["id"], id(&direct));
    Ok(())
}

#[test]
fn explicit_scope_allows_work_commands_but_no_root_administration() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let initial = read(home, &["init", "Research"])?;
    let root = initial["root"].as_str().unwrap();
    let project = read(home, &["scope", "Project"])?;
    let scope = id(&project);
    let structural = output(home, &["scope", "Another", "--prepare"], b"")?;
    reject(home, &["--scope", scope, "apply"], &structural)?;
    reject(home, &["--scope", scope, "scope", "Another"], b"")?;
    reject(home, &["--scope", scope, "show"], b"")?;
    let misplaced = [
        "--scope",
        scope,
        "add",
        "Wrong",
        "--home",
        root,
        "--prepare",
    ];
    reject(home, &misplaced, b"")?;
    let out = mcb(home)
        .args([
            "--vault",
            "data",
            "--scope",
            scope,
            "add",
            "Wrong",
            "--to",
            root,
            "--prepare",
        ])
        .output()?;
    assert!(!out.status.success() && out.stdout.is_empty());
    assert_eq!(read(home, &["--scope", scope, "head"])?, project["cursor"]);

    // A root-wide structural receipt must not turn the same JSON into a
    // valid work request, even when the selected scope is the root itself.
    let created = output(home, &["apply"], &structural)?;
    reject(home, &["--scope", root, "apply"], &structural)?;
    assert_eq!(output(home, &["apply"], &structural)?, created);

    let placed = output(
        home,
        &["add", "From root", "--home", scope, "--prepare"],
        b"",
    )?;
    output(home, &["apply"], &placed)?;
    reject(home, &["--scope", root, "apply"], &placed)?;

    let saved = read(home, &["--scope", scope, "add", "Scoped"])?;
    assert_eq!(saved["actor"]["scope"], scope);
    let done = read(home, &["--scope", scope, "done", id(&saved)])?;
    assert_eq!(done["completed"], saved["created"]);
    let commit = done["commit"].as_str().unwrap();
    reject(home, &["--scope", root, "undo", commit], b"")?;
    let undone = read(home, &["--scope", scope, "undo", commit])?;
    assert_eq!(undone["reopened"], saved["created"]);
    Ok(())
}

#[test]
fn closed_reply_pipe_retry_restart_and_undo() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let initial = read(root, &["init", "Research"])?;
    assert_eq!(initial["seq"], 0);
    assert_eq!(read(root, &["head"])?, initial);
    assert!(root.join("data/.mcb/workspace.sqlite3").is_file());
    let a = read(root, &["add", "A"])?;
    let b = read(root, &["add", "B", "--requires", id(&a)])?;
    let c = read(root, &["add", "C", "--requires", id(&b)])?;
    let before = read(root, &["head"])?;
    reject(root, &["done", id(&b)], b"")?;
    reject(
        root,
        &["done", "--stdin"],
        format!("{}\nbad\n", id(&a)).as_bytes(),
    )?;
    let input = format!("{}\r\n\n{}\n", id(&b), id(&a));
    let body = output(root, &["done", "--stdin", "--prepare"], input.as_bytes())?;
    let mut request: Value = serde_json::from_slice(&body)?;
    assert_eq!(request["base"], before);
    assert_eq!(read(root, &["head"])?, before);

    // Set up a real broken pipe before spawning the writer. The commit must be
    // durable even when the caller cannot receive a single byte of its reply.
    let (reader, writer) = io::pipe()?;
    drop(reader);
    let out = invoke(root, &["apply"], &body, writer)?;
    assert!(!out.status.success(), "{out:?}");
    let key = request["request_id"].as_str().unwrap();
    let error = String::from_utf8(out.stderr)?;
    assert!(error.contains("accepted") && error.contains(key), "{error}");

    let saved = read(root, &["receipt", key])?;
    assert_eq!(saved["completed"], json!([id(&a), id(&b)]));
    assert_eq!(saved["unlocked"], json!([id(&c)]));
    assert_eq!(saved["cursor"]["seq"], 4);
    let after = read(root, &["show"])?;
    assert_eq!(after["cursor"], saved["cursor"]);
    assert_eq!(after["events"], saved["events"]);
    assert_eq!(after["events"].as_array().unwrap().len(), 2);
    assert_eq!(after["events"][0]["item"], id(&a));
    assert_eq!(after["events"][1]["item"], id(&b));
    assert_eq!(after["events"][0]["seq"], 4);
    assert_eq!(after["events"][1]["seq"], 4);
    assert_ne!(after["events"][0]["id"], after["events"][1]["id"]);
    let retry =
        || -> Result<Value> { Ok(serde_json::from_slice(&output(root, &["apply"], &body)?)?) };
    assert_eq!(retry()?, saved);
    request["actions"][0]["items"] = json!([id(&a)]);
    reject(root, &["apply"], &serde_json::to_vec(&request)?)?;
    request["request_id"] = json!(uuid::Uuid::new_v4());
    reject(root, &["apply"], &serde_json::to_vec(&request)?)?;
    assert_eq!(read(root, &["show"])?, after);

    let undone = read(root, &["undo", saved["commit"].as_str().unwrap()])?;
    assert_eq!(undone["cursor"]["seq"], 5);
    assert_eq!(undone["reopened"].as_array().unwrap().len(), 2);
    assert_eq!(retry()?, saved);
    let now = read(root, &["show"])?;
    assert_eq!(now["cursor"], undone["cursor"]);
    assert_eq!(now["events"].as_array().unwrap().len(), 4);
    assert_eq!(now["events"][0], after["events"][0]);
    assert_eq!(now["events"][1], after["events"][1]);
    assert!(
        now["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["status"] == "todo")
    );
    Ok(())
}

#[test]
fn project_dates_survive_restart_without_reserving_time() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let initial = read(home, &["init", "Research"])?;
    let root = initial["root"].as_str().unwrap();
    for args in [
        &["scope", "Missing project", "--due", "2027-03-01"][..],
        &["scope", "Partial", "--project", "--from", "2026-11-20"],
        &[
            "scope",
            "Reversed",
            "--project",
            "--from",
            "2027-03-01",
            "--through",
            "2026-11-20",
        ],
        &["project", root, "--due", "2027-03-01"],
    ] {
        reject(home, args, b"")?;
    }
    assert_eq!(read(home, &["head"])?, initial);

    let created = read(
        home,
        &[
            "scope",
            "Rust OS",
            "--project",
            "--from",
            "2026-11-20",
            "--through",
            "2027-03-01",
            "--due",
            "2027-03-01",
        ],
    )?;
    let project = id(&created);
    let on = |date: &str| read(home, &["scopes", "--on", date]);
    assert_eq!(on("2026-11-19")?, json!([]));
    assert_eq!(on("2027-03-02")?, json!([]));
    let start = on("2026-11-20")?;
    assert_eq!(start.as_array().unwrap().len(), 1);
    assert_eq!(start[0]["id"], project);
    assert_eq!(
        start[0]["project"],
        json!({
            "active":{"start":"2026-11-20", "through":"2027-03-01"}, "due":"2027-03-01"
        })
    );
    assert_eq!(on("2027-01-01")?, start);
    assert_eq!(on("2027-03-01")?, start);
    assert_eq!(read(home, &["show"])?["items"], json!([]));

    let change = ["project", project, "--due", "2027-03-15"];
    let updated = read(home, &change)?;
    assert_eq!(read(home, &change)?["cursor"], updated["cursor"]);
    assert_eq!(on("2027-03-01")?[0]["rev"], 2);
    assert_eq!(on("2027-03-02")?, json!([]));
    assert_eq!(on("2027-03-15")?[0]["id"], project);
    read(home, &["project", project, "--clear-active"])?;
    assert_eq!(on("2027-03-01")?, json!([]));
    assert_eq!(on("2027-03-15")?[0]["project"]["active"], Value::Null);
    read(
        home,
        &[
            "project",
            project,
            "--clear-due",
            "--from",
            "2028-02-29",
            "--through",
            "2028-02-29",
        ],
    )?;
    assert_eq!(on("2027-03-15")?, json!([]));
    assert_eq!(on("2028-02-29")?[0]["id"], project);

    let db = rusqlite::Connection::open(home.join("data/.mcb/workspace.sqlite3"))?;
    assert!(
        db.execute("UPDATE scopes SET active_start=NULL WHERE project=1", [])
            .is_err()
    );
    assert!(
        db.execute("UPDATE scopes SET due='2026-12-31' WHERE project=0", [])
            .is_err()
    );
    db.execute(
        "UPDATE scopes SET active_through='2028-03-01' WHERE project=1",
        [],
    )?;
    drop(db);
    reject(home, &["scopes"], b"")?;
    Ok(())
}

#[test]
fn one_shared_document_two_scopes_and_one_unassociated_item() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    read(root, &["init", "Research"])?;
    let project = read(root, &["scope", "Meros", "--project"])?;
    let track = read(root, &["scope", "Review", "--home", id(&project)])?;
    reject(root, &["move", id(&project), id(&track)], &[])?;
    let a = read(root, &["add", "test", "--home", id(&project)])?;
    let b = read(root, &["add", "write", "--home", id(&project)])?;
    let c = read(root, &["add", "publish"])?;
    read(root, &["collect", id(&track), id(&a)])?;
    read(root, &["move", id(&c), id(&track)])?;

    let note = "# 正文\r\n\r\n- [x] 不影响完成状态\r\n".as_bytes();
    let res = serde_json::from_slice(&output(
        root,
        &["resource", "put", "--home", id(&project)],
        note,
    )?)?;
    let resource = id(&res);
    read(root, &["link", id(&project), resource])?;
    read(root, &["link", id(&a), resource])?;
    read(root, &["link", id(&b), resource])?;
    let snapshot = read(root, &["show"])?;
    let items = snapshot["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|row| row["status"] == "todo"));
    assert_eq!(
        items.iter().find(|row| row["id"] == id(&a)).unwrap()["home"],
        id(&project)
    );
    assert_eq!(
        items.iter().find(|row| row["id"] == id(&c)).unwrap()["home"],
        id(&track)
    );
    let relations = snapshot["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 3);
    assert!(
        relations
            .iter()
            .all(|r| r["target"] == resource && r["kind"] == "describes")
    );
    assert!(relations.iter().any(|r| r["source"] == id(&project)));
    assert_eq!(
        snapshot["members"],
        json!([{"scope": id(&track), "item": id(&a)}])
    );
    assert_eq!(snapshot["resources"].as_array().unwrap().len(), 1);
    let revision = snapshot["resources"][0]["revision"].as_str().unwrap();
    let body = b"# Revised\n";
    let update = ["resource", "put", "--id", resource, "--revision", revision];
    reject(root, &update[..4], body)?;
    output(root, &update, body)?;
    reject(root, &update, b"# Stale\n")?;
    assert_eq!(output(root, &["resource", "read", resource], &[])?, body);
    assert_eq!(
        output(
            root,
            &["resource", "read", resource, "--revision", revision],
            &[]
        )?,
        note
    );
    read(root, &["remove", id(&track), id(&a)])?;
    let now = read(root, &["show"])?;
    assert_eq!(now["members"], json!([]));
    assert_eq!(now["items"], snapshot["items"]);
    assert_eq!(now["relations"], snapshot["relations"]);
    assert_ne!(now["resources"][0]["revision"], revision);
    assert_eq!(now["resources"][0]["home"], id(&project));
    Ok(())
}

#[test]
fn explicit_isolated_root_and_strict_request() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let default = mcb(root).args(["workspace", "init", "Default"]).output()?;
    assert!(default.status.success(), "{default:?}");
    assert!(
        !mcb(root)
            .args(["workspace", "init", "Other"])
            .output()?
            .status
            .success()
    );
    fs::create_dir(root.join("data"))?;
    let legacy = root.join("data/.mcbtodo-vault.json");
    fs::write(&legacy, b"legacy")?;
    reject(root, &["init", "Bad"], b"")?;
    assert_eq!(fs::read(&legacy)?, b"legacy");
    assert!(!root.join("data/.mcb").exists());
    fs::remove_file(legacy)?;
    let stage = root.join("data/.mcb-init");
    fs::create_dir(&stage)?;
    reject(root, &["head"], &[])?;
    let interrupted = mcb(root).args(["--vault", "data", "validate"]).output()?;
    assert!(!interrupted.status.success());
    assert!(String::from_utf8(interrupted.stderr)?.contains("workspace"));
    fs::remove_dir(stage)?;
    let initial = read(root, &["init", "Notes"])?;
    let other = mcb(root).args(["--vault", "data", "validate"]).output()?;
    assert!(!other.status.success());
    assert!(String::from_utf8(other.stderr)?.contains("workspace"));
    let mut request = read(root, &["--prepare", "add", "A"])?;
    request["actions"][0]["unexpected"] = json!(true);
    reject(root, &["apply"], &serde_json::to_vec(&request)?)?;
    assert_eq!(read(root, &["head"])?, initial);
    Ok(())
}

#[test]
fn reviewed_setup_is_atomic_and_noop_retries_retain_their_decision() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let base = read(root, &["init", "Research"])?;
    let (scope, a, b) = (
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
    );
    let actions = json!([
        {"op": "scope", "id": scope, "home": base["root"], "name": "Tests"},
        {"op": "add", "id": a, "home": scope, "title": "A"},
        {"op": "add", "id": b, "home": scope, "title": "B", "requires": [a]},
        {"op": "collect", "scope": scope, "item": scope}
    ]);
    let setup = json!({"request_id": uuid::Uuid::new_v4(), "base": base, "actions": actions});
    let mut broken = setup.clone();
    broken["request_id"] = json!(uuid::Uuid::new_v4());
    broken["actions"][3]["item"] = json!(uuid::Uuid::new_v4());
    reject(root, &["apply"], &serde_json::to_vec(&broken)?)?;
    let empty = read(root, &["show"])?;
    assert_eq!(empty["cursor"], base);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["scopes"].as_array().unwrap().len(), 1);

    let body = serde_json::to_vec(&setup)?;
    let saved: Value = serde_json::from_slice(&output(root, &["apply"], &body)?)?;
    assert_eq!(saved["cursor"]["seq"], 1);
    let collection = read(root, &["show"])?;
    assert_eq!(
        collection["members"],
        json!([{"scope": scope, "item": scope}])
    );
    let done = read(root, &["done", &a.to_string(), &b.to_string()])?;
    assert_eq!(done["cursor"]["seq"], 2);
    assert_eq!(done["completed"], json!([a, b]));
    let key = done["commit"].as_str().unwrap();
    let noop = output(root, &["done", "--prepare", &a.to_string()], &[])?;
    let first: Value = serde_json::from_slice(&output(root, &["apply"], &noop)?)?;
    assert_eq!(first["cursor"], done["cursor"]);
    assert_eq!(first["commit"], Value::Null);
    let undo = read(root, &["undo", key])?;
    let retry: Value = serde_json::from_slice(&output(root, &["apply"], &noop)?)?;
    assert_eq!(retry, first);
    assert_eq!(read(root, &["head"])?, undo["cursor"]);
    Ok(())
}

#[test]
fn default_root_daily_round_trip_and_cursor_replay() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let invoke = |args: &[&str], body: &str| -> Result<Output> {
        let mut child = mcb(home)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(body.as_bytes())?;
        Ok(child.wait_with_output()?)
    };
    let json = |args: &[&str], body: &str| -> Result<Value> {
        let out = invoke(args, body)?;
        assert!(out.status.success(), "{args:?}: {out:?}");
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let run = |args: &[&str]| json(args, "");
    let initial = run(&["workspace", "init", "Daily"])?;
    for args in [&["tui"][..], &["mcp", "serve"]] {
        let result = invoke(args, "")?;
        assert!(
            !result.status.success()
                && String::from_utf8(result.stderr)?.contains("workspace daemon not running")
        );
    }
    let result = invoke(&["vault", "capture-inbox", "--title", "not Markdown"], "")?;
    assert!(
        !result.status.success() && String::from_utf8(result.stderr)?.contains("SQLite workspace")
    );
    let a = run(&["add", "写稿", "--json"])?;
    let b = run(&["add", "审阅", "--after", "写稿", "--json"])?;
    let c = run(&["add", "发布", "--after", id(&b), "--json"])?;
    let inbox = run(&["inbox", "反馈", "--json"])?;
    assert_eq!(
        run(&["inbox", "--json"])?["rows"][0]["item"]["id"],
        id(&inbox)
    );
    run(&["inbox", "file", "反馈", "--json"])?;
    assert_eq!(run(&["inbox", "--json"])?["rows"], json!([]));
    run(&["edit", "反馈", "跟进", "--json"])?;
    let due = run(&["due", "写稿", "2026-12-18", "--json"])?;
    let stale = invoke(
        &[
            "edit",
            "写稿",
            "Changed",
            "--revision",
            a["cursor"]["digest"].as_str().unwrap(),
        ],
        "",
    )?;
    assert!(!stale.status.success());
    assert_eq!(run(&["workspace", "head"])?, due["cursor"]);
    run(&["schedule", "写稿", "2026-12-18T09:00", "10:00", "--json"])?;
    run(&[
        "move",
        "写稿",
        "2026-12-18T11:00",
        "12:00",
        "--from",
        "2026-12-18T09:00",
        "--json",
    ])?;
    assert!(
        !invoke(&["unschedule", "写稿", "--from", "2026-12-18T09:00"], "")?
            .status
            .success()
    );
    let today = run(&["today", "--date", "2026-12-18", "--json"])?;
    assert_eq!(today["rows"][0]["item"]["id"], id(&a));
    let calendar = run(&[
        "calendar",
        "--date",
        "2026-12-18",
        "--through",
        "2026-12-19",
        "--json",
    ])?;
    assert_eq!(today["cursor"], calendar["cursor"]);
    assert_eq!(calendar["rows"][0]["item"]["id"], id(&a));
    let board = String::from_utf8(invoke(&["workbench", "--date", "2026-12-18"], "")?.stdout)?;
    assert!(
        board.contains("Pending  3") && board.contains("Ready  2") && board.contains("Timeline  1"),
        "{board}"
    );
    let review = run(&["review", "--date", "2026-12-19", "--json"])?;
    assert!(
        review["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["item"]["id"] == id(&a) && r["overdue"] == true)
    );
    run(&["unschedule", "写稿", "--json"])?;
    run(&["undepend", "审阅", "写稿", "--json"])?;
    assert_eq!(invoke(&["why", "审阅", "--ids"], "")?.stdout, b"");
    run(&["depend", "审阅", "写稿", "--json"])?;
    assert_eq!(
        invoke(&["why", "审阅", "--ids"], "")?.stdout,
        format!("{}\n", id(&a)).as_bytes()
    );
    let invalid = format!("{}\n{}\n", id(&a), uuid::Uuid::new_v4());
    let bad = json(&["done", "--stdin", "--prepare"], &invalid)?;
    assert!(
        !invoke(&["workspace", "apply"], &bad.to_string())?
            .status
            .success()
    );
    assert_eq!(run(&["workspace", "head"])?, bad["base"]);
    let targets = format!("审阅\n{}\n", id(&a));
    let show = json(&["show", "--stdin", "--json"], &targets)?;
    assert_eq!(show["rows"][0]["item"]["id"], id(&b));
    assert_eq!(show["rows"][1]["item"]["id"], id(&a));
    let planned = json(&["done", "--stdin", "--prepare"], &targets)?;
    let batch = invoke(&["done", "--stdin", "--json"], &targets)?;
    assert!(!batch.status.success());
    let review: Value = serde_json::from_slice(&batch.stdout)?;
    assert_eq!(review["changes"].as_array().unwrap().len(), 2);
    assert_eq!(review["base"], show["cursor"]);
    let proof = review["proof"].as_str().unwrap();
    assert!(
        !invoke(&["done", "--stdin", "--confirm", proof], "写稿\n")?
            .status
            .success()
    );
    assert_eq!(planned["base"], show["cursor"]);
    assert_eq!(run(&["workspace", "head"])?, show["cursor"]);
    assert!(!invoke(&["next", "--prepare"], "")?.status.success());
    assert!(
        !invoke(&["done", "--stdin"], "写稿\nMissing\n")?
            .status
            .success()
    );
    assert_eq!(run(&["workspace", "head"])?, show["cursor"]);
    let done = json(&["workspace", "apply"], &planned.to_string())?;
    assert_eq!(json(&["workspace", "apply"], &planned.to_string())?, done);
    assert_eq!(done["completed"], json!([id(&a), id(&b)]));
    assert_eq!(done["unlocked"], json!([id(&c)]));
    let commit = done["commit"].as_str().unwrap();
    let preview = run(&["undo", commit, "--preview", "--json"])?;
    assert_eq!(run(&["workspace", "head"])?, done["cursor"]);
    let undo = run(&[
        "undo",
        commit,
        "--confirm",
        preview["proof"].as_str().unwrap(),
        "--json",
    ])?;
    assert_eq!(undo["request_id"], preview["request_id"]);
    assert_eq!(undo["reopened"], json!([id(&b), id(&a)]));
    run(&["done", "写稿", "--json"])?;
    let reopened = run(&["reopen", "写稿", "--json"])?;
    assert_eq!(reopened["reopened"], json!([id(&a)]));
    let view = run(&["workbench", "--date", "2026-12-19", "--json"])?;
    assert_eq!(view["cursor"], reopened["cursor"]);
    let page = json(
        &["workspace", "changes", "--after", "-", "--limit", "2"],
        &initial.to_string(),
    )?;
    assert_eq!(page["base"], initial);
    assert_eq!(page["batches"][0]["cursor"], a["cursor"]);
    assert_eq!(page["batches"][1]["cursor"], b["cursor"]);
    assert_eq!(page["batches"].as_array().unwrap().len(), 2);
    assert_eq!(page["head"], reopened["cursor"]);
    assert_eq!(run(&["workspace", "status"])?["head"], page["head"]);
    assert_eq!(
        run(&["next", "--limit", "1", "--json"])?["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let root = home.join(".mcbtodo/vault");
    assert!(root.join(".mcb/workspace.sqlite3").is_file());
    assert_eq!(fs::read_dir(root)?.count(), 1);
    Ok(())
}

#[test]
fn explicit_root_daily_preview_requires_the_same_cursor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    read(home, &["init", "Work"])?;
    let run = |args: &[&str]| -> Result<Output> {
        Ok(mcb(home)
            .args(["--vault", "data", "--timezone", "Asia/Shanghai"])
            .args(args)
            .output()?)
    };
    let added = run(&["add", "Review", "--ids"])?;
    assert!(added.status.success(), "{added:?}");
    let id = String::from_utf8(added.stdout)?;
    let implicit = run(&[])?;
    assert!(implicit.status.success() && String::from_utf8(implicit.stdout)?.contains("Ready  1"));
    let args = [
        "schedule",
        id.trim(),
        "2026-12-18T23:30",
        "2026-12-19T00:30",
        "--preview",
        "--json",
    ];
    let preview = run(&args)?;
    assert!(preview.status.success(), "{preview:?}");
    let request: Value = serde_json::from_slice(&preview.stdout)?;
    assert_eq!(request["base"], read(home, &["head"])?);
    assert_eq!(request["schedule"]["start"], "2026-12-18T23:30:00+08:00");
    let renamed = run(&["edit", id.trim(), "Review draft"])?;
    assert!(renamed.status.success(), "{renamed:?}");
    let stale = run(&[
        "schedule",
        id.trim(),
        args[2],
        args[3],
        "--confirm",
        request["proof"].as_str().unwrap(),
    ])?;
    assert!(!stale.status.success());
    let fresh = run(&[args[0], args[1], args[2], args[3], "--prepare"])?;
    let applied = output(home, &["apply"], &fresh.stdout)?;
    assert_eq!(output(home, &["apply"], &fresh.stdout)?, applied);
    for day in ["2026-12-18", "2026-12-19"] {
        assert_eq!(
            run(&["today", "--date", day, "--ids"])?.stdout,
            id.as_bytes()
        );
    }
    assert!(run(&["add", "Another"])?.status.success());
    let conflict = ["schedule", "Another", "2026-12-19T00:00", "01:00", "--json"];
    let before = read(home, &["head"])?;
    let review = run(&[&conflict[..], &["--preview"]].concat())?;
    assert!(review.status.success(), "{review:?}");
    assert_eq!(read(home, &["head"])?, before);
    let review: Value = serde_json::from_slice(&review.stdout)?;
    assert!(
        review["conflicts"][0]
            .as_str()
            .unwrap()
            .contains("Review draft")
    );
    let accepted = run(&[
        &conflict[..],
        &["--confirm", review["proof"].as_str().unwrap()],
    ]
    .concat())?;
    assert!(accepted.status.success(), "{accepted:?}");
    let receipt: Value = serde_json::from_slice(&accepted.stdout)?;
    assert!(
        run(&["undo", receipt["commit"].as_str().unwrap()])?
            .status
            .success()
    );
    assert!(
        run(&["schedule", "Another", "2026-12-19T00:05", "01:05"])?
            .status
            .success()
    );
    assert!(
        !run(&["calendar", "--daemon", "--date", "2026-12-19"])?
            .status
            .success()
    );
    // Both the old and new slots overlap Review. The original slot
    // must still match exactly, even when no calendar review is needed.
    let move_from = |from| {
        run(&[
            "move",
            "Another",
            "2026-12-19T00:15",
            "01:15",
            "--from",
            from,
        ])
    };
    assert!(!move_from("2026-12-19T00:00")?.status.success());
    assert_eq!(read(home, &["head"])?["seq"], 7);
    let moved = move_from("2026-12-19T00:05")?;
    assert!(moved.status.success(), "{moved:?}");
    assert_eq!(read(home, &["head"])?["seq"], 8);
    assert!(!home.join(".mcbtodo/vault").exists());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn accepted_connection_without_reply_must_not_fall_back_to_local_apply() -> Result<()> {
    use mcbtodo_domain::workspace::service::Command as Call;
    use std::{
        os::unix::net::UnixListener,
        thread,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let initial = read(home, &["init", "Daily"])?;
    let body = output(home, &["add", "Review", "--prepare"], b"")?;
    let paths = mcbtodo_platform::WorkspacePaths::from_home(home.to_owned());
    let key = mcbtodo_protocol::workspace::secret();
    paths.write_state_file(&paths.socket_path().with_extension("owner"), key.as_bytes())?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let mut child = mcb(home)
        .args(["--vault", "data", "workspace", "apply"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(&body)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let root = home.join("data").canonicalize()?;
    let cursor: mcbtodo_domain::workspace::Cursor = serde_json::from_value(initial.clone())?;
    let mut receive = || -> Result<_> {
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => {
                    child.kill().ok();
                    child.wait()?;
                    return Err(error.into());
                }
            }
        };
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let (caller, command) = mcbtodo_protocol::workspace::read_authorized(
            &mut stream,
            &root,
            (cursor.root, cursor.epoch),
            &key,
        )?;
        Ok((stream, caller, command))
    };
    {
        use mcbtodo_application::workspace::{Resident, Workspace};
        let (mut stream, caller, probe) = receive()?;
        assert!(matches!(probe, Call::Capabilities));
        let mut owner = Resident::new(Workspace::open(&root)?, 1)?;
        let caps = owner.handle_as(caller, probe)?;
        mcbtodo_protocol::workspace::write_result(&mut stream, Ok(caps))?;
    }
    let (stream, _, Call::Apply(request)) = receive()? else {
        panic!("expected exactly one apply after binding the owner")
    };
    drop(listener);
    drop(stream);
    let out = child.wait_with_output()?;
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    let message = String::from_utf8(out.stderr)?;
    assert!(
        message.contains("receipt") && message.contains(&request.request_id.to_string()),
        "{message}"
    );
    // The daemon never applied this request. If the client reissued it locally
    // it would succeed, so the durable cursor would have advanced.
    assert_eq!(read(home, &["head"])?, initial);
    Ok(())
}

#[test]
fn explicit_root_init_cannot_silently_initialize_default_home() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let output = mcb(dir.path()).args(["--vault", "data", "init"]).output()?;
    assert!(!output.status.success());
    assert!(!dir.path().join(".mcbtodo").exists());
    Ok(())
}

#[test]
fn workspace_publication_excludes_a_live_daemon_or_backup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let paths = mcbtodo_platform::WorkspacePaths::from_home(dir.path().to_owned());
    paths.prepare_state()?;
    let file = mcbtodo_platform::private_file::open_private_file(&paths.daemon_lock_path())?;
    file.try_lock()?;
    reject(dir.path(), &["init", "Busy"], b"")?;
    assert!(!dir.path().join("data").exists());
    file.unlock()?;
    read(dir.path(), &["init", "Ready"])?;
    Ok(())
}

#[test]
fn execution_actions_round_trip_through_the_native_cli() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path();
    read(root, &["init", "Records"])?;
    let added = read(root, &["add", "Report"])?;
    let item = id(&added);
    let apply = |action: Value| -> Result<()> {
        let body = serde_json::to_vec(&json!({
            "request_id":mcbtodo_domain::Id::new_v4(),
            "base": read(root,&["head"])?,
            "actions":[action],
        }))?;
        let saved = output(root, &["apply"], &body)?;
        assert_eq!(output(root, &["apply"], &body)?, saved);
        Ok(())
    };
    let run = mcbtodo_domain::Id::new_v4();
    apply(json!({"op":"assign","id":item,"assignment":{
        "executor":{"agent":"Codex"},"reviewer":"me","observers":[{"person":"Pat"}]
    }}))?;
    let at = chrono::Utc::now();
    apply(json!({"op":"run","update":{
        "operation":"start","item":item,"run":run,"executor":{"agent":"Codex"},"at":at
    }}))?;
    apply(json!({"op":"run","update":{
        "operation":"finish","item":item,"run":run,"success":true,"result":"result","at":at
    }}))?;
    apply(json!({"op":"run","update":{
        "operation":"review","item":item,"run":run,"approve":true,"feedback":""
    }}))?;
    let out = mcb(root)
        .args(["--vault", "data", "show", item, "--json"])
        .output()?;
    assert!(out.status.success(), "{out:?}");
    let view: Value = serde_json::from_slice(&out.stdout)?;
    let work = &view["rows"][0]["item"];
    assert_eq!(work["status"], "todo");
    assert_eq!(work["execution"]["runs"][0]["status"], "approved");
    assert_eq!(work["execution"]["runs"][0]["result"], "result");
    assert_eq!(work["execution"]["runs"].as_array().unwrap().len(), 1);
    Ok(())
}

#[test]
fn team_grant_survives_a_roster_handoff_and_failed_replacement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path();
    read(home, &["init", "Lab"])?;
    let team = read(home, &["scope", "Researchers"])?;
    let target = read(home, &["scope", "FERRUM"])?;
    let run = |args: &[&str]| -> Result<Value> {
        let result = mcb(home).args(["--vault", "data"]).args(args).output()?;
        assert!(result.status.success(), "{args:?}: {result:?}");
        Ok(serde_json::from_slice(&result.stdout)?)
    };
    let a = run(&["user", "add", "a"])?;
    let b = run(&["user", "add", "b"])?;
    let a = a["id"].as_str().unwrap();
    let b = b["id"].as_str().unwrap();
    let team = id(&team);
    let target = id(&target);
    run(&["team", "add", team, a])?;
    let g = run(&[
        "--scope",
        target,
        "team",
        "grant",
        team,
        "--rights",
        "read,write",
    ])?;
    assert_eq!(g["team"], team);
    assert_eq!(g["scope"], target);
    let before = read(home, &["head"])?;
    let args = ["team", "replace", team, a, b];
    let receipt = run(&args)?;
    assert_eq!(
        receipt["cursor"]["seq"].as_u64(),
        Some(before["seq"].as_u64().unwrap() + 1)
    );
    assert!(
        !mcb(home)
            .args(["--vault", "data"])
            .args(args)
            .output()?
            .status
            .success()
    );
    assert_eq!(read(home, &["head"])?, receipt["cursor"]);
    assert_eq!(run(&["team", "list", team])?, json!([b]));
    let grants = run(&["grants"])?;
    let grants = grants.as_array().unwrap();
    assert_eq!(grants.len(), 2);
    assert!(grants.contains(&g));
    assert!(
        grants
            .iter()
            .any(|grant| grant["rights"] == json!(["manage"]))
    );
    Ok(())
}

#[test]
fn management_handoff_requires_a_separate_ticket_and_fences_local_authority_on_restart()
-> Result<()> {
    let home = tempfile::tempdir()?;
    let dir = home.path();
    read(dir, &["init", "Lab"])?;
    let project = read(dir, &["scope", "Project"])?;
    let run = |args: &[&str]| mcb(dir).args(["--vault", "data"]).args(args).output();
    let json = |args: &[&str]| -> Result<Value> {
        let r = run(args)?;
        assert!(r.status.success(), "{args:?}: {r:?}");
        Ok(serde_json::from_slice(&r.stdout)?)
    };
    let snapshot = read(dir, &["show"])?;
    let from = snapshot["local_user"].as_str().unwrap();
    assert!(snapshot.get("manager_scope").is_none());
    assert!(snapshot["users"][0].get("owner").is_none());
    let grants = json(&["grants"])?;
    let bootstrap = &grants[0];
    assert_eq!(bootstrap["user"], from);
    assert_eq!(bootstrap["rights"], json!(["manage"]));
    let revoke = ["revoke", bootstrap["id"].as_str().unwrap()];
    let user = json(&["user", "add", "next"])?;
    let to = user["id"].as_str().unwrap();
    assert!(
        !run(&["--scope", id(&project), "grant", to, "--rights", "manage"])?
            .status
            .success()
    );
    assert!(
        !run(&["grant", to, "--rights", "read,manage"])?
            .status
            .success()
    );
    assert!(
        !run(&[
            "session",
            "open",
            to,
            "--management",
            "--out",
            "early.ticket"
        ])?
        .status
        .success()
    );
    let ticket = json(&["session", "open", to, "--out", "ordinary.ticket"])?;
    assert_eq!(ticket["management"], false);
    json(&["grant", to, "--rights", "manage"])?;
    assert_eq!(json(&["session", "list"])?, json!([ticket]));
    let before = read(dir, &["head"])?;
    assert!(!run(&revoke)?.status.success());
    assert_eq!(read(dir, &["head"])?, before);
    let fresh = json(&[
        "session",
        "open",
        to,
        "--management",
        "--out",
        "admin.ticket",
    ])?;
    assert_eq!(fresh["management"], true);
    assert_eq!(json(&revoke)?["revoked"], true);
    assert!(!run(&["whoami"])?.status.success());
    assert!(!run(&["user", "add", "another"])?.status.success());
    Ok(())
}

#[test]
fn segments_cli_add_exact_move_remove_and_restore_without_forking_work() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    read(home, &["init", "Work"])?;
    let cli = |args: &[&str]| -> Result<Output> {
        Ok(mcb(home)
            .args(["--vault", "data", "--timezone", "Asia/Shanghai"])
            .args(args)
            .output()?)
    };
    let json = |args: &[&str]| -> Result<Value> {
        let result = cli(args)?;
        assert!(result.status.success(), "{result:?}");
        Ok(serde_json::from_slice(&result.stdout)?)
    };
    let id = id(&json(&["add", "综合作业", "--json"])?).to_string();
    json(&["schedule", &id, "2026-12-15T09:00", "10:00", "--json"])?;
    let show =
        || -> Result<Value> { Ok(json(&["show", &id, "--json"])?["rows"][0]["item"].take()) };
    let original = show()?;
    let append = [
        "schedule",
        &id,
        "2026-12-17T23:30",
        "2026-12-18T00:15",
        "--append",
        "--json",
    ];
    let preview = json(&[&append[..], &["--preview"]].concat())?;
    assert_eq!(show()?, original);
    json(
        &[
            &append[..],
            &["--confirm", preview["proof"].as_str().unwrap()],
        ]
        .concat(),
    )?;
    assert_eq!(
        json(&["today", "--date", "2026-12-18", "--json"])?["rows"][0]["item"]["id"],
        id
    );
    assert!(!cli(&["unschedule", &id])?.status.success());
    assert!(
        !cli(&["move", &id, "2026-12-18T13:00", "14:00"])?
            .status
            .success()
    );
    assert!(!cli(&append)?.status.success());
    json(&[
        "move",
        &id,
        "2026-12-18T13:00",
        "14:00",
        "--from",
        "2026-12-17T23:30",
        "--json",
    ])?;
    let moved = show()?;
    assert_eq!(moved["block"], original["block"]);
    assert_eq!(moved["extra_blocks"][0]["start"], "2026-12-18T05:00:00Z");
    let removed = json(&[
        "unschedule",
        &id,
        "--from",
        "2026-12-15T09:00",
        "--until",
        "10:00",
        "--json",
    ])?;
    assert_eq!(show()?["block"], moved["extra_blocks"][0]);
    json(&["undo", removed["commit"].as_str().unwrap(), "--json"])?;
    assert_eq!(show()?["extra_blocks"], moved["extra_blocks"]);
    assert_eq!(show()?["block"], original["block"]);
    Ok(())
}

#[test]
fn prepared_assignment_and_run_are_reviewable_without_a_write() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let initial = read(home, &["init", "Run"])?;
    let scope = initial["root"].as_str().unwrap();
    let item = read(home, &["add", "Verify independently"])?;
    let work = id(&item);
    let member = item["actor"]["user"].as_str().unwrap();
    let run = "820e2dad-77e6-4d82-bd90-03bfc35ab287";
    let prepare = |args: &[&str], body: &[u8]| -> Result<Value> {
        let before = read(home, &["head"])?;
        let cmd = [&["--scope", scope, "--prepare"][..], args].concat();
        let req: Value = serde_json::from_slice(&output(home, &cmd, body)?)?;
        assert_eq!(req["base"], before);
        assert_eq!(read(home, &["head"])?, before);
        assert_eq!(req["actions"].as_array().unwrap().len(), 1);
        Ok(req)
    };
    let apply = |req: Value| -> Result<()> {
        let receipt: Value = serde_json::from_slice(&output(
            home,
            &["--scope", scope, "apply"],
            &serde_json::to_vec(&req)?,
        )?)?;
        assert_eq!(receipt["request_id"], req["request_id"]);
        let key = req["request_id"].as_str().unwrap();
        assert_eq!(read(home, &["--scope", scope, "receipt", key])?, receipt);
        Ok(())
    };
    let request = prepare(&["assign", work, member], b"")?;
    assert_eq!(
        request["actions"][0]["assignment"]["executor"]["member"],
        member
    );
    assert_eq!(request["actions"][0]["assignment"]["reviewer"], "me");
    apply(request)?;
    let start = prepare(&["run", "start", work, run], b"")?;
    assert_eq!(start["actions"][0]["update"]["executor"]["member"], member);
    apply(start)?;
    let finish = ["run", "finish", work, run, "success"];
    let request = prepare(&finish, "证据见报告".as_bytes())?;
    assert_eq!(request["actions"][0]["update"]["result"], "证据见报告");
    let invalid = |args: &[&str], bytes: &[u8]| {
        reject(
            home,
            &[&["--scope", scope, "--prepare"][..], args].concat(),
            bytes,
        )
    };
    invalid(&finish, &vec![b'a'; 8193])?;
    invalid(&finish, b"\0")?;
    invalid(&["run", "stop", work, run], b" \n")?;
    apply(request)?;
    invalid(&["run", "review", work, run, "return"], b"")?;
    invalid(&["run", "review", work, run, "approve"], &vec![b'a'; 4097])?;
    apply(prepare(&["run", "review", work, run, "approve"], b"")?)?;
    // Approval is not a completion.
    let done = read(home, &["--scope", scope, "done", work])?;
    assert_eq!(done["completed"], json!([work]));
    Ok(())
}

#[test]
fn require_remote_never_uses_an_available_local_owner_or_local_session() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let run = |args: &[&str]| mcb(home).args(args).output();
    let head = run(&["workspace", "init", "Local"])?;
    assert!(head.status.success());
    let id: Value = serde_json::from_slice(&run(&["user", "add", "Named"])?.stdout)?;
    let member = id["id"].as_str().unwrap();
    let ticket = home.join("session");
    assert!(
        run(&["session", "open", member, "--out", ticket.to_str().unwrap()])?
            .status
            .success()
    );
    assert!(run(&["whoami"])?.status.success());
    let before = run(&["workspace", "head"])?.stdout;
    for local_ticket in [false, true] {
        for args in [
            &["whoami"][..],
            &["workspace", "head"],
            &["workspace", "add", "wrong route"],
            &["add", "wrong route"],
            &["mcp", "serve"],
        ] {
            let mut cmd = mcb(home);
            if local_ticket {
                cmd.env("MCB_SESSION", &ticket);
            }
            let out = cmd.arg("--require-remote").args(args).output()?;
            assert!(!out.status.success() && out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("TLS"),
                "{args:?} {out:?}"
            );
        }
    }
    assert!(!run(&["--require-remote", "init"])?.status.success());
    assert_eq!(run(&["workspace", "head"])?.stdout, before);
    Ok(())
}
