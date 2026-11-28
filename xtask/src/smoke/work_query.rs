//! Exercise the same frozen queries through CLI, terminal and MCP.

use super::*;

mod saved_views;
mod work_item_batch;
mod work_item_edit;

pub(crate) fn run(root: &Path, bin_dir: &Path) -> Result<()> {
    let fixture = root.join("tests/fixtures/workitem-query");
    let cases: Vec<Value> = serde_json::from_slice(&fs::read(fixture.join("cases.json"))?)?;
    let custom = fs::read_to_string(fixture.join("grouped.json"))?;
    let temp = tempfile::tempdir()?;
    let smoke = Smoke {
        bin_dir,
        home: temp.path().join("home"),
    };
    fs::create_dir(&smoke.home)?;
    let paths = smoke.paths();
    paths.initialize()?;
    let local = temp.path().join("local");
    fs::create_dir(&local)?;
    let default_vault = paths.vault_root();
    copy_fixture(&fixture.join("vault"), &local)?;
    copy_fixture(&fixture.join("vault"), &default_vault)?;
    let original = fingerprint(&local)?;
    let mut daemon = smoke.start_daemon()?;
    for case in cases {
        let name = case["query"].as_str().context("fixture query name")?;
        let tz = case["timezone"].as_str().context("fixture timezone")?;
        let at = case["as_of"].as_str().context("fixture clock")?;
        let input = if name == "grouped" {
            ["--query-json", custom.trim_end()]
        } else {
            ["--preset", name]
        };
        let expected = &case["groups"];
        let args = ["query", "--json", "--as-of", at, input[0], input[1]];
        let local_cli =
            smoke.cli(&[&["--vault", path_arg(&local)?, "--timezone", tz][..], &args].concat())?;
        let daemon_cli = smoke.cli(&[&["--timezone", tz][..], &args, &["--daemon"]].concat())?;
        let local_page: Value = serde_json::from_str(&local_cli)?;
        let daemon_page: Value = serde_json::from_str(&daemon_cli)?;
        ensure!(local_page == daemon_page, "different pages for {case}");
        ensure!(
            grouped_ids(&local_page)? == *expected,
            "unexpected page for {case}: {local_page}"
        );
        fs::write(paths.config_path(), format!("timezone = \"{tz}\"\n"))?;
        let mcp_input = if name == "grouped" {
            json!({"query_json":custom,"as_of":at})
        } else {
            json!({"preset":name,"as_of":at})
        };
        ensure!(
            smoke.mcp_call("query_work_items", mcp_input)? == local_page,
            "MCP result differs for {case}"
        );
        println!("CLI local=0 daemon=0 MCP=0 {name} {tz} {at} groups={expected}");
        for vault in [Some(local.as_path()), None] {
            let mut command = smoke.command("mcbtodo");
            if let Some(vault) = vault {
                command.arg("--vault").arg(vault);
            }
            command.args(["--timezone", tz, "tui", "--date", "2026-11-24"]);
            let input = if name == "grouped" {
                format!("json\n{}", custom.trim_end())
            } else {
                name.into()
            };
            let text = format!("work-query at {at} {input}");
            let expected_ids: Vec<_> = expected
                .as_array()
                .context("expected groups")?
                .iter()
                .flat_map(|group| group.as_array().unwrap())
                .map(|id| id.as_str().unwrap())
                .collect();
            let last = expected_ids.last().context("fixture expected query rows")?;
            let (mut process, mut master, mut terminal) =
                open_query(command, TERMINAL_SIZE, &text)?;
            wait_for_terminal_marker(&mut process, &mut master, &mut terminal, last)?;
            let contents = terminal.screen().contents();
            // Capture the entire ordered UUID list, ignoring group heading IDs.
            let actual_ids: Vec<_> = contents
                .lines()
                .filter_map(|line| {
                    let (_, id) = line.trim_end_matches(['│', ' ']).rsplit_once(" · ")?;
                    (id.len() == 36 && id.starts_with("46000000-")).then_some(id)
                })
                .collect();
            ensure!(
                actual_ids == expected_ids,
                "PTY UUIDs differ for {case}: {contents}"
            );
            if name == "grouped" {
                let project = contents
                    .find("Project 46000000-")
                    .context("missing Project group")?;
                let first = contents
                    .find(expected_ids[0])
                    .context("missing first row")?;
                let unassigned = contents
                    .find("Unassigned")
                    .context("missing Unassigned group")?;
                let third = contents
                    .find(expected_ids[2])
                    .context("missing third row")?;
                ensure!(
                    project < first && first < unassigned && unassigned < third,
                    "incorrect group layout: {contents}"
                );
            }
            finish_pty(&mut process, &mut master)?;
            println!(
                "PTY {}=0 {name} {tz} {at}\n{contents}",
                if vault.is_some() { "local" } else { "daemon" }
            );
        }
    }
    let compact = TerminalSize {
        rows: NonZeroU16::new(6).unwrap(),
        columns: NonZeroU16::new(28).unwrap(),
    };
    let mut command = smoke.command("mcbtodo");
    command
        .arg("--vault")
        .arg(&local)
        .args(["--timezone", "Asia/Shanghai", "tui"]);
    let (mut process, mut master, mut screen) = open_query(
        command,
        compact,
        "work-query at 2026-11-24T15:30:00Z waiting",
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Blocked unit")?;
    finish_pty(&mut process, &mut master)?;
    println!("PTY 28x6 local=0 waiting");

    let empty = r#"{"version":1,"filter":{"op":"tag","value":"absent fixture tag"}}"#;
    for vault in [Some(local.as_path()), None] {
        let route = if vault.is_some() { "local" } else { "daemon" };
        let mut args = vec!["--timezone", "Asia/Shanghai"];
        if let Some(vault) = vault {
            args.extend(["--vault", path_arg(vault)?]);
        }
        args.extend(["query", "--json", "--as-of", "2026-11-24T15:30:00Z"]);
        if vault.is_none() {
            args.push("--daemon");
        }
        let mut valid = args.clone();
        valid.extend(["--query-json", empty]);
        let page = smoke.json(&valid)?;
        ensure!(page["groups"] == json!([]) && page["has_more"] == false);
        args.extend(["--query-json", r#"{"version":2}"#]);
        let invalid = smoke.command("mcbtodo").args(args).output()?;
        let stderr = String::from_utf8(invalid.stderr)?;
        ensure!(
            invalid.status.code() == Some(1)
                && invalid.stdout.is_empty()
                && stderr.contains("version"),
            "unexpected invalid query response {}: {stderr}",
            invalid.status
        );
        println!("CLI {route} empty=0 invalid AST=1");
    }
    let mut command = smoke.command("mcbtodo");
    command.arg("tui");
    let (mut process, mut master, mut screen) =
        open_query(command, TERMINAL_SIZE, &format!("work-query json {empty}"))?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "No matching WorkItems",
    )?;
    finish_pty(&mut process, &mut master)?;
    println!("PTY empty daemon=0");

    saved_views::exercise(&smoke, &local, custom.trim_end())?;
    check_page_budget(&smoke, &default_vault)?;
    daemon.stop()?;
    let offline = smoke
        .command("mcbtodo")
        .args(["query", "--daemon", "--preset", "waiting", "--json"])
        .output()?;
    ensure!(
        offline.status.code() == Some(1)
            && offline.stdout.is_empty()
            && String::from_utf8(offline.stderr)?.contains("daemon with query support"),
        "daemon CLI must report lost service without falling back"
    );
    println!("CLI disconnected daemon=1");
    let mut command = smoke.command("mcbtodo");
    command.arg("tui");
    let (mut process, mut master, mut screen) =
        open_query(command, TERMINAL_SIZE, "work-query waiting")?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Query failed")?;
    finish_pty(&mut process, &mut master)?;
    println!("PTY disconnected daemon=0 with explicit query failure");
    ensure!(
        fingerprint(&local)? == original && fingerprint(&default_vault)? == original,
        "query changed the Vault fixture"
    );
    ensure!(
        !paths.proposals_dir().exists() || fs::read_dir(paths.proposals_dir())?.next().is_none(),
        "a query created a proposal"
    );
    println!("Fixture files and directories retained their original digests");
    work_item_edit::exercise(bin_dir, &fixture.join("vault"))?;
    work_item_batch::exercise(bin_dir, &fixture.join("vault"))?;
    Ok(())
}

fn check_page_budget(smoke: &Smoke<'_>, vault: &Path) -> Result<()> {
    let id = "46000000-0000-4000-8000-0000000000ff";
    let file = vault.join(format!("work-items/{id}.md"));
    let add_item = |length| {
        fs::write(
            &file,
            format!(
                "---\nschema: mcbtodo.work-item/v2\nid: {id}\ntags: [budget-fixture]\n---\n\n# {}\n",
                "\"界".repeat(length)
            ),
        )
    };
    let spec = r#"{"version":1,"filter":{"op":"tag","value":"budget-fixture"}}"#;
    let args = ["query", "--daemon", "--json", "--query-json", spec];
    add_item(6_380)?;
    let output = smoke.cli(&args)?;
    let size = output.trim_end().len();
    ensure!(
        (32_000..=32_768).contains(&size),
        "expected a near-limit page, got {size} bytes"
    );
    ensure!(grouped_ids(&serde_json::from_str(&output)?)? == json!([[id]]));
    add_item(6_600)?;
    let rejected = smoke.command("mcbtodo").args(args).output()?;
    ensure!(
        rejected.status.code() == Some(1)
            && rejected.stdout.is_empty()
            && String::from_utf8(rejected.stderr)?.contains("result_too_large"),
        "oversized page must return an explicit error and no partial result"
    );
    fs::remove_file(file)?;
    println!("CLI daemon near budget=0 ({size} bytes), over budget=1");
    Ok(())
}

fn grouped_ids(page: &Value) -> Result<Value> {
    let groups = page["groups"].as_array().context("missing groups")?;
    Ok(Value::Array(
        groups
            .iter()
            .map(|group| {
                group["rows"]
                    .as_array()
                    .context("missing rows")
                    .map(|rows| Value::Array(rows.iter().map(|row| row["id"].clone()).collect()))
            })
            .collect::<Result<_>>()?,
    ))
}

fn open_query(
    command: Command,
    size: TerminalSize,
    input: &str,
) -> Result<(Daemon, fs::File, vt100::Parser)> {
    let (mut child, mut master) = Smoke::terminal(command, size)?;
    let mut terminal = size.parser();
    wait_for_terminal_marker(&mut child, &mut master, &mut terminal, "Month")?;
    enter_command(&mut child, &mut master, &mut terminal, input)?;
    Ok((child, master, terminal))
}

fn enter_command(
    child: &mut Daemon,
    master: &mut fs::File,
    terminal: &mut vt100::Parser,
    input: &str,
) -> Result<()> {
    master.write_all(b":")?;
    let mut output = Vec::new();
    let paste_on = b"\x1b[?2004h";
    poll("command prompt to enable bracketed paste", || {
        let start = output.len();
        read_terminal(master, &mut output)?;
        terminal.process(&output[start..]);
        ensure!(child.0.try_wait()?.is_none(), "TUI exited early");
        Ok(output
            .windows(paste_on.len())
            .any(|bytes| bytes == paste_on))
    })?;
    master.write_all(format!("\x1b[200~{input}\x1b[201~\r").as_bytes())?;
    Ok(())
}

fn finish_pty(process: &mut Daemon, master: &mut fs::File) -> Result<()> {
    master.write_all(b"\x03")?;
    poll("query TUI to quit", || {
        let Some(status) = process.0.try_wait()? else {
            return Ok(false);
        };
        ensure!(status.success(), "query TUI exited with {status}");
        Ok(true)
    })
}

pub(super) fn fingerprint(root: &Path) -> Result<BTreeMap<PathBuf, Option<[u8; 32]>>> {
    fn walk(root: &Path, dir: &Path, tree: &mut BTreeMap<PathBuf, Option<[u8; 32]>>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            let relative = path.strip_prefix(root)?.to_owned();
            if kind.is_dir() {
                tree.insert(relative, None);
                walk(root, &path, tree)?;
            } else {
                ensure!(kind.is_file(), "unexpected fixture entry: {path:?}");
                tree.insert(relative, Some(Sha256::digest(fs::read(path)?).into()));
            }
        }
        Ok(())
    }
    let mut tree = BTreeMap::new();
    walk(root, root, &mut tree)?;
    Ok(tree)
}
