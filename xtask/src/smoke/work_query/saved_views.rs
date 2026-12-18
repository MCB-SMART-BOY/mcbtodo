use super::*;

const CLOCK: &str = "2026-11-24T15:30:00Z";
const NEXT_DAY: &str = "2026-11-24T16:00:00Z";
const ZONE: &str = "Asia/Shanghai";
const ID: &str = "active-work";
const NO_ESTIMATE: &str = r#"{"version":1,"filter":{"op":"estimate_unset"},"sort":[{"by":"title","direction":"desc"}],"group_by":"priority","limit":5}"#;
const STALE_PROJECT: &str = r#"{"version":1,"filter":{"op":"project","test":{"op":"is","value":"46000000-0000-4000-8000-000000000099"}}}"#;

pub(super) fn exercise(smoke: &Smoke<'_>, local: &Path, grouped: &str) -> Result<()> {
    let config = smoke.paths().saved_views_path();
    let list = smoke.cli(&["saved-view", "list"])?;
    ensure!(list.lines().count() == 5 && !config.exists());
    let mut command = tui(smoke, Some(local));
    command.env("NO_COLOR", "1");
    let (mut process, mut master, mut screen) = open_query(
        command,
        TERMINAL_SIZE,
        &format!("work-query at {CLOCK} json {grouped}"),
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Unassigned")?;
    enter_command(
        &mut process,
        &mut master,
        &mut screen,
        "saved-view save active-work 当前工作",
    )?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "Saved view active-work",
    )?;
    finish_pty(&mut process, &mut master)?;
    ensure!(
        smoke
            .cli(&["saved-view", "list"])?
            .contains("active-work\tcustom\tlist\t当前工作")
    );

    let expected = cli_query(smoke, Some(local), CLOCK, "--query-json", grouped)?;
    for vault in [Some(local), None] {
        ensure!(cli_query(smoke, vault, CLOCK, "--view", ID)? == expected);
        query_screen(
            smoke,
            vault,
            &format!("saved-view open {ID} {CLOCK}"),
            &expected,
        )?;
    }
    println!("Saved Views CLI and local/daemon PTYs agree for grouped UUIDs and order");

    let compact = TerminalSize {
        rows: NonZeroU16::new(6).unwrap(),
        columns: NonZeroU16::new(28).unwrap(),
    };
    let mut command = tui(smoke, Some(local));
    command.env("NO_COLOR", "1");
    let (mut process, mut master, mut screen) = open_query(command, compact, "saved-view")?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "today · built-in")?;
    master.write_all(b"jjjjj")?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "active-work · 当前工作",
    )?;
    let compact_screen = screen.screen().contents();
    ensure!(
        compact_screen.contains("Esc  ↑↓  Enter")
            && compact_screen.lines().any(|line| line.ends_with('│')),
        "{compact_screen}"
    );
    master.write_all(b"\r")?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "WorkItem query")?;
    finish_pty(&mut process, &mut master)?;
    println!(
        "Saved Views picker selected the stable ID in a fresh monochrome 28×6 PTY\n{compact_screen}"
    );

    let (mut process, mut master, mut screen) = open_query(
        tui(smoke, Some(local)),
        TERMINAL_SIZE,
        &format!("saved-view open {ID} {CLOCK}"),
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Unassigned")?;
    smoke.cli(&["saved-view", "update", ID, "--name", "Concurrent rename"])?;
    let winner = fs::read(&config)?;
    enter_command(
        &mut process,
        &mut master,
        &mut screen,
        "saved-view update Stale edit",
    )?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "Config changed on disk",
    )?;
    ensure!(fs::read(&config)? == winner);
    enter_command(
        &mut process,
        &mut master,
        &mut screen,
        &format!("saved-view open {ID} {CLOCK}"),
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Concurrent rename")?;
    enter_command(
        &mut process,
        &mut master,
        &mut screen,
        &format!("saved-view update Unestimated work | {NO_ESTIMATE}"),
    )?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "Updated view active-work",
    )?;
    finish_pty(&mut process, &mut master)?;

    let expected = cli_query(smoke, Some(local), CLOCK, "--query-json", NO_ESTIMATE)?;
    let groups = expected["groups"]
        .as_array()
        .context("missing result groups")?;
    ensure!(!groups.is_empty());
    for row in groups
        .iter()
        .flat_map(|group| group["rows"].as_array().unwrap())
    {
        ensure!(row["estimated_minutes"].is_null(), "{row}");
    }
    for vault in [Some(local), None] {
        ensure!(cli_query(smoke, vault, CLOCK, "--view", ID)? == expected);
        query_screen(
            smoke,
            vault,
            &format!("saved-view open {ID} {CLOCK}"),
            &expected,
        )?;
    }
    println!(
        "Saved Views rejects stale TUI edits and preserves CLI/TUI missing-value and priority groups"
    );

    let (mut process, mut master, mut screen) = open_query(
        tui(smoke, Some(local)),
        TERMINAL_SIZE,
        &format!("saved-view open {ID} {CLOCK}"),
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Unestimated work")?;
    enter_command(&mut process, &mut master, &mut screen, "saved-view remove")?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "Removed saved view active-work",
    )?;
    finish_pty(&mut process, &mut master)?;
    error_paths(smoke, local, "Unknown saved view")?;

    smoke.cli(&[
        "saved-view",
        "create",
        "due-today",
        "--name",
        "Due today",
        "--preset",
        "today",
    ])?;
    let mut prior = None;
    for clock in [CLOCK, NEXT_DAY] {
        let page = cli_query(smoke, Some(local), clock, "--view", "due-today")?;
        ensure!(page == cli_query(smoke, Some(local), clock, "--view", "today")?);
        let groups = grouped_ids(&page)?;
        ensure!(prior.as_ref() != Some(&groups));
        prior = Some(groups);
        query_screen(
            smoke,
            None,
            &format!("saved-view open due-today {clock}"),
            &page,
        )?;
    }
    println!("Saved Views recomputes today across Shanghai midnight through CLI and daemon PTY");

    let (mut process, mut master, mut screen) = open_query(
        tui(smoke, Some(local)),
        TERMINAL_SIZE,
        &format!("saved-view create old-project Old project | {STALE_PROJECT}"),
    )?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "No matching WorkItems",
    )?;
    finish_pty(&mut process, &mut master)?;
    let page = cli_query(smoke, Some(local), CLOCK, "--view", "old-project")?;
    ensure!(page["groups"] == json!([]));
    query_screen(
        smoke,
        None,
        &format!("saved-view open old-project {CLOCK}"),
        &page,
    )?;
    smoke.cli(&["saved-view", "remove", "old-project"])?;

    smoke.cli(&[
        "saved-view",
        "create",
        ID,
        "--name",
        "Active",
        "--query-json",
        grouped,
    ])?;
    let valid = fs::read_to_string(&config)?;
    for (bad, expected) in [
        (format!("extra = 1\n{valid}"), "unknown field"),
        (
            valid.replace("layout = \"list\"", "layout = \"board\""),
            "expected `list`",
        ),
        (
            valid.replace(grouped, r#"{"version":2}"#),
            "Invalid query AST",
        ),
    ] {
        ensure!(
            bad != valid,
            "config fixture mutation did not replace any bytes"
        );
        fs::write(&config, &bad)?;
        error_paths(smoke, local, expected)?;
        ensure!(fs::read_to_string(&config)? == bad);
    }
    fs::write(&config, &valid)?;
    fs::set_permissions(&config, fs::Permissions::from_mode(0o666))?;
    error_paths(smoke, local, "Cannot read saved-views.toml")?;
    for builtin in ["today", "overdue", "next", "waiting", "completed"] {
        ensure!(
            cli_query(smoke, Some(local), CLOCK, "--view", builtin)?
                == cli_query(smoke, Some(local), CLOCK, "--preset", builtin)?
        );
    }
    let page = cli_query(smoke, Some(local), CLOCK, "--view", "waiting")?;
    query_screen(
        smoke,
        Some(local),
        &format!("saved-view open waiting {CLOCK}"),
        &page,
    )?;
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
    ensure!(fs::read_to_string(&config)? == valid);
    println!(
        "Saved Views CLI and PTY report unknown IDs, invalid fields, layout and AST, and unsafe permissions, with built-ins still usable"
    );
    Ok(())
}

fn tui(smoke: &Smoke<'_>, vault: Option<&Path>) -> Command {
    let mut command = smoke.command("mcbtodo");
    if let Some(vault) = vault {
        command.arg("--vault").arg(vault);
    }
    command.args(["--timezone", ZONE, "tui", "--date", "2026-11-24"]);
    command
}

fn cli_query(
    smoke: &Smoke<'_>,
    vault: Option<&Path>,
    clock: &str,
    input: &str,
    spec: &str,
) -> Result<Value> {
    let mut args = vec!["--timezone", ZONE];
    if let Some(vault) = vault {
        args.extend(["--vault", path_arg(vault)?]);
    }
    args.extend(["query", "--json", "--as-of", clock, input, spec]);
    if vault.is_none() {
        args.push("--daemon");
    }
    smoke.json(&args)
}

fn query_screen(
    smoke: &Smoke<'_>,
    vault: Option<&Path>,
    command: &str,
    page: &Value,
) -> Result<()> {
    let (mut process, mut master, mut screen) =
        open_query(tui(smoke, vault), TERMINAL_SIZE, command)?;
    let groups = page["groups"].as_array().context("missing groups")?;
    let mut expected = Vec::new();
    for group in groups {
        let key = &group["key"];
        match key["by"].as_str() {
            Some("project") => expected.push(match key["value"].as_str() {
                Some(id) => format!("Project {id}"),
                None => "Unassigned".into(),
            }),
            Some("priority") => {
                let value = key["value"].as_str().context("missing priority group")?;
                let mut chars = value.chars();
                expected.push(format!(
                    "Priority {}{}",
                    chars.next().unwrap().to_ascii_uppercase(),
                    chars.as_str()
                ));
            }
            None if key.is_null() => {}
            _ => bail!("unexpected group key {key}"),
        }
        for row in group["rows"].as_array().context("missing rows")? {
            expected.push(row["id"].as_str().context("missing row ID")?.into());
        }
    }
    if expected.is_empty() {
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "No matching WorkItems",
        )?;
    } else {
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            expected.last().unwrap(),
        )?;
        let contents = screen.screen().contents();
        let actual: Vec<_> = contents
            .lines()
            .filter_map(|line| {
                let line = line.trim_matches(['│', ' ', '›']);
                if line == "Unassigned"
                    || line.starts_with("Project 46000000-")
                    || line.starts_with("Priority ")
                {
                    return Some(line);
                }
                let (_, id) = line.rsplit_once(" · ")?;
                (id.len() == 36 && id.starts_with("46000000-")).then_some(id)
            })
            .collect();
        ensure!(
            actual == expected,
            "{command}\nactual: {actual:?}\nexpected: {expected:?}\n{contents}"
        );
        println!(
            "{command} {:?} {actual:?}",
            if vault.is_some() {
                "local PTY"
            } else {
                "daemon PTY"
            }
        );
    }
    finish_pty(&mut process, &mut master)
}

fn error_paths(smoke: &Smoke<'_>, local: &Path, expected: &str) -> Result<()> {
    for vault in [Some(local), None] {
        let mut command = smoke.command("mcbtodo");
        if let Some(vault) = vault {
            command.arg("--vault").arg(vault);
        }
        command.args([
            "--timezone",
            ZONE,
            "query",
            "--view",
            ID,
            "--json",
            "--as-of",
            CLOCK,
        ]);
        if vault.is_none() {
            command.arg("--daemon");
        }
        let output = command.output()?;
        let stderr = String::from_utf8(output.stderr)?;
        ensure!(
            output.status.code() == Some(1)
                && output.stdout.is_empty()
                && stderr.contains(expected),
            "{stderr}"
        );
        let (mut process, mut master, mut screen) = open_query(
            tui(smoke, vault),
            TERMINAL_SIZE,
            &format!("saved-view open {ID} {CLOCK}"),
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, expected)?;
        finish_pty(&mut process, &mut master)?;
        let route = if vault.is_some() { "local" } else { "daemon" };
        println!("Saved Views {route} CLI=1 and PTY rendered {expected}");
    }
    Ok(())
}
