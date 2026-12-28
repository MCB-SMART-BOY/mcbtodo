use super::*;

pub(super) const TASK: &str = "46000000-0000-4000-8000-000000000001";
pub(super) const SHARED: &str = "46000000-0000-4000-8000-000000000009";
pub(super) const CHILD: &str = "46000000-0000-4000-8000-00000000000b";
pub(super) const PLAN: &str = "46000000-0000-4000-8000-000000000007";
const START: &str = "2026-11-25T09:00:00Z";
const END: &str = "2026-11-25T10:00:00Z";
const BODY: &str = "\nHand-written evidence notes.\n\nBodyLookupOnly\n";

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
    for vault in [&external, &default_vault] {
        copy_fixture(fixture, vault)?;
        let file = plan_file(vault);
        let source = fs::read_to_string(&file)?;
        fs::write(&file, format!("{source}{BODY}"))?;
    }
    let mut daemon = smoke.start_daemon()?;
    for route in [Some(external.as_path()), None] {
        let root = route.unwrap_or(&default_vault);
        let label = if route.is_some() {
            "external"
        } else {
            "daemon"
        };
        for (text, expected) in [
            (" sHaReD tiT ", &[TASK, SHARED][..]),
            ("研究", &[CHILD, TASK][..]),
            ("Shared  title", &[][..]),
            ("BodyLookupOnly", &[][..]),
        ] {
            let page = search(&smoke, route, text)?;
            let actual = grouped_ids(&page)?;
            let expected_groups = if expected.is_empty() {
                json!([])
            } else {
                json!([expected])
            };
            ensure!(
                actual == expected_groups,
                "{label} CLI search differs: {page}"
            );
            let (mut process, mut master, mut screen) = open_query(
                tui(&smoke, route),
                TERMINAL_SIZE,
                &format!("work-search {text}"),
            )?;
            match expected.last() {
                Some(last) => {
                    wait_for_terminal_marker(&mut process, &mut master, &mut screen, last)?;
                    let contents = screen.screen().contents();
                    let actual_ids: Vec<_> = contents
                        .lines()
                        .filter_map(|line| line.trim_end_matches(['│', ' ']).rsplit_once(" · "))
                        .map(|(_, id)| id)
                        .filter(|id| id.len() == 36 && id.starts_with("46000000-"))
                        .collect();
                    ensure!(
                        actual_ids == expected,
                        "{label} PTY order differs: {contents}"
                    );
                }
                None => wait_for_terminal_marker(
                    &mut process,
                    &mut master,
                    &mut screen,
                    "No matching WorkItems",
                )?,
            }
            finish_pty(&mut process, &mut master)?;
            println!("Search {label} CLI=0 PTY=0 {text:?} ordered UUIDs={actual}");
        }
        let (mut process, mut master, mut screen) = open_query(
            tui(&smoke, route),
            TERMINAL_SIZE,
            "work-query at 2026-11-24T15:30:00Z next",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, TASK)?;
        master.write_all(b"/Later plan\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, PLAN)?;
        let prior = fs::read_to_string(plan_file(root))?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Title (1/7)")?;
        field(&mut master, "Calibrated plan", true)?;
        field(&mut master, "urgent", true)?;
        field(&mut master, r#"["field-test","研究 "]"#, true)?;
        field(&mut master, "2026-11-28", true)?;
        field(&mut master, "45", true)?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "2026-11-24T15:45:00+00:00",
        )?;
        field(&mut master, START, true)?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "2026-11-24T16:00:00+00:00",
        )?;
        field(&mut master, END, false)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "properties saved")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "No matching WorkItems",
        )?;
        finish_pty(&mut process, &mut master)?;

        let page = search(&smoke, route, "field-test")?;
        let row = &page["groups"][0]["rows"][0];
        ensure!(
            row["id"] == PLAN
                && row["title"] == "Calibrated plan"
                && row["priority"] == "urgent"
                && row["tags"] == json!(["field-test", "研究 "])
                && row["estimated_minutes"] == 45
                && row["deadline"] == json!({"kind":"date","value":"2026-11-28"})
                && row["planned_start"] == START
                && row["planned_end"] == END
        );
        let next = fs::read_to_string(plan_file(root))?;
        ensure!(
            next.ends_with(BODY) && next.contains(&format!("id: {PLAN}")) && next != prior,
            "body or identity changed: {next}"
        );
        let compact = TerminalSize {
            rows: NonZeroU16::new(6).unwrap(),
            columns: NonZeroU16::new(28).unwrap(),
        };
        let mut command = tui(&smoke, route);
        command.env("NO_COLOR", "1");
        let (mut process, mut master, mut screen) =
            open_query(command, compact, "work-search field-test")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Calibrated plan")?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Title (1/7)")?;
        field(&mut master, "Conflict draft", false)?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Conflict draft")?;
        let revision = row["revision"].as_str().context("plan revision")?;
        smoke.cli(&patch_args(
            route,
            PLAN,
            revision,
            r#"{"tags":["winner","field-test"]}"#,
        )?)?;
        let winner = fs::read(plan_file(root))?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            "Conflict · draft retained",
        )?;
        let contents = screen.screen().contents();
        ensure!(contents.contains("Conflict draft") && fs::read(plan_file(root))? == winner);
        println!(
            "PTY {label} 28x6 edit reopened with original properties and kept conflict draft\n{contents}"
        );
        master.write_all(b"\x1b")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Calibrated plan")?;
        master.write_all(b"\r\t\t")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "winner")?;
        finish_pty(&mut process, &mut master)?;

        let page = search(&smoke, route, "Shared title")?;
        let revision = page["groups"][0]["rows"][0]["revision"]
            .as_str()
            .context("Task revision")?;
        expect_error(
            &smoke,
            &patch_args(
                route,
                TASK,
                revision,
                r#"{"title":"Partial title","plan":{"operation":"clear"}}"#,
            )?,
            "does not support editing planned time",
        )?;
        let (mut process, mut master, mut screen) = open_query(
            tui(&smoke, route),
            TERMINAL_SIZE,
            "work-search Shared title",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, SHARED)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Title (1/4)")?;
        field(&mut master, "Legacy renamed", false)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "properties saved")?;
        finish_pty(&mut process, &mut master)?;
        let legacy = fs::read_to_string(root.join("projects/inquiry/tasks/a.md"))?;
        let original = fs::read_to_string(fixture.join("projects/inquiry/tasks/a.md"))?;
        ensure!(legacy == original.replace("# Shared title", "# Legacy renamed"));
        println!(
            "Patch {label} PTY=0 native fields and v1 Task title, unsupported CLI=1 with no partial write"
        );

        let path = plan_file(root);
        let source = fs::read_to_string(&path)?;
        ensure!(source.contains("deadline: {"));
        let extended = source.replacen("deadline: {", "deadline: {custom: keep, ", 1);
        fs::write(&path, &extended)?;
        let (mut process, mut master, mut screen) = open_query(
            tui(&smoke, route),
            TERMINAL_SIZE,
            "work-search Calibrated plan",
        )?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, PLAN)?;
        master.write_all(b"\r\t\t\t")?;
        wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Deadline (4/7)")?;
        field(&mut master, "2026-11-29", false)?;
        master.write_all(b"\r")?;
        wait_for_terminal_marker(
            &mut process,
            &mut master,
            &mut screen,
            if route.is_some() {
                "unsupported key custom"
            } else {
                "invalid Markdown update"
            },
        )?;
        let contents = screen.screen().contents();
        ensure!(contents.contains("2026-11-29") && contents.contains("draft retained"));
        ensure!(route.is_some() || !contents.contains("custom"));
        ensure!(fs::read_to_string(&path)? == extended);
        finish_pty(&mut process, &mut master)?;
        println!("Patch {label} PTY=0 unsupported deadline metadata retained with draft");
    }
    let page = search(&smoke, None, "Calibrated plan")?;
    let revision = page["groups"][0]["rows"][0]["revision"]
        .as_str()
        .context("offline revision")?;
    let (mut process, mut master, mut screen) = open_query(
        tui(&smoke, None),
        TERMINAL_SIZE,
        "work-search Calibrated plan",
    )?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, PLAN)?;
    master.write_all(b"\r")?;
    wait_for_terminal_marker(&mut process, &mut master, &mut screen, "Title (1/7)")?;
    field(&mut master, "Offline draft", false)?;
    daemon.stop()?;
    let prior = fs::read(plan_file(&default_vault))?;
    master.write_all(b"\r")?;
    wait_for_terminal_marker(
        &mut process,
        &mut master,
        &mut screen,
        "Start mcbtodo serve",
    )?;
    ensure!(screen.screen().contents().contains("Offline draft"));
    finish_pty(&mut process, &mut master)?;
    expect_error(
        &smoke,
        &patch_args(None, PLAN, revision, r#"{"title":"Offline CLI"}"#)?,
        "Start mcbtodo serve",
    )?;
    ensure!(fs::read(plan_file(&default_vault))? == prior);
    println!("Disconnected daemon PTY=0 with retained draft, CLI=1, original bytes intact");
    Ok(())
}

fn plan_file(root: &Path) -> PathBuf {
    root.join(format!("work-items/{PLAN}.md"))
}

pub(super) fn tui(smoke: &Smoke<'_>, route: Option<&Path>) -> Command {
    let mut command = smoke.command("mcbtodo");
    if let Some(root) = route {
        command.arg("--vault").arg(root);
    }
    command.args(["--timezone", "UTC", "tui"]);
    command
}

pub(super) fn args(route: Option<&Path>) -> Result<Vec<&str>> {
    route.map_or_else(
        || Ok(Vec::new()),
        |root| Ok(vec!["--vault", path_arg(root)?]),
    )
}

pub(super) fn search(smoke: &Smoke<'_>, route: Option<&Path>, text: &str) -> Result<Value> {
    let mut args = args(route)?;
    args.extend(["--timezone", "UTC", "query", "--search", text, "--json"]);
    if route.is_none() {
        args.push("--daemon");
    }
    smoke.json(&args)
}

pub(super) fn patch_args<'a>(
    route: Option<&'a Path>,
    id: &'a str,
    revision: &'a str,
    json: &'a str,
) -> Result<Vec<&'a str>> {
    let mut args = args(route)?;
    args.extend([
        "--timezone",
        "UTC",
        "vault",
        "patch-work-item",
        "--id",
        id,
        "--revision",
        revision,
        "--patch-json",
        json,
    ]);
    Ok(args)
}

fn field(master: &mut fs::File, text: &str, next: bool) -> Result<()> {
    master.write_all(
        format!(
            "\x1b[3~\x1b[200~{text}\x1b[201~{}",
            if next { "\t" } else { "" }
        )
        .as_bytes(),
    )?;
    Ok(())
}

fn expect_error(smoke: &Smoke<'_>, args: &[&str], marker: &str) -> Result<()> {
    let output = smoke.command("mcbtodo").args(args).output()?;
    let error = String::from_utf8(output.stderr)?;
    ensure!(
        output.status.code() == Some(1) && output.stdout.is_empty() && error.contains(marker),
        "{args:?}: {error}"
    );
    Ok(())
}
