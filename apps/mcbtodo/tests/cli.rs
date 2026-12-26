use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vault")
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
}

fn cli_in_home(home: &Path) -> Command {
    let mut command = cli();
    command.env("HOME", home).env("USERPROFILE", home);
    command
}

fn query(vault: &Path, args: &[&str]) -> Output {
    cli()
        .args(["--timezone", "Asia/Shanghai", "--vault"])
        .arg(vault)
        .args(args)
        .output()
        .unwrap()
}

fn output(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn same_documents_drive_calendar_outline_and_dependencies() {
    let vault = fixture();
    let outline = output(query(&vault, &["outline"]));
    assert!(outline.contains("  内存管理\n    阅读 Sv39 规范"));
    assert!(outline.contains("    实现地址转换 [blocked]"));

    let graph = output(query(&vault, &["graph"]));
    assert!(
        graph.contains("u30000000000040008000000000000001 --> u30000000000040008000000000000002")
    );

    let day = |date: &str| {
        serde_json::from_str::<Vec<serde_json::Value>>(&output(query(
            &vault,
            &["calendar", "--date", date, "--json"],
        )))
        .unwrap()
    };
    let day_with_plan = day("2026-11-20");
    assert!(
        day_with_plan
            .iter()
            .any(|entry| entry["kind"] == "time_block" && entry["busy"] == true)
    );
    let between = day("2026-11-21");
    assert!(
        between
            .iter()
            .any(|entry| { entry["kind"] == "active_period" && entry["busy"] == false })
    );
    assert!(between.iter().any(|entry| {
        entry["kind"] == "task_occurrence" && entry["title"] == "Weekly review (2026-11-21)"
    }));
    let event_day = day("2026-11-25");
    assert!(
        event_day
            .iter()
            .any(|entry| entry["kind"] == "deadline" && entry["busy"] == false)
    );
    assert!(
        event_day
            .iter()
            .any(|entry| entry["title"] == "校园活动" && entry["busy"] == true)
    );
    assert!(
        event_day
            .iter()
            .any(|entry| entry["title"] == "远程讨论" && entry["busy"] == false)
    );
}

#[test]
fn work_item_migration_preview_preserves_bytes_and_identifies_loss() {
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    fn files(root: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn walk(
            root: &Path,
            dir: &Path,
            files: &mut std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>,
        ) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(root).unwrap().to_owned();
                if path.is_dir() {
                    files.insert(relative, None);
                    walk(root, &path, files);
                } else {
                    files.insert(relative, Some(fs::read(path).unwrap()));
                }
            }
        }
        let mut result = std::collections::BTreeMap::new();
        walk(root, root, &mut result);
        result
    }

    const TASK: &str = "20000000-0000-4000-8000-000000000001";
    const PREREQUISITE: &str = "30000000-0000-4000-8000-000000000001";
    const UNIT: &str = "30000000-0000-4000-8000-000000000002";
    const NATIVE: &str = "40000000-0000-4000-8000-000000000001";
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let home = temp.path().join("home");
    fs::create_dir(&home).unwrap();
    copy_tree(&fixture().with_file_name("work-item-fields"), &vault);
    let preview = || {
        cli_in_home(&home)
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(&vault)
            .args(["vault", "work-item", "reviewed-migration-preview", "--json"])
            .output()
            .unwrap()
    };

    // A valid legacy file retains custom keys even where the reader ignores them.
    let unit_path = vault.join("projects/mixed/units/proof.md");
    let unit = fs::read_to_string(&unit_path).unwrap();
    let unit = unit
        .replace(
            "estimated_minutes: 45",
            "estimated_minutes: 45\nmanual/link: keep",
        )
        .replacen(
            "timezone: Asia/Shanghai}",
            "timezone: Asia/Shanghai, label: keep}",
            1,
        );
    fs::write(&unit_path, &unit).unwrap();
    let target = format!("work-items/{UNIT}.md");
    fs::rename(vault.join("work-items/details.md"), vault.join(&target)).unwrap();

    let before = files(temp.path());
    let first = output(preview());
    assert_eq!(output(preview()), first);
    assert_eq!(files(temp.path()), before);
    let report: Value = serde_json::from_str(&first).unwrap();
    let rows = report["items"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [TASK, PREREQUISITE, UNIT],
    );
    let fields = &rows[2]["proposed"]["fields"];
    assert_eq!(rows[2]["source"]["schema"], "mcbtodo.work-unit/v1");
    assert_eq!(rows[2]["source"]["path"], "projects/mixed/units/proof.md");
    assert_eq!(
        rows[2]["source"]["revision"],
        hex::encode(Sha256::digest(unit.as_bytes()))
    );
    assert_eq!(rows[2]["proposed"]["path"], target);
    assert_eq!(
        rows[2]["proposed"]["markdown"],
        "\n# Proof\n\nOriginal Markdown.\n"
    );
    assert_eq!(fields["parent_id"], TASK);
    assert_eq!(fields["depends_on"], json!([PREREQUISITE]));
    assert_eq!(fields["estimated_minutes"], 45);
    assert_eq!(fields["time_blocks"][1]["availability"], "free");
    assert_eq!(
        fields["time_blocks"][0]["when"]["timezone"],
        "Asia/Shanghai"
    );
    assert!(fields.get("planned_time").is_none());
    assert_eq!(fields["workflow_revision"], "a".repeat(64));
    assert_eq!(
        fields["evidence"],
        json!([
            {"run_id": "70000000-0000-4000-8000-000000000001", "step_index": 3},
            {"run_id": "70000000-0000-4000-8000-000000000002", "step_index": 1},
        ])
    );
    assert_eq!(
        rows[0]["proposed"]["fields"]["active_period"]["through"],
        "2026-11-26"
    );
    assert!(rows[0]["issues"].as_array().unwrap().contains(&json!({
        "code": "legacy_reference_requires_review", "relation": "child", "id": UNIT,
    })));
    assert!(rows[1]["issues"].as_array().unwrap().contains(&json!({
        "code": "unsupported_estimate", "minutes": 0,
    })));
    let issues = rows[2]["issues"].as_array().unwrap();
    for pointer in ["/manual~1link", "/time_blocks/0/when/label"] {
        assert!(issues.contains(&json!({ "code": "unknown_field", "pointer": pointer })));
    }
    for reference in fields["evidence"].as_array().unwrap() {
        assert!(issues.contains(&json!({
            "code": "evidence_requires_workspace_review", "reference": reference,
        })));
    }
    assert!(issues.contains(&json!({
        "code": "target_path_occupied", "path": target, "occupant_id": NATIVE,
    })));
    assert_eq!(rows[2]["disposition"], "blocked");
    assert!(rows[2]["references"].as_array().unwrap().contains(&json!({
        "relation": "child", "id": NATIVE, "schema": "mcbtodo.work-item/v2", "path": target,
    })));

    fs::write(
        &unit_path,
        unit.lines()
            .filter(|line| !line.starts_with("workflow_revision:"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let evidence_only_before = files(temp.path());
    let evidence_only: Value = serde_json::from_str(&output(preview())).unwrap();
    let evidence_only = &evidence_only["items"][2];
    assert!(
        evidence_only["proposed"]["fields"]
            .get("workflow_revision")
            .is_none()
    );
    let issues = evidence_only["issues"].as_array().unwrap();
    assert_eq!(
        issues
            .iter()
            .filter(|issue| issue["code"] == "evidence_requires_workspace_review")
            .count(),
        2
    );
    assert_eq!(files(temp.path()), evidence_only_before);

    fs::remove_file(vault.join("projects/mixed/units/prerequisite.md")).unwrap();
    let invalid = files(temp.path());
    let result = preview();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains(PREREQUISITE)
    );
    assert_eq!(files(temp.path()), invalid);
}

#[cfg(unix)]
#[test]
fn reviewed_migration_rechecks_edits_replays_and_restores_the_batch() {
    use serde_json::{Value, json};

    const TASK: &str = "20000000-0000-4000-8000-000000000002";
    const UNIT: &str = "30000000-0000-4000-8000-000000000004";
    let home = tempfile::tempdir().unwrap();
    output(cli_in_home(home.path()).arg("init").output().unwrap());
    let vault = home.path().join("trial");
    let fixture = fixture().with_file_name("workitem-phase1").join("vault");
    copy_tree(&fixture, &vault);
    let run = |action: &str, args: &[&str]| {
        cli_in_home(home.path())
            .current_dir(home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault", "trial"])
            .args(["vault", "work-item", action])
            .args(args)
            .output()
            .unwrap()
    };
    let plan = output(run("reviewed-migration-preview", &["--json"]));
    fs::write(home.path().join("reviewed.json"), plan).unwrap();
    let apply = |first: &str, second: &str| {
        run(
            "migration-apply",
            &["--plan", "reviewed.json", "--id", first, "--id", second],
        )
    };
    let task = vault.join("projects/rust-os/tasks/migration-sample.md");
    let unit = vault.join("projects/rust-os/units/migration-sample.md");
    let sources = [&task, &unit];
    let originals = sources.map(|path| fs::read(path).unwrap());
    let targets = [TASK, UNIT].map(|id| vault.join(format!("work-items/{id}.md")));

    // The SDK must acquire the device lock before taking the Vault lock.
    let paths = mcbtodo_platform::WorkspacePaths::from_home(home.path().to_owned());
    let owner = paths.lock_daemon_state().unwrap();
    let busy = apply(TASK, UNIT);
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("state lock"));
    assert_eq!(fs::read(&task).unwrap(), originals[0]);
    assert_eq!(fs::read(&unit).unwrap(), originals[1]);
    drop(owner);

    // A late edit to the second item must not publish the first.
    let edited = [originals[1].as_slice(), b"\nNew note\n"].concat();
    fs::write(&unit, &edited).unwrap();
    let rejected = |result: Output, reason: &str| {
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(reason),
            "{error}"
        );
    };
    rejected(apply(TASK, UNIT), "stale source revision");
    assert_eq!(fs::read(&task).unwrap(), originals[0]);
    assert_eq!(fs::read(&unit).unwrap(), edited);
    assert!(targets.iter().all(|path| !path.exists()));
    fs::write(&unit, &originals[1]).unwrap();

    let mut receipt: Value = serde_json::from_str(&output(apply(TASK, UNIT))).unwrap();
    assert_eq!(receipt["state"], "committed");
    assert_eq!(receipt["items"], json!([TASK, UNIT]));
    assert_eq!(receipt["already_settled"], false);
    assert!(sources.iter().all(|path| !path.exists()));
    assert!(targets.iter().all(|path| path.is_file()));

    // A lost reply can be retried in any order, even after a native edit.
    let native = fs::read(&targets[1]).unwrap();
    let later = [native.as_slice(), b"\nUpdated after conversion\n"].concat();
    fs::write(&targets[1], &later).unwrap();
    let retry: Value = serde_json::from_str(&output(apply(UNIT, TASK))).unwrap();
    receipt["already_settled"] = true.into();
    assert_eq!(retry, receipt);

    let transaction = receipt["transaction"].as_str().unwrap();
    let rollback = || {
        run(
            "migration-recover",
            &["--transaction", transaction, "--rollback"],
        )
    };
    rejected(rollback(), "revision differs from its receipt");
    assert_eq!(fs::read(&targets[1]).unwrap(), later);
    assert!(targets[0].is_file());
    assert!(sources.iter().all(|path| !path.exists()));
    fs::write(&targets[1], native).unwrap();
    let restored: Value = serde_json::from_str(&output(rollback())).unwrap();
    assert_eq!(restored["state"], "rolled_back");
    assert_eq!(sources.map(|path| fs::read(path).unwrap()), originals);
    assert!(targets.iter().all(|path| !path.exists()));
}

#[test]
fn mixed_work_item_cli_and_mcp_share_fields_and_leave_legacy_paths_intact() {
    use std::{io::Write as _, process::Stdio};

    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    const TASK: &str = "20000000-0000-4000-8000-000000000001";
    const PREREQUISITE: &str = "30000000-0000-4000-8000-000000000001";
    const UNIT: &str = "30000000-0000-4000-8000-000000000002";
    const NATIVE: &str = "40000000-0000-4000-8000-000000000001";
    const DEFAULTS: &str = "40000000-0000-4000-8000-000000000002";
    let fixture = fixture().with_file_name("work-item-fields");
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    let home = temp.path().join("home");
    fs::create_dir(&home).unwrap();
    copy_tree(&fixture, &vault);

    let command = || {
        let mut command = cli_in_home(&home);
        command
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(&vault);
        command
    };
    let run = |args: &[&str]| command().args(args).output().unwrap();
    let list = |extra: &[&str]| {
        output(
            command()
                .args(["vault", "list-work-items"])
                .args(extra)
                .output()
                .unwrap(),
        )
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>()
    };
    let all = list(&["--all-schemas"]);
    assert_eq!(all.len(), 5);
    let row = |id: &str| all.iter().find(|row| row["id"] == id).unwrap();
    let item = |id| &row(id)["work_item"];
    let assert_original_bytes = |path: &Path| {
        let original = fixture.join(
            path.canonicalize()
                .unwrap()
                .strip_prefix(vault.canonicalize().unwrap())
                .unwrap(),
        );
        assert_eq!(fs::read(path).unwrap(), fs::read(original).unwrap());
    };
    for id in [TASK, PREREQUISITE, UNIT, NATIVE, DEFAULTS] {
        assert_eq!(list(&["--id", id]), [row(id).clone()]);
        let file = fs::read(row(id)["source_path"].as_str().unwrap()).unwrap();
        assert_eq!(row(id)["revision"], hex::encode(Sha256::digest(file)));
    }
    assert_eq!(list(&[]), [row(NATIVE).clone(), row(DEFAULTS).clone()]);
    assert_eq!(item(TASK)["source"], "legacy_task");
    assert_eq!(item(TASK)["active_period"]["kind"], "date_span");
    assert_eq!(item(TASK)["deadline"]["value"], "2026-11-25");
    assert_eq!(
        item(TASK)["field_capabilities"]["evidence"]["availability"],
        "no_corresponding_field"
    );
    assert_eq!(item(PREREQUISITE)["estimated_minutes"], 0);
    assert_eq!(item(UNIT)["source"], "legacy_work_unit");
    assert_eq!(item(UNIT)["estimated_minutes"], 45);
    assert_eq!(item(UNIT)["deadline"]["value"], "2026-11-25");
    assert_eq!(item(UNIT)["depends_on"], json!([PREREQUISITE]));
    assert_eq!(
        item(UNIT)["field_capabilities"]["depends_on"]["native_command_write"],
        "unsupported"
    );
    assert_eq!(item(UNIT)["time_blocks"][0]["availability"], "busy");
    assert_eq!(item(UNIT)["time_blocks"][1]["availability"], "free");
    assert_eq!(item(UNIT)["evidence"][0]["step_index"], 3);
    assert_eq!(item(UNIT)["evidence"][1]["step_index"], 1);
    assert_eq!(item(UNIT)["workflow_revision"], "a".repeat(64));
    assert_eq!(row(NATIVE)["project_id"], PROJECT);
    assert_eq!(item(NATIVE)["parent_id"], UNIT);
    assert_eq!(item(NATIVE)["source"], "native");
    assert_eq!(item(NATIVE)["estimated_minutes"], 90);
    assert_eq!(item(NATIVE)["planned_time"]["timezone"], "Asia/Shanghai");
    assert_eq!(item(NATIVE)["active_period"]["kind"], "date_time_span");
    assert_eq!(item(NATIVE)["deadline"]["value"], "2026-11-25");
    assert_eq!(item(NATIVE)["time_blocks"][0]["availability"], "free");
    assert_eq!(item(NATIVE)["depends_on"], json!([PREREQUISITE, TASK]));
    assert_eq!(
        item(NATIVE)["field_capabilities"]["depends_on"]["native_command_write"],
        "supported"
    );
    assert_eq!(item(NATIVE)["workflow_revision"], "b".repeat(64));
    assert_eq!(item(NATIVE)["evidence"][0]["step_index"], 9);
    assert_eq!(
        item(DEFAULTS)["field_capabilities"]["estimated_minutes"],
        json!({"availability": "default", "native_command_write": "supported"})
    );
    assert_eq!(
        item(NATIVE)["field_capabilities"]["time_blocks"],
        json!({"availability": "present", "native_command_write": "unsupported"})
    );

    let mut mcp = command()
        .args(["mcp", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let calls = [
        ("list_work_items", json!({})),
        ("get_work_item", json!({"id": TASK})),
        ("get_work_item", json!({"id": UNIT})),
        ("get_work_item", json!({"id": NATIVE})),
        ("get_work_item", json!({"id": PROJECT})),
        ("get_work_item", json!({"id": "invalid"})),
        ("list_tasks", json!({"project_id": PROJECT})),
        ("list_work_units", json!({"task_id": TASK})),
        ("calendar_day", json!({"date": "2026-11-25"})),
    ];
    for (id, (name, arguments)) in calls.into_iter().enumerate() {
        writeln!(
            input,
            "{}",
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": arguments, "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {}
                }}
            })
        )
        .unwrap();
    }
    drop(input);
    let result = output(mcp.wait_with_output().unwrap());
    let results: Vec<Value> = result
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["result"].clone())
        .collect();
    let data = |index: usize| &results[index]["structuredContent"];
    assert_eq!(data(0)["work_items"], json!(all));
    for (index, id) in [(1, TASK), (2, UNIT), (3, NATIVE)] {
        assert_eq!(data(index)["work_item"], *row(id));
    }
    assert_eq!(results[4]["isError"], true);
    assert_eq!(results[5]["isError"], true);
    assert_eq!(data(6)["tasks"][0]["revision"], row(TASK)["revision"]);
    assert_eq!(data(7)["work_units"][0]["estimated_minutes"], 0);
    assert_eq!(data(7)["work_units"][1]["revision"], row(UNIT)["revision"]);
    assert!(data(7)["work_units"][1].get("work_item").is_none());
    let calendar: Value = serde_json::from_str(&output(run(&[
        "calendar",
        "--date",
        "2026-11-25",
        "--json",
    ])))
    .unwrap();
    assert_eq!(data(8)["entries"], calendar);
    let calendar_fields = |id: &str| {
        let mut fields = calendar
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["id"] == id)
            .map(|entry| {
                (
                    entry["kind"].as_str().unwrap(),
                    entry["busy"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        fields.sort_unstable();
        fields
    };
    assert_eq!(
        calendar_fields(TASK),
        [("active_period", false), ("deadline", false)]
    );
    assert_eq!(
        calendar_fields(UNIT),
        [
            ("deadline", false),
            ("time_block", false),
            ("time_block", true)
        ]
    );
    assert_eq!(
        calendar_fields(NATIVE),
        [
            ("active_period", false),
            ("deadline", false),
            ("time_block", false),
            ("time_block", true)
        ]
    );
    for id in [TASK, UNIT, NATIVE] {
        let evidence: Value =
            serde_json::from_str(&output(run(&["vault", "work-item-evidence", "--id", id])))
                .unwrap();
        assert_eq!(evidence["revision"], row(id)["revision"]);
        assert_eq!(evidence["workflow_revision"], item(id)["workflow_revision"]);
        assert_eq!(
            evidence["evidence"],
            item(id).get("evidence").cloned().unwrap_or(json!([]))
        );
    }
    assert!(fs::read_dir(&home).unwrap().next().is_none());
    let events = vault.join(".mcbtodo-events.sqlite3");
    assert!(!events.exists());
    let source_path = |id| Path::new(row(id)["source_path"].as_str().unwrap());
    for id in [TASK, UNIT, PREREQUISITE, NATIVE, DEFAULTS] {
        assert_original_bytes(source_path(id));
    }
    let project_path = vault.join("projects/mixed/project.md");
    assert_original_bytes(&project_path);
    assert!(
        !run(&["vault", "complete", "--unit", NATIVE])
            .status
            .success()
    );
    output(run(&[
        "vault",
        "set-work-item-status",
        "--id",
        NATIVE,
        "--revision",
        row(NATIVE)["revision"].as_str().unwrap(),
        "--status",
        "completed",
    ]));
    let completed = &list(&["--id", NATIVE])[0];
    let mut expected = item(NATIVE).clone();
    expected["status"] = json!("completed");
    expected["readiness"] = json!({"kind": "not_applicable"});
    assert_eq!(completed["work_item"], expected);
    assert_eq!(completed["id"], NATIVE);
    assert_ne!(completed["revision"], row(NATIVE)["revision"]);
    assert!(!events.exists());

    for id in [TASK, UNIT, PREREQUISITE, DEFAULTS] {
        assert_original_bytes(source_path(id));
    }
    assert_original_bytes(&project_path);
}

#[test]
fn calendar_rejects_dates_outside_the_shared_domain_format() {
    for date in ["0000-01-01", "2023-02-29", "2024-2-09"] {
        let result = cli().args(["calendar", "--date", date]).output().unwrap();
        assert!(!result.status.success(), "CLI unexpectedly accepted {date}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn work_item_planning_and_evidence_do_not_fall_back_when_daemon_is_absent() {
    let home = tempfile::tempdir().unwrap();
    let paths = mcbtodo_platform::WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize().unwrap();
    let vault = paths.vault_root();
    let id = "00000000-0000-4000-8000-000000000001";
    let path = vault.join(format!("work-items/{id}.md"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let source = format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n---\n# Item\n");
    fs::write(&path, &source).unwrap();
    let list = output(
        cli_in_home(home.path())
            .args(["vault", "list-work-items", "--id", id])
            .output()
            .unwrap(),
    );
    let row: serde_json::Value = serde_json::from_str(&list).unwrap();
    let edit = [
        "vault",
        "set-work-item-estimate",
        "--id",
        id,
        "--revision",
        row["revision"].as_str().unwrap(),
        "--minutes",
        "45",
    ];
    let evidence = ["vault", "work-item-evidence", "--id", id];
    for args in [edit.as_slice(), evidence.as_slice()] {
        let result = cli_in_home(home.path()).args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Start mcbtodo serve"));
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn calendar_reads_require_the_service_unless_a_vault_was_selected() {
    let home = tempfile::tempdir().unwrap();
    output(cli_in_home(home.path()).arg("init").output().unwrap());
    let vault = home.path().join(".mcbtodo/vault");
    copy_tree(&fixture(), &vault);
    let day = ["calendar", "--date", "2026-11-25", "--json"];
    let export = [
        "calendar",
        "export-ical",
        "--from",
        "2026-11-25",
        "--through",
        "2026-11-26",
    ];
    for args in [day.as_slice(), &["calendar", "--daemon"], &export] {
        let result = cli_in_home(home.path()).args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Start mcbtodo serve"));
    }
    let direct = |args: &[&str]| {
        cli_in_home(home.path())
            .arg("--vault")
            .arg(&vault)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(output(direct(&day)).contains("校园活动"));
    assert!(output(direct(&export)).contains("SUMMARY:校园活动"));
    let mixed = direct(&["calendar", "--daemon"]);
    assert!(!mixed.status.success());
    assert!(String::from_utf8_lossy(&mixed.stderr).contains("cannot be combined with --vault"));
}

#[test]
fn outline_rejects_an_explicit_vault_with_the_daemon_route() {
    let result = query(&fixture(), &["outline", "--daemon"]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("cannot be combined with --vault"));
}

#[cfg(target_os = "linux")]
#[test]
fn outline_explicit_daemon_route_does_not_silently_read_the_local_vault() {
    let home = tempfile::tempdir().unwrap();
    output(cli_in_home(home.path()).arg("init").output().unwrap());
    copy_tree(&fixture(), &home.path().join(".mcbtodo/vault"));
    assert!(
        output(cli_in_home(home.path()).arg("outline").output().unwrap())
            .contains("实现地址转换 [blocked]")
    );

    let result = cli_in_home(home.path())
        .args(["outline", "--daemon"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Start mcbtodo serve"));
}

#[test]
fn workflow_approve_requires_the_review_argument_before_contacting_daemon() {
    let result = cli()
        .args([
            "workflow",
            "approve",
            "00000000-0000-0000-0000-000000000001",
            "review",
        ])
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(2));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("--review"), "{error}");
}

#[test]
fn timer_start_rejects_unknown_work_unit_before_contacting_the_daemon() {
    let home = tempfile::tempdir().unwrap();
    let initialized = cli_in_home(home.path()).arg("init").output().unwrap();
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    copy_tree(&fixture(), &home.path().join(".mcbtodo/vault"));

    let result = cli_in_home(home.path())
        .args([
            "timer",
            "start",
            "--unit",
            "30000000-0000-4000-8000-000000000099",
        ])
        .output()
        .unwrap();

    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("no work unit with ID"), "{error}");
    assert!(!error.contains("contacting mcbtodo serve"), "{error}");
}

#[test]
fn reminder_creation_rejects_an_external_vault_before_writing() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let result = cli_in_home(home.path())
        .args(["--timezone", "Asia/Shanghai", "--vault"])
        .arg(external.path())
        .args([
            "vault",
            "create-reminder",
            "--title",
            "Review",
            "--schedule",
            r#"{"kind":"once","at":{"value":"2026-11-21T09:00:00+08:00","timezone":"Asia/Shanghai"}}"#,
        ])
        .output()
        .unwrap();

    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("background reminders are only supported"),
        "{error}"
    );
    assert_eq!(fs::read_dir(external.path()).unwrap().count(), 0);
}

#[test]
fn inbox_capture_and_completion_export_do_not_load_unrelated_vault_documents() {
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("unrelated.md"),
        "not valid Markdown front matter",
    )
    .unwrap();

    let captured = cli()
        .args(["--timezone", "Asia/Shanghai", "--vault"])
        .arg(&vault)
        .args(["vault", "capture-inbox", "--title", "Quick note"])
        .output()
        .unwrap();
    assert!(
        captured.status.success(),
        "{}",
        String::from_utf8_lossy(&captured.stderr)
    );
    assert!(vault.join("inbox").is_dir());

    let events = cli()
        .args(["--timezone", "Asia/Shanghai", "--vault"])
        .arg(&vault)
        .args(["vault", "completion-events"])
        .output()
        .unwrap();
    assert!(
        events.status.success(),
        "{}",
        String::from_utf8_lossy(&events.stderr)
    );
    assert!(events.stdout.is_empty());
}

#[test]
fn calendar_ical_export_preserves_date_bounds_instants_and_deadline_semantics() {
    let ical = output(query(
        &fixture(),
        &[
            "calendar",
            "export-ical",
            "--from",
            "2026-11-25",
            "--through",
            "2026-11-25",
        ],
    ));

    assert!(ical.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(ical.contains("SUMMARY:校园活动\r\n"));
    assert!(ical.contains("DTSTART;VALUE=DATE:20261125\r\n"));
    assert!(ical.contains("DTEND;VALUE=DATE:20261126\r\n"));
    assert!(ical.contains("SUMMARY:远程讨论\r\n"));
    assert!(ical.contains("DTSTART:20261125T050000Z\r\n"));
    assert!(ical.contains("DTEND:20261125T070000Z\r\n"));
    assert!(ical.contains("BEGIN:VTODO\r\n"));
    assert!(ical.contains("DUE;VALUE=DATE:20261125\r\n"));
}

#[test]
fn calendar_ical_import_publishes_supported_events_and_preserves_time_semantics() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let input = temp.path().join("import.ics");
    fs::write(
        &input,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
         BEGIN:VEVENT\r\nUID:date@example.test\r\nSUMMARY:Imported date\r\n\
         DTSTART;VALUE=DATE:20261201\r\nDTEND;VALUE=DATE:20261203\r\n\
         DESCRIPTION:First line\\nSecond line\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:time@example.test\r\nSUMMARY:Imported time\r\n\
         DTSTART;TZID=Asia/Tokyo:20261204T100000\r\n\
         DTEND;TZID=Asia/Tokyo:20261204T110000\r\nEND:VEVENT\r\n\
         END:VCALENDAR\r\n",
    )
    .unwrap();

    let imported = query(
        temp.path(),
        &["calendar", "import-ical", input.to_str().unwrap()],
    );
    assert_eq!(output(imported), "Imported 2 calendar events\n");
    output(query(temp.path(), &["validate"]));

    let date_id = mcbtodo_domain::Id::new_v5(
        &mcbtodo_domain::Id::NAMESPACE_URL,
        b"mcbtodo:ical:date@example.test",
    );
    let time_id = mcbtodo_domain::Id::new_v5(
        &mcbtodo_domain::Id::NAMESPACE_URL,
        b"mcbtodo:ical:time@example.test",
    );
    let date_path = temp.path().join(format!("calendar/{date_id}.md"));
    let date_document = fs::read_to_string(date_path).unwrap();
    assert!(
        date_document.contains("2026-12-01") && date_document.contains("2026-12-02"),
        "{date_document}"
    );
    assert!(date_document.contains("First line\nSecond line"));

    let time_path = temp.path().join(format!("calendar/{time_id}.md"));
    let time_document = fs::read_to_string(time_path).unwrap();
    assert!(time_document.contains("start: \"2026-12-04T10:00:00+09:00\""));
    assert!(time_document.contains("end: \"2026-12-04T11:00:00+09:00\""));
}

#[test]
fn calendar_ical_import_conflict_does_not_publish_any_event_in_the_batch() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let collision_id = mcbtodo_domain::Id::new_v5(
        &mcbtodo_domain::Id::NAMESPACE_URL,
        b"mcbtodo:ical:existing@example.test",
    );
    let existing_path = temp.path().join(format!("calendar/{collision_id}.md"));
    fs::write(
        &existing_path,
        format!(
            "---\nschema: mcbtodo.calendar-event/v1\nid: {collision_id}\nwhen:\n  kind: date_span\n  start: '2026-12-01'\n  through: '2026-12-01'\nrecurrence: null\navailability: busy\ntags: []\n---\n\n# Existing event\n"
        ),
    )
    .unwrap();
    let existing_bytes = fs::read(&existing_path).unwrap();
    let input = temp.path().join("conflict.ics");
    fs::write(
        &input,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
         BEGIN:VEVENT\r\nUID:new@example.test\r\nSUMMARY:Would be new\r\n\
         DTSTART;VALUE=DATE:20261202\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:existing@example.test\r\nSUMMARY:Collision\r\n\
         DTSTART;VALUE=DATE:20261203\r\nEND:VEVENT\r\n\
         END:VCALENDAR\r\n",
    )
    .unwrap();

    let result = query(
        temp.path(),
        &["calendar", "import-ical", input.to_str().unwrap()],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("already exists"));
    assert_eq!(fs::read(&existing_path).unwrap(), existing_bytes);
    let new_id = mcbtodo_domain::Id::new_v5(
        &mcbtodo_domain::Id::NAMESPACE_URL,
        b"mcbtodo:ical:new@example.test",
    );
    assert!(!temp.path().join(format!("calendar/{new_id}.md")).exists());
}

#[test]
fn renamed_file_keeps_links_and_invalid_graph_leaves_documents_untouched() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let units = temp.path().join("projects/rust-os/units");
    let renamed = units.join("spec-renamed.md");
    fs::rename(units.join("read-spec.md"), &renamed).unwrap();
    output(query(temp.path(), &["validate"]));

    let source = fs::read_to_string(&renamed).unwrap().replace(
        "status: completed",
        "status: completed\ndepends_on: [30000000-0000-4000-8000-000000000002]",
    );
    fs::write(&renamed, &source).unwrap();
    let failed = query(temp.path(), &["validate"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("cycle"));
    assert_eq!(fs::read_to_string(renamed).unwrap(), source);
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn vault_commands_create_and_schedule_work_with_dependency_checks() {
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let vault = temp.path();
    let project = "10000000-0000-4000-8000-000000000099";
    let task = "20000000-0000-4000-8000-000000000099";
    let unit = "30000000-0000-4000-8000-000000000099";
    let mapping = "30000000-0000-4000-8000-000000000002";
    let command = |args: &[&str]| {
        cli_in_home(home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(vault)
            .arg("vault")
            .args(args)
            .output()
            .unwrap()
    };
    output(command(&[
        "create-project",
        "--id",
        project,
        "--slug",
        "cli-test",
        "--title",
        "CLI project",
        "--active-from",
        "2026-11-20",
        "--active-through",
        "2027-03-01",
        "--deadline",
        "2027-03-01",
    ]));
    output(command(&[
        "capture",
        "--project",
        project,
        "--id",
        task,
        "--title",
        "CLI task",
    ]));
    output(command(&[
        "create-work-unit",
        "--project",
        project,
        "--task",
        task,
        "--id",
        unit,
        "--title",
        "CLI unit",
        "--depends-on",
        mapping,
    ]));

    let blocked = command(&["complete", "--unit", unit]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("incomplete prerequisites"));
    let unit_file = vault.join(format!("projects/cli-test/units/{unit}.md"));
    let before = fs::read(&unit_file).unwrap();
    let invalid_time = command(&[
        "create-time-block",
        "--unit",
        unit,
        "--start",
        "2026-11-20T12:00:00Z",
        "--end",
        "2026-11-20T14:00:00Z",
    ]);
    assert!(!invalid_time.status.success());
    assert!(String::from_utf8_lossy(&invalid_time.stderr).contains("offset"));
    assert_eq!(fs::read(unit_file).unwrap(), before);

    output(command(&[
        "create-time-block",
        "--unit",
        unit,
        "--start",
        "2026-11-20T12:00:00+08:00",
        "--end",
        "2026-11-20T14:00:00+08:00",
        "--availability",
        "free",
    ]));
    let observed_revision = hex::encode(Sha256::digest(
        fs::read(vault.join(format!("projects/cli-test/units/{unit}.md"))).unwrap(),
    ));
    output(command(&["complete", "--unit", mapping]));
    output(command(&["complete", "--unit", unit]));
    let json_lines = |args: &[&str]| {
        output(command(args))
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    let events = json_lines(&["completion-events"]);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["work_unit_id"], mapping);
    assert_eq!(events[1]["work_unit_id"], unit);
    assert!(events[1]["event_id"].is_string());
    let page = json_lines(&["completion-events", "--after", "0"]);
    assert_eq!(page.len(), 2);
    assert_eq!(page[0]["event"], events[0]);
    assert_eq!(page[1]["event"], events[1]);
    let origin = page[0]["origin_device_id"]
        .as_str()
        .expect("completion must record its originating installation");
    assert_eq!(uuid::Uuid::parse_str(origin).unwrap().get_version_num(), 4);
    assert_eq!(page[1]["origin_device_id"], origin);
    assert!(events[0].get("origin_device_id").is_none());
    let other_home = tempfile::tempdir().unwrap();
    let other_export = output(
        cli_in_home(other_home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(vault)
            .args(["vault", "completion-events", "--after", "0"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(other_export.lines().next().unwrap()).unwrap(),
        page[0]
    );
    assert!(!other_home.path().join(".mcbtodo").exists());
    assert_eq!(page[1]["observed_revision"], observed_revision);
    let first_sequence = page[0]["sequence"].as_i64().unwrap();
    let last_sequence = page[1]["sequence"].as_i64().unwrap();
    assert!(first_sequence > 0 && last_sequence > first_sequence);
    assert_eq!(
        json_lines(&["completion-events", "--after", &first_sequence.to_string()]),
        page[1..]
    );
    assert!(json_lines(&["completion-events", "--after", &last_sequence.to_string()]).is_empty());

    let logical = json_lines(&[
        "completion-events",
        "--after",
        &first_sequence.to_string(),
        "--logical",
    ]);
    assert_eq!(
        logical,
        vec![serde_json::json!({
            "sequence": last_sequence,
            "envelope": {
                "schema": "mcbtodo.completion-event/v1",
                "event_id": events[1]["event_id"],
                "idempotency_key": events[1]["event_id"],
                "origin_device_id": origin,
                "event_type": "work_unit.completed",
                "entity_id": unit,
                "created_at": events[1]["occurred_at"],
                "observed_revision": observed_revision,
                "payload": {
                    "project_id": events[1]["project_id"],
                    "parent_task_id": events[1]["parent_task_id"],
                    "previous_status": events[1]["previous_status"],
                    "evidence": events[1]["evidence"],
                }
            }
        })],
    );
    let other_logical = output(
        cli_in_home(other_home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(vault)
            .args(["vault", "completion-events", "--logical", "--after", "0"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(other_logical.lines().last().unwrap()).unwrap(),
        logical[0]
    );
    assert!(!other_home.path().join(".mcbtodo").exists());
    let unbounded = command(&["completion-events", "--logical"]);
    assert!(!unbounded.status.success());
    assert!(unbounded.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unbounded.stderr).contains("--after"));

    let invalid_cursor = command(&["completion-events", "--after=-1"]);
    assert!(!invalid_cursor.status.success());
    assert!(invalid_cursor.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid_cursor.stderr).contains("invalid value '-1'"));
    let calendar = output(query(vault, &["calendar", "--date", "2026-11-20"]));
    assert!(calendar.contains("block · free · CLI unit · 11-20 12:00 +08:00 → 11-20 14:00 +08:00"));
    output(query(vault, &["validate"]));
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn upgrading_completions_is_explicit_and_preserves_logical_events() {
    let home = tempfile::tempdir().unwrap();
    let vault = home.path().join("vault");
    copy_tree(&fixture(), &vault);
    let run = |args: &[&str]| {
        cli_in_home(home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(&vault)
            .arg("vault")
            .args(args)
            .output()
            .unwrap()
    };
    output(run(&[
        "complete",
        "--unit",
        "30000000-0000-4000-8000-000000000002",
    ]));
    let export = ["completion-events", "--after", "0", "--logical"];
    let original = output(run(&export));
    assert!(!original.is_empty());
    let journal = vault.join(".mcbtodo-events.sqlite3");
    rusqlite::Connection::open(&journal)
        .unwrap()
        .execute_batch(
            "DROP INDEX completion_event_identity;
             DROP INDEX completion_workflow_delivery;
             ALTER TABLE work_unit_completions DROP COLUMN trigger_workflows;
             PRAGMA user_version = 2;",
        )
        .unwrap();

    let before = fs::read(&journal).unwrap();
    let rejected = run(&export);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("upgrade-completions"));
    let report =
        |args: &[&str]| serde_json::from_str::<serde_json::Value>(&output(run(args))).unwrap();
    assert_eq!(
        report(&["upgrade-completions"]),
        serde_json::json!({"source_version": 2, "target_version": 3, "requires_upgrade": true, "applied": false}),
    );
    assert_eq!(fs::read(&journal).unwrap(), before);
    assert_eq!(
        report(&["upgrade-completions", "--apply"]),
        serde_json::json!({"source_version": 2, "target_version": 3, "requires_upgrade": true, "applied": true}),
    );
    assert_eq!(
        report(&["upgrade-completions", "--apply"]),
        serde_json::json!({"source_version": 3, "target_version": 3, "requires_upgrade": false, "applied": false}),
    );
    assert_eq!(output(run(&export)), original);
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn logical_completion_import_retries_a_partial_file_and_preserves_identity() {
    use std::{io::Write, process::Stdio};

    let source = tempfile::tempdir().unwrap();
    let source_home = tempfile::tempdir().unwrap();
    let receiver = tempfile::tempdir().unwrap();
    let receiver_home = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), source.path());
    copy_tree(&fixture(), receiver.path());
    let command = |home: &Path, vault: &Path| {
        let mut command = cli_in_home(home);
        command
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(vault)
            .arg("vault");
        command
    };
    output(
        command(source_home.path(), source.path())
            .args(["complete", "--unit", "30000000-0000-4000-8000-000000000002"])
            .output()
            .unwrap(),
    );
    let export = |home: &Path, vault: &Path| {
        let text = output(
            command(home, vault)
                .args(["completion-events", "--after", "0", "--logical"])
                .output()
                .unwrap(),
        );
        serde_json::from_str::<serde_json::Value>(&text).unwrap()
    };
    let mut record = export(source_home.path(), source.path());
    record["sequence"] = 456.into();
    let import = |input: &str| {
        let mut child = command(receiver_home.path(), receiver.path())
            .arg("import-completion-events")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let mut mismatch = record.clone();
    mismatch["envelope"]["idempotency_key"] = uuid::Uuid::new_v4().to_string().into();
    let partial = import(&format!("{record}\n{mismatch}\n"));
    assert!(!partial.status.success());
    let diagnostic = String::from_utf8_lossy(&partial.stderr);
    assert!(diagnostic.contains("line 2"));
    assert!(diagnostic.contains("idempotency_key must equal event_id"));

    let received = export(receiver_home.path(), receiver.path());
    assert_eq!(received["sequence"], 1);
    assert_eq!(received["envelope"], record["envelope"]);
    assert!(
        !receiver_home
            .path()
            .join(".mcbtodo/state/device-id")
            .exists()
    );
    let markdown = "projects/rust-os/units/translation.md";
    assert_eq!(
        fs::read(receiver.path().join(markdown)).unwrap(),
        fs::read(source.path().join(markdown)).unwrap()
    );
    assert_eq!(
        output(import(&format!("{record}\n"))).trim(),
        "Imported 0; already recorded 1"
    );

    record["envelope"]["created_at"] = "2020-01-01T00:00:00Z".into();
    let conflict = import(&format!("{record}\n"));
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("different content"));
    assert_eq!(export(receiver_home.path(), receiver.path()), received);
}

#[test]
fn vault_commands_set_and_clear_a_deadline() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let vault = temp.path();
    let unit = "30000000-0000-4000-8000-000000000001";
    let command = |args: &[&str]| {
        let args: Vec<_> = std::iter::once("vault")
            .chain(args.iter().copied())
            .collect();
        query(vault, &args)
    };

    output(command(&[
        "set-deadline",
        "--id",
        unit,
        "--date",
        "2026-12-10",
    ]));
    let date = serde_json::from_str::<Vec<serde_json::Value>>(&output(query(
        vault,
        &["calendar", "--date", "2026-12-10", "--json"],
    )))
    .unwrap();
    assert!(date.iter().any(|entry| {
        entry["kind"] == "deadline" && entry["id"] == unit && entry["busy"] == false
    }));

    output(command(&["clear-deadline", "--id", unit]));
    let date = serde_json::from_str::<Vec<serde_json::Value>>(&output(query(
        vault,
        &["calendar", "--date", "2026-12-10", "--json"],
    )))
    .unwrap();
    assert!(
        !date
            .iter()
            .any(|entry| entry["kind"] == "deadline" && entry["id"] == unit)
    );
    output(query(vault, &["validate"]));
}

#[test]
fn vault_command_creates_a_targeted_recurring_reminder() {
    let home = tempfile::tempdir().unwrap();
    let initialized = cli_in_home(home.path()).arg("init").output().unwrap();
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    let vault = home.path().join(".mcbtodo/vault");
    copy_tree(&fixture(), &vault);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(home.path().join(".mcbtodo"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let run = |args: &[&str]| {
        cli_in_home(home.path())
            .args(["--timezone", "Asia/Shanghai", "--vault"])
            .arg(&vault)
            .args(args)
            .output()
            .unwrap()
    };
    let schedule = r#"{"kind":"recurring","rule":{"start":"2026-11-21","time":"09:00:00","timezone":"Asia/Shanghai","frequency":"weekly","interval":1,"dst":{"gap":"skip","fold":"earlier"}}}"#;
    output(run(&[
        "vault",
        "create-reminder",
        "--title",
        "Weekly review",
        "--target",
        "20000000-0000-4000-8000-000000000001",
        "--schedule",
        schedule,
    ]));
    let reminders = vault.join("reminders");
    let path = fs::read_dir(reminders)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let source = fs::read_to_string(path).unwrap();
    assert!(source.contains("schema: mcbtodo.reminder/v1"));
    assert!(source.contains("Weekly review"));
    assert!(source.contains("frequency: weekly"));
    output(run(&["validate"]));
}

#[test]
fn inbox_capture_list_and_triage_are_a_complete_cli_workflow() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), temp.path());
    let id = "90000000-0000-4000-8000-000000000001";
    output(query(
        temp.path(),
        &[
            "vault",
            "capture-inbox",
            "--id",
            id,
            "--title",
            "Unsorted thought",
            "--body",
            "Keep these notes",
            "--tag",
            "idea",
        ],
    ));
    let listed = output(query(temp.path(), &["vault", "list-inbox"]));
    assert!(listed.contains("Unsorted thought"));
    assert!(listed.contains(id));
    let entry: serde_json::Value = serde_json::from_str(listed.lines().next().unwrap()).unwrap();
    assert_eq!(entry["id"], id);
    assert_eq!(entry["title"], "Unsorted thought");
    assert_eq!(entry["tags"], serde_json::json!(["idea"]));
    assert!(
        entry["revision"]
            .as_str()
            .is_some_and(|revision| revision.len() == 64)
    );
    output(query(
        temp.path(),
        &[
            "vault",
            "triage-inbox",
            "--id",
            id,
            "--project",
            "10000000-0000-4000-8000-000000000001",
        ],
    ));
    let path = temp.path().join(format!("inbox/{id}.md"));
    let source = fs::read_to_string(path).unwrap();
    assert!(source.contains("project_id: 10000000-0000-4000-8000-000000000001"));
    assert!(source.ends_with("Keep these notes"));
    let project_tasks = temp.path().join("projects/rust-os/tasks");
    let task_sources = fs::read_dir(project_tasks)
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>();
    let converted = task_sources
        .iter()
        .filter(|source| source.contains("# Unsorted thought"))
        .collect::<Vec<_>>();
    assert_eq!(converted.len(), 1);
    assert!(converted[0].ends_with("Keep these notes"));
    output(query(temp.path(), &["validate"]));
}

#[test]
fn init_uses_the_requested_home_layout_and_preserves_config() {
    let temp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| cli_in_home(temp.path()).args(args).output().unwrap();
    output(run(&["init"]));
    let config = temp.path().join(".config/mcbtodo/config.toml");
    assert!(temp.path().join(".mcbtodo/vault").is_dir());
    assert!(temp.path().join(".mcbtodo/state").is_dir());
    fs::write(&config, "timezone = \"Asia/Shanghai\"\n").unwrap();
    output(run(&["init"]));
    assert_eq!(
        fs::read_to_string(config).unwrap(),
        "timezone = \"Asia/Shanghai\"\n"
    );
    assert!(output(run(&["validate"])).contains("Asia/Shanghai"));
}

#[test]
fn explicit_tui_start_initializes_a_fresh_home_without_building_the_daemon() {
    let home = tempfile::tempdir().unwrap();
    let result = cli_in_home(home.path()).arg("tui").output().unwrap();

    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("the TUI requires an interactive terminal"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(home.path().join(".config/mcbtodo/config.toml").is_file());
    assert!(home.path().join(".mcbtodo/state").is_dir());
    assert!(home.path().join(".mcbtodo/vault").is_dir());
}

#[test]
fn explicit_external_tui_does_not_initialize_the_default_home() {
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let result = cli_in_home(home.path())
        .args(["--vault"])
        .arg(external.path())
        .arg("tui")
        .output()
        .unwrap();

    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("the TUI requires an interactive terminal"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!home.path().join(".config/mcbtodo").exists());
    assert!(!home.path().join(".mcbtodo").exists());
}

#[cfg(not(target_os = "linux"))]
#[test]
fn doctor_reports_unsupported_linux_capabilities() {
    let home = tempfile::tempdir().unwrap();
    let result = cli_in_home(home.path())
        .arg("--vault")
        .arg(fixture())
        .args(["--timezone", "Asia/Shanghai", "doctor", "--json"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_str(&output(result)).unwrap();
    assert_eq!(report["ok"], true);
    let checks = report["checks"].as_array().unwrap();
    for id in [
        "daemon",
        "agent_policy",
        "agent_codex",
        "sandbox_bubblewrap",
        "sandbox_bash",
        "sandbox_nushell",
        "notification_desktop",
        "systemd_systemctl",
    ] {
        let capability = checks
            .iter()
            .find(|check| check["id"] == id)
            .unwrap_or_else(|| panic!("missing check: {id}"));
        assert_eq!(capability["status"], "unsupported", "{id}");
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn windows_unsupported_workspace_operations_fail_without_creating_state() {
    let home = tempfile::tempdir().unwrap();
    let destination = home.path().join("destination");
    let backup = cli_in_home(home.path())
        .arg("backup")
        .arg(&destination)
        .output()
        .unwrap();
    let restore = cli_in_home(home.path())
        .arg("restore")
        .arg(home.path().join("unused-source"))
        .arg(&destination)
        .output()
        .unwrap();
    let proposal = cli_in_home(home.path())
        .arg("--vault")
        .arg(fixture())
        .args(["--timezone", "Asia/Shanghai", "proposal", "list"])
        .output()
        .unwrap();
    for (result, message) in [
        (backup, "Markdown backup is unavailable on this platform"),
        (restore, "expected exactly one supported backup manifest"),
        (
            proposal,
            "the private proposal queue is unavailable on this platform",
        ),
    ] {
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{stderr}");
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[cfg(any(unix, windows))]
#[test]
fn portable_sqlite_transfer_uses_the_selected_root_and_cannot_overwrite() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let invoke = |args: &[&str]| {
        cli_in_home(home.path())
            .current_dir(home.path())
            .env_remove("MCB_VAULT")
            .env_remove("MCB_SESSION")
            .args(args)
            .output()
    };
    let json = |args: &[&str]| -> anyhow::Result<serde_json::Value> {
        let result = invoke(args)?;
        anyhow::ensure!(result.status.success(), "{args:?}: {result:?}");
        Ok(serde_json::from_slice(&result.stdout)?)
    };
    json(&["--vault", "source", "workspace", "init", "Test"])?;
    let added = json(&["--vault", "source", "add", "Original", "--json"])?;
    let backup = json(&["--vault", "source", "backup", "snapshot"])?;
    let verify = ["backup", "--verify", "snapshot"];
    assert_eq!(backup["cursor"], added["cursor"]);
    assert_eq!(json(&verify)?, backup);
    let restore = ["restore", "snapshot", "destination"];
    let restored = json(&restore)?;
    assert_eq!(restored["snapshot"], backup);
    assert_eq!(restored["head"]["root"], added["cursor"]["root"]);
    assert_ne!(restored["head"]["epoch"], added["cursor"]["epoch"]);
    let id = added["request_id"].as_str().expect("added request");
    assert_eq!(
        json(&["--vault", "destination", "workspace", "receipt", id])?,
        added
    );
    // The desktop migration review uses these same queries before selecting a copy.
    let me = json(&["--vault", "destination", "whoami"])?;
    assert_eq!(me["cursor"], restored["head"]);
    assert_eq!(me["user"]["owner"], true);
    assert_eq!(
        json(&["--vault", "destination", "user", "list"])?,
        serde_json::json!([me["user"]])
    );
    assert_eq!(
        json(&["--vault", "destination", "session", "list"])?,
        serde_json::json!([])
    );
    let grants = json(&["--vault", "destination", "grants"])?;
    let grants = grants.as_array().expect("management grants");
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0]["revoked"], false);
    assert_eq!(grants[0]["scope"], me["cursor"]["root"]);
    let audit = json(&[
        "--vault",
        "destination",
        "audit",
        "--after",
        "0",
        "--limit",
        "100",
    ])?;
    assert!(audit.as_array().expect("audit receipts").contains(&added));
    for action in ["grants", "whoami", "audit"] {
        let failed = invoke(&["--vault", "destination", "--prepare", action])?;
        assert!(!failed.status.success() && failed.stdout.is_empty());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("--prepare requires"));
    }
    assert_eq!(
        json(&["--vault", "destination", "workspace", "head"])?,
        restored["head"]
    );
    let done = json(&["--vault", "destination", "done", "Original", "--json"])?;
    assert_eq!(done["completed"], added["created"]);
    for args in [
        restore,
        ["upgrade", "source", "destination"],
        ["restore", "snapshot", "source"],
    ] {
        let failed = invoke(&args)?;
        assert!(
            !failed.status.success() && failed.stdout.is_empty(),
            "{args:?}"
        );
    }
    assert_eq!(
        json(&["--vault", "destination", "workspace", "head"])?,
        done["cursor"]
    );
    assert_eq!(
        json(&["--vault", "source", "workspace", "head"])?,
        added["cursor"]
    );
    assert_eq!(json(&verify)?, backup);
    fs::write(home.path().join("snapshot/mcbtodo-backup-v2.json"), b"{}")?;
    let mixed = invoke(&["restore", "snapshot", "mixed"])?;
    assert!(!mixed.status.success() && !home.path().join("mixed").try_exists()?);
    assert!(String::from_utf8_lossy(&mixed.stderr).contains("exactly one supported backup"));
    Ok(())
}
