use super::*;
use mcbtodo_vault::workspace::{BACKUP_MANIFEST, Workspace};
use rusqlite::Connection;

fn json(home: &Path, args: &[&str]) -> Result<Value> {
    let out = mcb(home).args(args).output()?;
    assert!(out.status.success(), "{args:?}: {out:?}");
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn refused(command: &mut Command) -> Result<()> {
    let out = command.output()?;
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(!out.stderr.is_empty());
    Ok(())
}

#[test]
fn offline_backup_follows_the_root_and_never_downgrades_on_error() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let default = json(home, &["workspace", "init", "Default"])?;
    let other = read(home, &["init", "Other"])?;
    let held = Workspace::open(&home.join("data"))?;
    let backup = ["--vault", "data", "backup", "busy"];
    refused(mcb(home).args(backup))?;
    assert!(!home.join("busy").exists());
    drop(held);
    let info = json(home, &["backup", "default"])?;
    assert_eq!(info["cursor"], default);
    assert_eq!(json(home, &["backup", "--verify", "default"])?, info);
    assert!(home.join("default").join(BACKUP_MANIFEST).is_file());
    assert!(!home.join(".mcbtodo/vault/.mcbtodo-vault.lock").exists());
    refused(mcb(home).args(["--vault", "default", "workspace", "head"]))?;
    refused(mcb(home).args(["--vault", "default", "validate"]))?;
    let explicit = json(home, &["backup", "--vault", "data", "other"])?;
    assert_eq!(explicit["cursor"], other);
    assert_ne!(info["seal"], explicit["seal"]);

    for args in [
        &["--vault", "missing", "backup", "out"][..],
        &["--vault", "data", "backup", "--verify", "default"],
        &["--vault", "data", "restore", "default", "out"],
        &[
            "--scope",
            default["root"].as_str().unwrap(),
            "backup",
            "out",
        ],
    ] {
        refused(mcb(home).args(args))?;
    }
    for args in [
        &["backup", "out"][..],
        &["backup", "--verify", "other"],
        &["restore", "other", "out"],
    ] {
        refused(mcb(home).env("MCB_SESSION", "restricted").args(args))?;
    }
    fs::create_dir(home.join("data/.mcb-init"))?;
    refused(mcb(home).args(["--vault", "data", "backup", "out"]))?;
    fs::write(home.join("other/mcbtodo-backup-v2.json"), "{}")?;
    refused(mcb(home).args(["backup", "--verify", "other"]))?;
    refused(mcb(home).args(["restore", "other", "out"]))?;
    fs::write(home.join("default").join(BACKUP_MANIFEST), "{}")?;
    refused(mcb(home).args(["restore", "default", "out"]))?;
    assert!(!home.join("out").exists());
    Ok(())
}

#[test]
fn external_checkpoint_then_change_device_keep_history_and_fence_old_requests() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("old");
    let target = tmp.path().join("new");
    let third = tmp.path().join("third");
    for dir in [&source, &target, &third] {
        fs::create_dir(dir)?;
    }
    let initial = read(&source, &["init", "Research"])?;
    let a = read(&source, &["add", "Draft"])?;
    let b = read(&source, &["add", "Review", "--requires", id(&a)])?;
    let at_source = |args: &[&str]| {
        let mut cmd = vec!["--vault", "data"];
        cmd.extend_from_slice(args);
        json(&source, &cmd)
    };
    let user = at_source(&["user", "add", "Peer"])?;
    let who = user["id"].as_str().unwrap();
    at_source(&["grant", who, "--rights", "read"])?;
    let session = at_source(&["session", "open", who, "--out", "ticket"])?;
    let mut grants = at_source(&["grants"])?;
    assert_eq!(grants[0]["revoked"], false);
    let request = output(&source, &["done", "--prepare", id(&a)], &[])?;
    let done = output(&source, &["apply"], &request)?;
    let receipt: Value = serde_json::from_slice(&done)?;
    assert_eq!(receipt["unlocked"], json!([id(&b)]));
    let noop = read(&source, &["done", id(&a)])?;
    assert_eq!(noop["cursor"], receipt["cursor"]);
    assert_eq!(noop["commit"], Value::Null);

    let db = source.join("data/.mcb/workspace.sqlite3");
    {
        let external = Connection::open(&db)?;
        let check: String = external.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        assert_eq!(check, "ok");
    }
    assert_eq!(read(&source, &["head"])?, receipt["cursor"]);
    {
        let external = Connection::open(&db)?;
        let busy: i64 = external.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        assert_eq!(busy, 0);
    }
    assert_eq!(read(&source, &["head"])?, receipt["cursor"]);
    let snapshot = at_source(&["backup", "../bundle"])?;
    assert_eq!(snapshot["cursor"], receipt["cursor"]);
    assert_eq!(
        json(&target, &["backup", "--verify", "../bundle"])?,
        snapshot
    );
    let installed = json(&target, &["restore", "../bundle", "data"])?;
    assert_eq!(installed["snapshot"], snapshot);
    assert!(!target.join(".mcbtodo").exists());
    assert!(!target.join("ticket").exists());
    let head = read(&target, &["head"])?;
    assert_eq!(head, installed["head"]);
    assert_eq!(head["root"], initial["root"]);
    assert_ne!(head["epoch"], initial["epoch"]);
    assert_eq!(head["seq"], snapshot["cursor"]["seq"].as_u64().unwrap() + 1);
    let audit = json(&target, &["--vault", "data", "audit"])?;
    let latest = audit.as_array().unwrap().last().unwrap();
    assert_eq!(latest["cursor"], head);
    assert_eq!(latest["effect"]["restored"]["from"], initial["epoch"]);
    let old_cursor = snapshot["cursor"].to_string();
    reject(&target, &["changes", "--after", &old_cursor], &[])?;
    let sessions = json(&target, &["--vault", "data", "session", "list"])?;
    assert_eq!(sessions[0]["id"], session["id"]);
    assert_eq!(sessions[0]["closed"], true);
    grants[0]["revoked"] = json!(true);
    assert_eq!(json(&target, &["--vault", "data", "grants"])?, grants);
    for previous in [&receipt, &noop] {
        let key = previous["request_id"].as_str().unwrap();
        assert_eq!(read(&target, &["receipt", key])?, *previous);
    }
    reject(&target, &["apply"], &request)?;
    refused(mcb(&target).args(["restore", "../bundle", "data"]))?;
    assert_eq!(read(&target, &["head"])?, head);
    let final_receipt = read(&target, &["done", id(&b)])?;
    let page = read(&target, &["changes", "--after", &head.to_string()])?;
    assert_eq!(page["batches"].as_array().unwrap().len(), 1);
    assert_eq!(page["batches"][0]["cursor"], final_receipt["cursor"]);
    let again = json(&target, &["--vault", "data", "backup", "../second"])?;
    assert_eq!(again["cursor"], final_receipt["cursor"]);
    let restored = json(&third, &["restore", "../second", "data"])?;
    assert_eq!(restored["head"]["root"], initial["root"]);
    assert_ne!(restored["head"]["epoch"], head["epoch"]);
    let events = read(&third, &["show"])?["events"].clone();
    assert_eq!(
        events,
        json!([receipt["events"][0], final_receipt["events"][0]])
    );
    Ok(())
}

#[test]
fn same_draft_needs_a_fresh_preview_after_recovery() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    read(home, &["init", "Review"])?;
    let item = read(home, &["add", "Write"])?;
    let draft = json(
        home,
        &[
            "--vault",
            "data",
            "plan",
            "draft",
            "--due",
            id(&item),
            "2026-12-26",
            "--json",
        ],
    )?;
    let key = draft["id"].as_str().unwrap();
    let proof = draft["proof"].as_str().unwrap();
    json(home, &["--vault", "data", "backup", "bundle"])?;
    let restored = json(home, &["restore", "bundle", "copy"])?;
    let apply = |proof| {
        [
            "--vault", "copy", "plan", "apply", key, "--proof", proof, "--json",
        ]
    };
    let stale = mcb(home).args(apply(proof)).output()?;
    assert_eq!(stale.status.code(), Some(4), "{stale:?}");
    assert!(String::from_utf8_lossy(&stale.stderr).contains("stale_version"));
    assert_eq!(
        json(home, &["--vault", "copy", "workspace", "head"])?,
        restored["head"]
    );
    let reviewed = json(home, &["--vault", "copy", "plan", "show", key, "--json"])?;
    assert_eq!(reviewed["status"], "draft");
    assert_eq!(reviewed["rows"], draft["rows"]);
    assert_ne!(reviewed["proof"], draft["proof"]);
    let fresh = reviewed["proof"].as_str().unwrap();
    assert_eq!(json(home, &apply(fresh))?["status"], "applied");
    Ok(())
}

#[test]
fn lost_output_after_publication_keeps_one_restored_root() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let initial = read(home, &["init", "Work"])?;
    for args in [
        &["--vault", "data", "backup", "bundle"][..],
        &["restore", "bundle", "copy"],
    ] {
        let (reader, writer) = io::pipe()?;
        drop(reader);
        let out = mcb(home).args(args).stdout(writer).output()?;
        assert!(!out.status.success(), "{out:?}");
        refused(mcb(home).args(args))?;
    }
    let snapshot = json(home, &["backup", "--verify", "bundle"])?;
    assert_eq!(snapshot["cursor"], initial);
    let head = json(home, &["--vault", "copy", "workspace", "head"])?;
    assert_eq!(head["root"], initial["root"]);
    assert_ne!(head["epoch"], initial["epoch"]);
    Ok(())
}

#[test]
fn cli_snapshot_and_history_keep_public_session_details_only() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let base = read(home, &["init", "Example"])?;
    let user = json(home, &["--vault", "data", "user", "add", "Member"])?;
    let user_id = user["id"].as_str().unwrap();
    json(
        home,
        &["--vault", "data", "grant", user_id, "--rights", "read"],
    )?;
    let opened = json(
        home,
        &[
            "--vault", "data", "session", "open", user_id, "--out", "ticket",
        ],
    )?;
    let snapshot = read(home, &["show"])?;
    let page: Value = serde_json::from_slice(&output(
        home,
        &["changes", "--after", "-"],
        &serde_json::to_vec(&base)?,
    )?)?;
    let event = page["batches"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|batch| batch["changes"].as_array().unwrap())
        .find_map(|change| change.get("session"))
        .expect("ticket event");
    for row in [&snapshot["sessions"][0], event] {
        assert_eq!(row["id"], opened["id"]);
        assert_eq!(row["user"], user["id"]);
        assert_eq!(row, &opened);
        assert!(row.get("verifier").is_none());
    }
    assert_eq!(snapshot["cursor"], page["head"]);
    Ok(())
}

#[test]
fn manager_roster_cli_shares_replaces_and_restores_with_a_selected_local_member() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    json(home, &["workspace", "init", "lab"])?;
    let show = json(home, &["workspace", "show"])?;
    let local = show["local_user"].as_str().unwrap();
    let team = show["manager_scope"].as_str().unwrap();
    let open = |name: &str| -> Result<(String, String)> {
        let user = json(home, &["user", "add", name])?["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let ticket = json(
            home,
            &["session", "open", &user, "--out", &format!("{name}.ticket")],
        )?;
        Ok((user, ticket["id"].as_str().unwrap().to_owned()))
    };
    let (a, t1) = open("alice")?;
    let (b, t2) = open("bob")?;
    json(home, &["team", "add", team, &a, "--session", &t1])?;
    let members = json(home, &["team", "list", team])?;
    assert_eq!(members.as_array().unwrap().len(), 2);
    json(home, &["team", "remove", team, &a])?;
    refused(mcb(home).args(["team", "add", team, &a, "--session", &t1]))?;
    refused(mcb(home).args(["team", "remove", team, local]))?;
    let fresh = json(home, &["session", "open", &a, "--out", "fresh.ticket"])?;
    json(
        home,
        &[
            "team",
            "add",
            team,
            &a,
            "--session",
            fresh["id"].as_str().unwrap(),
        ],
    )?;
    json(
        home,
        &[
            "session",
            "open",
            &a,
            "--management",
            "--out",
            "extra.ticket",
        ],
    )?;
    json(
        home,
        &["team", "replace", team, local, &b, "--session", &t2],
    )?;
    refused(mcb(home).arg("whoami"))?;
    json(home, &["backup", "save"])?;
    refused(mcb(home).args(["restore", "save", "new"]))?;
    json(home, &["restore", "save", "new", "--manager", &a])?;
    let restored = json(home, &["--vault", "new", "workspace", "show"])?;
    assert_eq!(restored["local_user"], a);
    assert_eq!(restored["manager_scope"], team);
    assert!(
        restored["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["closed"] == true)
    );
    Ok(())
}
