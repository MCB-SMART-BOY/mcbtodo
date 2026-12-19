use super::*;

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
