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
    let read_grant = at_source(&["grant", who, "--rights", "read"])?;
    let session = at_source(&["session", "open", who, "--out", "ticket"])?;
    let mut grants = at_source(&["grants"])?;
    assert!(grants.as_array().unwrap().contains(&read_grant));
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
    let ordinary = grants
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|g| g["id"] == read_grant["id"])
        .unwrap();
    ordinary["revoked"] = json!(true);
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
    let revise = [
        "--vault", "copy", "plan", "revise", key, "--proof", proof, "--only", "1", "--json",
    ];
    for args in [apply(proof).as_slice(), revise.as_slice()] {
        let stale = mcb(home).args(args).output()?;
        assert_eq!(stale.status.code(), Some(4), "{stale:?}");
        let error = String::from_utf8_lossy(&stale.stderr);
        assert!(stale.stdout.is_empty() && error.starts_with("mcbtodo: stale_plan_proof:"));
        assert!(
            error.contains(" --vault \"${VAULT_PATH:?")
                && error.contains(&format!("plan show {key}"))
        );
        assert!(error.contains("original identity"), "{error}");
        assert!(!error.contains("copy") && !error.contains(proof));
        assert_eq!(
            json(home, &["--vault", "copy", "workspace", "head"])?,
            restored["head"]
        );
    }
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
fn root_grants_retire_only_uncovered_tickets_and_restore_a_selected_manager() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    json(home, &["workspace", "init", "lab"])?;
    let grants = json(home, &["grants"])?;
    let local = grants[0]["id"].as_str().unwrap();
    let team = json(home, &["workspace", "scope", "Supervisors"])?;
    let team = id(&team);
    let a = json(home, &["user", "add", "alice"])?;
    let b = json(home, &["user", "add", "bob"])?;
    let a = a["id"].as_str().unwrap();
    let b = b["id"].as_str().unwrap();
    let ordinary = json(home, &["session", "open", a, "--out", "ordinary.ticket"])?;
    json(home, &["team", "add", team, a])?;
    json(home, &["team", "grant", team, "--rights", "manage"])?;
    let personal = json(home, &["grant", a, "--rights", "manage"])?;
    let admin = json(
        home,
        &[
            "session",
            "open",
            a,
            "--management",
            "--out",
            "admin.ticket",
        ],
    )?;
    json(home, &["revoke", personal["id"].as_str().unwrap()])?;
    let sessions = json(home, &["session", "list"])?;
    assert!(sessions.as_array().unwrap().contains(&admin));

    // Alice leaves the team. Her old management ticket stays closed even
    // after readmission. Her ordinary ticket stays open and unprivileged.
    json(home, &["team", "replace", team, a, b])?;
    json(home, &["team", "add", team, a])?;
    let sessions = json(home, &["session", "list"])?;
    let sessions = sessions.as_array().unwrap();
    assert!(sessions.contains(&ordinary));
    let mut retired = admin;
    retired["closed"] = json!(true);
    assert!(sessions.contains(&retired));
    refused(mcb(home).args(["revoke", local]))?;
    json(
        home,
        &[
            "session",
            "open",
            a,
            "--management",
            "--out",
            "fresh.ticket",
        ],
    )?;
    json(home, &["revoke", local])?;
    refused(mcb(home).arg("whoami"))?;

    json(home, &["backup", "save"])?;
    refused(mcb(home).args(["restore", "save", "new"]))?;
    json(home, &["restore", "save", "new", "--manager", a])?;
    let restored = json(home, &["--vault", "new", "workspace", "show"])?;
    assert_eq!(restored["local_user"], a);
    assert!(restored.get("manager_scope").is_none());
    assert!(
        restored["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["closed"] == true)
    );
    let managers = json(home, &["--vault", "new", "user", "list"])?;
    for member in [a, b] {
        assert!(
            managers
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == member && m["owner"] == true)
        );
    }
    Ok(())
}

#[test]
fn atomic_replacement_keeps_a_delegates_already_issued_management_ticket() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    json(home, &["workspace", "init", "Lab"])?;
    let grants = json(home, &["grants"])?;
    let bootstrap = grants[0]["id"].as_str().unwrap();
    let alice = grants[0]["user"].as_str().unwrap();
    let bob = json(home, &["user", "add", "Bob"])?;
    let bob = bob["id"].as_str().unwrap();
    let team = json(home, &["workspace", "scope", "Supervisors"])?;
    let team = id(&team);
    json(home, &["team", "add", team, alice])?;
    let parent = json(
        home,
        &["team", "grant", team, "--rights", "manage,delegate"],
    )?;
    let parent = parent["id"].as_str().unwrap();
    let child = json(home, &["grant", bob, "--rights", "manage", "--via", parent])?;
    assert_eq!(child["parent"], parent);
    let audit = json(home, &["audit"])?;
    let decision = audit.as_array().unwrap().last().unwrap();
    assert_eq!(decision["actor"]["grant"], parent);
    assert_eq!(decision["actor"]["user"], alice);
    json(
        home,
        &[
            "session",
            "open",
            bob,
            "--management",
            "--out",
            "bob.ticket",
        ],
    )?;
    json(home, &["revoke", bootstrap])?;

    // Both credentials now depend on the same parent. Neither cut alone
    // leaves a usable management path.
    let before = json(home, &["workspace", "head"])?;
    refused(mcb(home).args(["revoke", parent]))?;
    refused(mcb(home).args(["team", "remove", team, alice]))?;
    assert_eq!(json(home, &["workspace", "head"])?, before);

    // A single replacement ends the delegation and directly covers Bob.
    json(home, &["team", "replace", team, alice, bob])?;
    refused(mcb(home).arg("whoami"))?;
    json(home, &["backup", "save"])?;
    json(home, &["restore", "save", "new"])?;
    let restored = json(home, &["--vault", "new", "workspace", "show"])?;
    assert_eq!(restored["local_user"], bob);
    let grants = json(home, &["--vault", "new", "grants"])?;
    assert!(
        grants
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["id"] == child["id"] && g["revoked"] == true)
    );
    Ok(())
}
