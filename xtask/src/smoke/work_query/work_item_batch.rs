use super::{
    work_item_edit::{CHILD, PLAN, SHARED, TASK, args, patch_args, search, tui},
    *,
};

const DONE: &str = "46000000-0000-4000-8000-000000000004";
const ARCHIVED: &str = "46000000-0000-4000-8000-000000000006";
const PAST_DATE: &str = "46000000-0000-4000-8000-00000000000a";
const ACROSS_MIDNIGHT: &str = "46000000-0000-4000-8000-00000000000c";
const PARENT: &str = "46000000-0000-4000-8000-000000000010";
const PROJECT: &str = "46000000-0000-4000-8000-000000000064";
const PATCH: &str = r#"{"operation":"patch","patch":{"priority":"urgent"}}"#;
const PATCH_HIGH: &str = r#"{"operation":"patch","patch":{"priority":"high"}}"#;
const RESTORE: &str = r#"{"operation":"status","status":"todo"}"#;
const EVIDENCE: &str = "evidence: [{run_id: 70000000-0000-4000-8000-000000000001, step_index: 9}]";

pub(super) fn exercise(bin_dir: &Path, fixture: &Path) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: temp.path().join("home"),
    };
    fs::create_dir(&smoke.home)?;
    let paths = smoke.paths();
    paths.initialize()?;
    fs::write(paths.config_path(), "timezone = \"UTC\"\n")?;
    let default_vault = paths.vault_root();
    let external = temp.path().join("external");
    fs::create_dir(&external)?;
    for root in [&default_vault, &external] {
        copy_fixture(fixture, root)?;
        let done = native(root, DONE);
        let source = fs::read_to_string(&done)?.replace(
            "status: completed\n",
            &format!("status: completed\n{EVIDENCE}\ndepends_on: [{SHARED}]\n"),
        );
        fs::write(done, format!("{source}\nHandwritten recovery evidence.\n"))?;
    }
    let mut daemon = smoke.start_daemon()?;
    for route in [Some(external.as_path()), None] {
        let root = route.unwrap_or(&default_vault);
        let cli = BatchCli {
            smoke: &smoke,
            route,
            page: temp.path().join("page.json"),
            preview: temp.path().join("preview.json"),
        };
        let label = if route.is_some() {
            "external"
        } else {
            "daemon"
        };
        let prior = documents(root)?;
        let page = search(&smoke, route, "Shared title")?;
        let rejected = cli.review(&page, &[SHARED, TASK], r#"{"operation":"patch","patch":{"title":"Partial title","plan":{"operation":"clear"}}}"#, 1)?;
        ensure!(rejected["review"]["approval"].is_null());
        ensure!(
            rejected["review"]["rows"][0]["error"]
                .as_str()
                .unwrap()
                .contains("planned time")
        );
        ensure!(documents(root)? == prior);
        let preview = cli.review(&page, &[SHARED, TASK], PATCH, 0)?;
        ensure!(
            preview["review"]["rows"][0]["id"] == TASK
                && preview["review"]["rows"][1]["id"] == SHARED
        );
        ensure!(preview["review"]["rows"][0]["property_changes"][0]["field"] == "priority");
        ensure!(documents(root)? == prior);

        let (mut process, mut master, mut screen) = open_query(
            tui(&smoke, route),
            TERMINAL_SIZE,
            "work-search Shared title",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, SHARED)?;
        master.write_all(b" j ")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "2 marked")?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            r#"work-batch patch {"priority":"urgent"}"#,
        )?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Batch preview · 2 selected",
        )?;
        let contents = screen.screen().contents();
        ensure!(
            contents.contains(TASK) && contents.contains(SHARED) && contents.contains("priority")
        );
        println!("Batch {label} marked preview, before any document write\n{contents}");
        ensure!(documents(root)? == prior);
        master.write_all(b"\x1b")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch cancelled")?;
        ensure!(documents(root)? == prior);
        println!(
            "Batch {label} PTY cancelled\n{}",
            screen.screen().contents()
        );

        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            r#"work-batch patch {"priority":"urgent"}"#,
        )?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Batch preview · 2 selected",
        )?;
        let revision = page["groups"][0]["rows"][1]["revision"]
            .as_str()
            .context("native revision")?;
        smoke.cli(&patch_args(
            route,
            SHARED,
            revision,
            r#"{"tags":["concurrent-winner"]}"#,
        )?)?;
        let won = documents(root)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch conflict")?;
        let contents = screen.screen().contents();
        ensure!(contents.contains(SHARED) && contents.contains("revision"));
        ensure!(documents(root)? == won);
        println!("Batch {label} PTY concurrent stale\n{contents}");
        let stale = cli.confirm(1)?;
        ensure!(stale["result"] == "rejected" && stale["review"]["rows"][1]["id"] == SHARED);
        ensure!(
            stale["review"]["rows"][1]["current_revision"]
                != stale["review"]["rows"][1]["displayed_revision"]
        );
        ensure!(documents(root)? == won);
        finish_pty(&mut process, &mut master)?;

        let fresh = search(&smoke, route, "Shared title")?;
        cli.review(&fresh, &[TASK, SHARED], PATCH, 0)?;
        let receipt = cli.confirm(0)?;
        for (index, id) in [TASK, SHARED].iter().enumerate() {
            ensure!(
                receipt["outcomes"][index][0] == *id
                    && receipt["outcomes"][index][1]["state"] == "published"
            );
        }
        let after = search(&smoke, route, "Shared title")?;
        let rows = after["groups"][0]["rows"]
            .as_array()
            .context("patched rows")?;
        for (index, row) in rows.iter().enumerate() {
            ensure!(
                row["priority"] == "urgent"
                    && row["revision"] == receipt["outcomes"][index][1]["revision"]
            );
        }
        ensure!(rows[1]["tags"] == json!(["concurrent-winner"]));
        ensure!(
            fs::read_to_string(root.join("projects/inquiry/tasks/a.md"))?
                .contains("mcbtodo.task/v1")
        );
        println!("Batch {label} CLI stale=1 then fresh mixed retry=0 {receipt}");

        let parent = search(&smoke, route, "Cancelled ancestor 16")?;
        let before_move = documents(root)?;
        let cycle = cli.review(&parent, &[PARENT], &move_to("parent", CHILD), 1)?;
        ensure!(
            cycle["review"]["rows"][0]["error"]
                .as_str()
                .unwrap()
                .contains("cycle")
        );
        let wrong = cli.review(&parent, &[PARENT], &move_to("project", SHARED), 1)?;
        ensure!(
            wrong["review"]["rows"][0]["error"]
                .as_str()
                .unwrap()
                .contains("project")
        );
        ensure!(documents(root)? == before_move);
        let child_before = fs::read(native(root, CHILD))?;
        let (mut process, mut master, mut screen) = open_query(
            tui(&smoke, route),
            TERMINAL_SIZE,
            "work-search Cancelled ancestor 16",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, PARENT)?;
        master.write_all(b" ")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "1 marked")?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            "work-batch move independent",
        )?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "descendants change Project or depth",
        )?;
        let contents = screen.screen().contents();
        ensure!(contents.contains(PARENT) && contents.contains(PROJECT));
        println!("Batch {label} PTY subtree move preview\n{contents}");
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch finished")?;
        println!(
            "Batch {label} PTY move receipt\n{}",
            screen.screen().contents()
        );
        finish_pty(&mut process, &mut master)?;
        let child = search(&smoke, route, "Deep child")?;
        let child = &child["groups"][0]["rows"][0];
        ensure!(
            child["id"] == CHILD && child["parent_id"] == PARENT && child["project_id"].is_null()
        );
        ensure!(fs::read(native(root, CHILD))? == child_before);
        let plan = search(&smoke, route, "Later plan")?;
        let movement = cli.review(&plan, &[PLAN], &move_to("project", PROJECT), 0)?;
        ensure!(movement["review"]["rows"][0]["after"]["project_id"] == PROJECT);
        cli.confirm(0)?;
        let moved = search(&smoke, route, "Later plan")?;
        ensure!(moved["groups"][0]["rows"][0]["project_id"] == PROJECT);

        let original = fs::read_to_string(native(root, DONE))?;
        let (mut process, mut master, mut screen) =
            open_query(tui(&smoke, route), TERMINAL_SIZE, "work-search Done item")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, DONE)?;
        master.write_all(b" ")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "1 marked")?;
        enter_command(&mut process, &mut master, &mut screen, "work-batch restore")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Status completed → todo",
        )?;
        println!(
            "Batch {label} fresh PTY recovery preview\n{}",
            screen.screen().contents()
        );
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch finished")?;
        finish_pty(&mut process, &mut master)?;
        let recovery = search(&smoke, route, "Done item")?;
        let row = &recovery["groups"][0]["rows"][0];
        ensure!(row["id"] == DONE && row["status"] == "todo");
        let restored = fs::read_to_string(native(root, DONE))?;
        let (history, remaining) = restored
            .strip_prefix("---\n# mcbtodo completion-history/v1 ")
            .and_then(|rest| rest.split_once('\n'))
            .context("batch restore must record the native WorkItem's reopening")?;
        let entry: Value = serde_json::from_str(history)?;
        ensure!(entry["kind"] == "reopened");
        chrono::DateTime::parse_from_rfc3339(
            entry["recorded_at"].as_str().context("reopening time")?,
        )?;
        ensure!(
            format!("---\n{remaining}") == original.replace("status: completed", "status: todo"),
            "batch restore must preserve the other document bytes"
        );

        // Reopen a fresh PTY to verify the persisted recovered status is visible.
        let (mut process, mut master, mut screen) =
            open_query(tui(&smoke, route), TERMINAL_SIZE, "work-search Done item")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Todo")?;
        let reopened = screen.screen().contents();
        ensure!(reopened.contains(DONE) && reopened.contains("Done item"));
        println!("Batch {label} reopened PTY after recovery\n{reopened}");
        finish_pty(&mut process, &mut master)?;

        // Also undo cancellation on the moved native item and reject mutating an archived item.
        let cancelled_before = fs::read_to_string(native(root, PARENT))?;
        let cancelled_page = search(&smoke, route, "Cancelled ancestor 16")?;
        cli.review(&cancelled_page, &[PARENT], RESTORE, 0)?;
        cli.confirm(0)?;
        ensure!(
            fs::read_to_string(native(root, PARENT))?
                == cancelled_before.replace("status: cancelled", "status: todo")
        );
        let archived_page = search(&smoke, route, "Archived task")?;
        let before_archived = documents(root)?;
        let archived_rejected = cli.review(&archived_page, &[ARCHIVED], PATCH, 1)?;
        ensure!(archived_rejected["review"]["approval"].is_null());
        ensure!(documents(root)? == before_archived);
        println!(
            "Batch {label} recovery persisted status={} UUID={DONE}, cancelled={PARENT} reopened, archived rejected, Evidence/dependency/body byte-exact",
            row["status"]
        );

        // Cross-filter multi-select: mark item A in Filter A ("Past date"), switch to disjoint
        // Filter B ("Across midnight"), verify visible hidden-mark count & clear entry, preview
        // both UUIDs + observed revisions + diffs, prove external edit to hidden item A causes
        // zero writes on confirm, clear marks, then re-mark across A/B and publish both!
        let page_a = search(&smoke, route, "Past date")?;
        let page_b = search(&smoke, route, "Across midnight")?;
        let rev_a = page_a["groups"][0]["rows"][0]["revision"]
            .as_str()
            .context("Past date revision")?;
        let rev_b = page_b["groups"][0]["rows"][0]["revision"]
            .as_str()
            .context("Across midnight revision")?;
        let before_cross = documents(root)?;

        // Also prove CLI cross-filter batch-preview accepts multiple --query-page snapshots.
        let cli_cross = cli.review_pages(
            &[&page_a, &page_b],
            &[PAST_DATE, ACROSS_MIDNIGHT],
            PATCH_HIGH,
            0,
        )?;
        ensure!(
            cli_cross["review"]["rows"][0]["id"] == PAST_DATE
                && cli_cross["review"]["rows"][0]["displayed_revision"] == rev_a
                && cli_cross["review"]["rows"][1]["id"] == ACROSS_MIDNIGHT
                && cli_cross["review"]["rows"][1]["displayed_revision"] == rev_b
        );
        ensure!(documents(root)? == before_cross);

        let (mut process, mut master, mut screen) =
            open_query(tui(&smoke, route), TERMINAL_SIZE, "work-search Past date")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, PAST_DATE)?;
        master.write_all(b" ")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "1 marked")?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            "work-search Across midnight",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, ACROSS_MIDNIGHT)?;
        let filter_b_screen = screen.screen().contents();
        ensure!(
            filter_b_screen.contains("1 marked (1 hidden)")
                && filter_b_screen.contains("c clear")
                && !filter_b_screen.contains(PAST_DATE),
            "expected hidden mark count and clear hint on Filter B:\n{filter_b_screen}"
        );
        master.write_all(b" ")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "2 marked (1 hidden)",
        )?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            r#"work-batch patch {"priority":"high"}"#,
        )?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Batch preview · 2 selected",
        )?;
        let preview_screen = screen.screen().contents();
        ensure!(
            preview_screen.contains(PAST_DATE)
                && preview_screen.contains(ACROSS_MIDNIGHT)
                && preview_screen.contains(rev_a)
                && preview_screen.contains(rev_b)
                && preview_screen.contains("priority"),
            "cross-filter preview missing UUID/revision/diff:\n{preview_screen}"
        );
        ensure!(documents(root)? == before_cross);
        println!("Batch {label} cross-filter PTY preview\n{preview_screen}");

        // External edit to hidden item A while PTY holds the preview -> confirm writes ZERO files.
        smoke.cli(&patch_args(
            route,
            PAST_DATE,
            rev_a,
            r#"{"tags":["hidden-winner"]}"#,
        )?)?;
        let after_hidden_edit = documents(root)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch conflict")?;
        let conflict_screen = screen.screen().contents();
        ensure!(
            conflict_screen.contains(PAST_DATE)
                && conflict_screen.contains(rev_a)
                && conflict_screen.contains("Current revision"),
            "cross-filter hidden conflict missing details:\n{conflict_screen}"
        );
        ensure!(documents(root)? == after_hidden_edit);
        println!("Batch {label} cross-filter PTY hidden stale=0 writes\n{conflict_screen}");

        // Dismiss receipt, clear marks via 'c', and verify fresh cross-filter A/B publish succeeds.
        master.write_all(b"\x1b")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "2 marked (1 hidden)",
        )?;
        master.write_all(b"c")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Cleared 2 marked WorkItems",
        )?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            "work-search Past date",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, PAST_DATE)?;
        master.write_all(b" ")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "1 marked")?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            "work-search Across midnight",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, ACROSS_MIDNIGHT)?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "1 marked (1 hidden)",
        )?;
        master.write_all(b" ")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "2 marked (1 hidden)",
        )?;
        enter_command(
            &mut process,
            &mut master,
            &mut screen,
            r#"work-batch patch {"priority":"high"}"#,
        )?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Batch preview · 2 selected",
        )?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Batch finished")?;
        let cross_receipt = screen.screen().contents();
        ensure!(
            cross_receipt.contains(PAST_DATE)
                && cross_receipt.contains(ACROSS_MIDNIGHT)
                && cross_receipt.contains("Published"),
            "cross-filter publish receipt incomplete:\n{cross_receipt}"
        );
        println!("Batch {label} cross-filter PTY published A+B\n{cross_receipt}");
        finish_pty(&mut process, &mut master)?;

        let final_a = search(&smoke, route, "Past date")?;
        let final_b = search(&smoke, route, "Across midnight")?;
        ensure!(
            final_a["groups"][0]["rows"][0]["priority"] == "high"
                && final_a["groups"][0]["rows"][0]["tags"] == json!(["hidden-winner"])
                && final_b["groups"][0]["rows"][0]["priority"] == "high"
        );
        println!(
            "Batch {label} cross-filter verified: A={PAST_DATE} (hidden-winner retained) + B={ACROSS_MIDNIGHT} priority=high"
        );
    }
    daemon.stop()?;
    Ok(())
}

fn move_to(kind: &str, id: &str) -> String {
    json!({"operation":"move","destination":{"kind":kind,"id":id}}).to_string()
}

fn native(root: &Path, id: &str) -> PathBuf {
    root.join(format!("work-items/{id}.md"))
}

fn documents(root: &Path) -> Result<BTreeMap<PathBuf, Option<[u8; 32]>>> {
    Ok(fingerprint(root)?
        .into_iter()
        .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "md"))
        .collect())
}

struct BatchCli<'a> {
    smoke: &'a Smoke<'a>,
    route: Option<&'a Path>,
    page: PathBuf,
    preview: PathBuf,
}

impl BatchCli<'_> {
    fn review(&self, page: &Value, ids: &[&str], change: &str, code: i32) -> Result<Value> {
        self.review_pages(&[page], ids, change, code)
    }

    fn review_pages(
        &self,
        pages: &[&Value],
        ids: &[&str],
        change: &str,
        code: i32,
    ) -> Result<Value> {
        let mut page_files = Vec::with_capacity(pages.len());
        for (index, page) in pages.iter().enumerate() {
            let path = if index == 0 {
                self.page.clone()
            } else {
                self.page.with_file_name(format!("page-{index}.json"))
            };
            fs::write(&path, serde_json::to_vec(page)?)?;
            page_files.push(path);
        }
        let mut argv = args(self.route)?;
        argv.extend([
            "--timezone",
            "UTC",
            "vault",
            "work-item",
            "batch-preview",
            "--change-json",
            change,
        ]);
        for path in &page_files {
            argv.extend(["--query-page", path_arg(path)?]);
        }
        for id in ids {
            argv.extend(["--select", id]);
        }
        let preview = self.run(&argv, code)?;
        if code == 0 {
            fs::write(&self.preview, serde_json::to_vec(&preview)?)?;
        }
        Ok(preview)
    }

    fn confirm(&self, code: i32) -> Result<Value> {
        let mut argv = args(self.route)?;
        argv.extend([
            "--timezone",
            "UTC",
            "vault",
            "work-item",
            "batch-confirm",
            "--preview",
            path_arg(&self.preview)?,
        ]);
        self.run(&argv, code)
    }

    fn run(&self, args: &[&str], expected: i32) -> Result<Value> {
        let output = self.smoke.command("mcbtodo").args(args).output()?;
        ensure!(
            output.status.code() == Some(expected),
            "{args:?} returned {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout)
            .with_context(|| format!("{args:?}: {}", String::from_utf8_lossy(&output.stderr)))
    }
}
