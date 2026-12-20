use super::*;

pub(super) fn exercise_proposal_review_conflicts(root: &Path, bin_dir: &Path) -> Result<()> {
    let mut failures = Vec::new();
    for (approve, change_at_prompt, keys) in [
        (true, false, "a"),
        (true, false, ":proposal approve\r"),
        (true, true, "a"),
        (true, true, ":proposal approve\r"),
        (false, false, "x"),
        (false, false, ":proposal reject\r"),
    ] {
        let timing = if change_at_prompt {
            "during confirmation"
        } else {
            "after showing detail"
        };
        match proposal_review_conflict(root, bin_dir, approve, change_at_prompt, keys) {
            Ok(()) => println!("Proposal review passed for {keys:?} with a change {timing}"),
            Err(error) => failures.push(format!("{keys:?}, change {timing}: {error:#}")),
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

fn proposal_review_conflict(
    root: &Path,
    bin_dir: &Path,
    approve: bool,
    change_at_prompt: bool,
    keys: &str,
) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: home.path().to_owned(),
    };
    let paths = smoke.paths();
    paths.initialize()?;
    let relative = "projects/rust-os/project.md";
    let source = paths.vault_root().join(relative);
    let project = source.parent().context("fixture project directory")?;
    fs::create_dir_all(project)?;
    fs::copy(root.join("tests/fixtures/vault").join(relative), &source)?;
    let original = fs::read(&source)?;
    let queued = smoke.mcp_call(
        "propose_capture_task",
        json!({"project_id": RUST_OS_PROJECT, "title": "Reviewed task", "body": "Fixture body."}),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let directory = paths.proposals_dir();
    let proposal_path = directory.join(format!("{id}.json"));
    let mut changed: Value = serde_json::from_slice(&fs::read(&proposal_path)?)?;
    let result_id = changed["result_id"].as_str().context("result UUID")?;
    let target = project.join("tasks").join(format!("{result_id}.md"));
    changed["operation"]["title"] = json!("Replacement task");
    let replacement = serde_json::to_vec(&changed)?;
    let replace_record = || -> Result<()> {
        let _lock = fs::OpenOptions::new()
            .write(true)
            .open(directory.join(".lock"))?;
        _lock.lock()?;
        fs::write(&proposal_path, &replacement)?;
        Ok(())
    };

    let mut command = smoke.command("mcbtodo");
    command.args(["--timezone", "UTC", "tui", "--date", "2026-11-20"]);
    let (mut child, mut master) = Smoke::terminal(command, TERMINAL_SIZE)?;
    let mut terminal = TERMINAL_SIZE.parser();
    let mut wait = |master: &mut fs::File, marker| {
        wait_for_terminal_marker(&mut child, master, &mut terminal, marker)
    };
    wait(&mut master, "Month")?;
    master.write_all(b":proposals\r")?;
    wait(&mut master, "Enter review")?;
    master.write_all(b"\r")?;
    wait(&mut master, "a approve")?;
    wait(&mut master, "Reviewed task")?;
    if !change_at_prompt {
        replace_record()?;
    }
    master.write_all(keys.as_bytes())?;
    if approve {
        wait(&mut master, "Type 'apply' to confirm: ")?;
        if change_at_prompt {
            replace_record()?;
        }
        master.write_all(b"apply\n")?;
    }
    let expected = "Enter to review again";
    poll("proposal decision result", || {
        let mut chunk = Vec::new();
        read_terminal(&mut master, &mut chunk)?;
        terminal.process(&chunk);
        let screen = terminal.screen().contents();
        Ok([
            expected,
            "Applied proposal",
            "Rejected proposal",
            "proposal changed during review",
        ]
        .iter()
        .any(|marker| screen.contains(marker)))
    })?;
    let after: Value = serde_json::from_slice(&fs::read(&proposal_path)?)?;
    ensure!(
        fs::read(&proposal_path)? == replacement
            && fs::read_dir(&directory)?.count() == 2
            && fs::read(&source)? == original
            && fs::read_dir(project)?.count() == 1,
        "stale decision changed the queue or Vault (status {}, task created {})",
        after["status"],
        target.exists()
    );
    let feedback = terminal.screen().contents();
    ensure!(
        feedback.contains(expected),
        "Missing review prompt:\n{feedback}"
    );

    master.write_all(b"\r")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "Replacement task")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "a approve")?;
    master.write_all(keys.as_bytes())?;
    if approve {
        wait_for_terminal_marker(
            &mut child,
            &mut master,
            &mut terminal,
            "Type 'apply' to confirm: ",
        )?;
        master.write_all(b"apply\n")?;
    }
    wait_for_terminal_marker(
        &mut child,
        &mut master,
        &mut terminal,
        if approve {
            "Applied proposal"
        } else {
            "Rejected proposal"
        },
    )?;
    let receipt = smoke.json(&["proposal", "show", id])?;
    if approve {
        ensure!(
            receipt["status"] == "applied"
                && fs::read_to_string(&target)?.contains("Replacement task"),
            "the current review did not apply the replacement task"
        );
    } else {
        ensure!(
            receipt["status"] == "rejected" && fs::read_dir(project)?.count() == 1,
            "the current review did not reject the replacement without a Vault write"
        );
    }
    master.write_all(b"\x1b")?;
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "NORMAL")?;
    master.write_all(b"q")?;
    poll("TUI exit after proposal review", || {
        let Some(status) = child.0.try_wait()? else {
            return Ok(false);
        };
        ensure!(status.success(), "TUI exited with {status}");
        Ok(true)
    })
}

pub(super) fn exercise_proposal_registry_menu(
    root: &Path,
    bin_dir: &Path,
    connected: bool,
) -> Result<()> {
    const F4: &str = "\x1bOS";
    const TITLE: &str = "提案 Café";
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let paths = smoke.paths();
    let vault = if connected {
        paths.vault_root()
    } else {
        let external = home.path().join("explicit-vault");
        fs::create_dir(&external)?;
        copy_fixture(&root.join("tests/fixtures/vault"), &external)?;
        fs::write(paths.config_path(), "tui_theme = \"high-contrast\"\n")?;
        fs::write(
            paths.keymap_path(),
            "[keys.normal]\n'空' = 'menu.space'\n'；' = 'command.open'\n",
        )?;
        external
    };
    let client = || {
        let mut command = smoke.command("mcbtodo");
        if !connected {
            command.arg("--vault").arg(&vault);
        }
        command
    };
    let queued = Smoke::mcp_call_with(
        client(),
        "propose_capture_task",
        json!({"project_id": RUST_OS_PROJECT, "title": TITLE, "body": "Registry smoke fixture."}),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let mut command = client();
    command.env_remove("NO_COLOR");
    let (_daemon, size, label) = if connected {
        command.env("NO_COLOR", "1");
        (
            Some(smoke.start_daemon()?),
            TerminalSize {
                rows: NonZeroU16::new(8).unwrap(),
                columns: NonZeroU16::new(28).unwrap(),
            },
            "connected 28×8 NO_COLOR",
        )
    } else {
        (
            None,
            TERMINAL_SIZE,
            "explicit Vault 100×30 high contrast with Unicode keymap",
        )
    };

    let original = work_query::fingerprint(&vault)?;
    let mut tui = Terminal::open_command(command, size)?;
    tui.step("", "Month")?;
    if connected {
        tui.step(" ", "Actions")?;
    } else {
        tui.step(
            "；proposal approve\r",
            "Open the proposal list with :proposals first",
        )?;
        tui.step("空", "a AI proposals")?;
    }
    tui.step("a", "Enter review")?;
    let list_menu = tui.step(F4, "Refresh proposals")?;
    ensure!(list_menu.contains("Enter run  Esc back"), "{list_menu}");
    if !connected {
        ensure!(
            tui.screen.screen().cell(2, 0).is_some_and(|cell| {
                cell.contents() == "┌" && cell.fgcolor() == vt100::Color::Idx(15)
            }),
            "Proposal actions lost the high-contrast border:\n{list_menu}"
        );
    }
    tui.step("\r", "Enter review")?;
    tui.step(F4, "Review proposal")?;
    tui.step("j\r", "AI proposal")?;
    let detail_menu = tui.step(F4, "Approve proposal")?;
    ensure!(
        detail_menu.contains("Reject proposal"),
        "pending Proposal actions lost rejection:\n{detail_menu}"
    );
    tui.step("\x1b", "AI proposal")?;
    ensure!(
        work_query::fingerprint(&vault)? == original,
        "opening, refreshing, reviewing or closing the menu changed the Vault"
    );

    if connected {
        tui.step(F4, "Approve proposal")?;
        tui.step("\r", "Type 'apply' to confirm: ")?;
        ensure!(
            work_query::fingerprint(&vault)? == original
                && smoke.json(&["proposal", "show", id])?["status"] == "pending",
            "F4 approval wrote before the typed confirmation"
        );
        tui.step("apply\n", "Applied proposal")?;
        ensure!(
            smoke.json(&["proposal", "show", id])?["status"] == "applied"
                && smoke.cli(&["outline", "--daemon"])?.contains(TITLE),
            "approval was not reflected in the queue and Daemon Outline"
        );
    } else {
        let unicode = tui.step("", TITLE)?;
        println!("Proposal registry PTY ({label}) Unicode preview:\n{unicode}");
        tui.step(F4, "Reject proposal")?;
        tui.step("j\r", "Rejected proposal")?;
        let output = client().args(["proposal", "show", id]).output()?;
        ensure!(output.status.success(), "could not read rejection receipt");
        let receipt: Value = serde_json::from_slice(&output.stdout)?;
        ensure!(
            receipt["status"] == "rejected" && work_query::fingerprint(&vault)? == original,
            "F4 rejection did not record the decision with zero Vault writes"
        );
        ensure!(
            !paths.socket_path().exists(),
            "standalone smoke opened a socket"
        );
    }
    tui.quit()?;
    println!("Proposal registry PTY ({label}) list menu:\n{list_menu}");
    println!("Proposal registry PTY ({label}) detail menu:\n{detail_menu}");
    Ok(())
}

pub(super) fn exercise_proposal_refresh_recovery(root: &Path, bin_dir: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let mut proposals = ["Refresh alpha", "Refresh beta", "Refresh gamma"]
        .into_iter()
        .map(|title| {
            let queued = smoke.mcp_call(
                "propose_capture_task",
                json!({"project_id": RUST_OS_PROJECT, "title": title, "body": "Refresh fixture."}),
            )?;
            let id = queued["proposal_id"].as_str().context("proposal UUID")?;
            Ok((id.to_owned(), title))
        })
        .collect::<Result<Vec<_>>>()?;
    proposals.sort_unstable();
    let (expected_id, expected_title) = &proposals[2];
    let broken = smoke
        .paths()
        .proposals_dir()
        .join(format!("{}.json", proposals[0].0));

    let mut tui = Terminal::open(&smoke, TERMINAL_SIZE)?;
    tui.step("", "Month")?;
    tui.step(":proposals\r", "Enter review")?;
    tui.step(
        "jj",
        &format!("› pending · Capture task · {expected_title}"),
    )?;
    fs::write(&broken, b"{")?;
    let unavailable = "Proposal list unavailable";
    let failed = tui.step("r", unavailable)?;
    ensure!(
        !failed.contains("Enter review") && !failed.contains("Capture task"),
        "stale rows or review hint after refresh:\n{failed}"
    );
    let command = tui.step("\r:proposal review", ":proposal review")?;
    ensure!(
        command.contains(unavailable),
        "Enter left the unavailable list:\n{command}"
    );
    let command = tui.step("\r:proposal refresh", ":proposal refresh")?;
    ensure!(
        command.contains(unavailable),
        ":proposal review left the unavailable list:\n{command}"
    );
    tui.step("\r", "r refresh  Esc back")?;
    fs::remove_file(broken)?;
    tui.step(":proposal refresh\r", "Enter review")?;
    tui.step("", &format!("› pending · Capture task · {expected_title}"))?;
    let detail = tui.step("\r", "x reject")?;
    ensure!(
        detail.contains(expected_title),
        "recovered review showed a different proposal:\n{detail}"
    );
    tui.step("x", "Rejected proposal")?;
    ensure!(
        smoke.json(&["proposal", "show", expected_id])?["status"] == "rejected",
        "the recovered list did not review and reject the previously selected proposal"
    );
    tui.quit()?;
    println!("Proposal refresh failure and UUID focus recovery passed");
    Ok(())
}

pub(super) fn exercise_applying_workflow_review(
    root: &Path,
    bin_dir: &Path,
    size: TerminalSize,
    approve: &str,
) -> Result<()> {
    let home = tempfile::tempdir()?;
    let smoke = Smoke::with_fixture(root, bin_dir, home.path())?;
    let queued = smoke.mcp_call(
        "propose_workflow_draft",
        json!({
            "graph": MCP_WORKFLOW_GRAPH,
            "sources": { "scripts/check.nu": STANDARD.encode(MCP_WORKFLOW_SOURCE) }
        }),
    )?;
    let id = queued["proposal_id"].as_str().context("proposal UUID")?;
    let revision = queued["workflow_revision"]
        .as_str()
        .context("workflow revision")?;
    let path = smoke.paths().proposals_dir().join(format!("{id}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&path)?)?;
    record["status"] = json!("applying");
    let applying = serde_json::to_vec(&record)?;
    fs::write(&path, &applying)?;

    let mut tui = Terminal::open(&smoke, size)?;
    tui.step("", "Month")?;
    tui.step(":proposals\r", "applying")?;
    let detail = tui.step("\r", "a approve")?;
    ensure!(
        detail.contains("Workflow snapshot") && !detail.contains("x reject"),
        "incorrect Applying detail actions:\n{detail}"
    );
    for (keys, marker) in [
        ("x:proposal reject", ":proposal reject"),
        ("\r", "a approve"),
    ] {
        let screen = tui.step(keys, marker)?;
        ensure!(
            screen.contains("Workflow snapshot") && !screen.contains("Proposal reject failed"),
            "Applying rejection left the detail or reached the queue:\n{screen}"
        );
    }
    ensure!(
        fs::read(&path)? == applying && smoke.cli(&["workflow", "revisions"])?.is_empty(),
        "an Applying rejection changed the proposal or published its revision"
    );
    tui.step(approve, "Type 'apply' to confirm: ")?;
    ensure!(
        fs::read(&path)? == applying,
        "Applying workflow was approved before confirmation"
    );
    tui.step("apply\n", "Enter review")?;
    ensure!(
        smoke.json(&["proposal", "show", id])?["status"] == "applied"
            && smoke.cli(&["workflow", "revisions"])?.trim() == revision,
        "Applying workflow did not publish the exact reviewed revision"
    );
    tui.quit()
}

impl Terminal {
    fn open(smoke: &Smoke<'_>, size: TerminalSize) -> Result<Self> {
        Self::open_command(smoke.command("mcbtodo"), size)
    }

    fn open_command(mut command: Command, size: TerminalSize) -> Result<Self> {
        command.args(["--timezone", "UTC", "tui", "--date", "2026-11-20"]);
        Self::start(command, size)
    }
}
