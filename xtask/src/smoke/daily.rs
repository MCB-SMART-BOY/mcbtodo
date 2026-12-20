use super::*;

pub(super) fn verify_markdown_init(smoke: &Smoke<'_>) -> Result<()> {
    let paths = smoke.paths();
    let config = paths.config_path();
    let workspace = paths.data_dir();
    let state = paths.state_dir();
    let vault = paths.vault_root();
    ensure!(config.is_file(), "init did not create the user config");
    let original_config = fs::read(&config)?;

    for path in [&workspace, &state, &vault] {
        ensure!(
            fs::metadata(path)?.permissions().mode() & 0o777 == 0o700,
            "{} is not private",
            path.display()
        );
    }
    ensure!(
        fs::metadata(&config)?.permissions().mode() & 0o777 == 0o600,
        "user config is not private"
    );

    smoke.cli(&["init"])?;
    ensure!(
        fs::read(&config)? == original_config,
        "repeated init overwrote the existing config"
    );
    let doctor = smoke.json(&["doctor", "--json"])?;
    ensure!(
        doctor["ok"].as_bool().unwrap_or(false)
            && doctor["checks"].as_array().is_some_and(|checks| checks
                .iter()
                .any(|check| { check["id"] == "daemon" && check["status"] == "offline" })),
        "fresh initialized workspace did not pass doctor: {doctor}"
    );
    Ok(())
}

pub(super) fn verify_day_plan(smoke: &Smoke<'_>, before: &Value) -> Result<()> {
    let show = ["show", "起草", "--json"];
    let board = ["workbench", "--date", "2026-12-18", "--json"];
    let original = smoke.json(&board)?;
    let draft = smoke.json(&[
        "plan",
        "draft",
        "--schedule",
        "起草",
        "2026-12-18T11:30",
        "12:30",
        "--schedule",
        "查资料",
        "2026-12-18T14:00",
        "15:00",
        "--due",
        "复核",
        "2026-12-21",
        "--json",
    ])?;
    ensure!(
        draft["conflicts"].as_array().is_some_and(|v| !v.is_empty())
            && smoke.json(&board)? == original,
        "missing conflict or draft modified the board"
    );
    let id = draft["id"].as_str().context("expected plan ID")?;
    let revised = smoke.json(&[
        "plan",
        "revise",
        id,
        "--proof",
        draft["proof"].as_str().context("draft proof")?,
        "--only",
        "1,2",
        "--time",
        "1",
        "2026-12-18T12:00",
        "13:00",
        "--json",
    ])?;
    ensure!(
        revised["conflicts"] == json!([]) && revised["rows"][2]["selected"] == false,
        "bad selection"
    );
    let result = smoke.json(&[
        "plan",
        "apply",
        id,
        "--proof",
        revised["proof"].as_str().context("revised proof")?,
        "--json",
    ])?;
    ensure!(
        result["status"] == "applied"
            && smoke.json(&board)?["timeline"]
                .as_array()
                .is_some_and(|v| v.len() == 4),
        "wrong timeline after selected changes"
    );
    let preview = smoke.json(&["plan", "show", id, "--json"])?;
    let undone = smoke.json(&[
        "plan",
        "undo",
        id,
        "--proof",
        preview["proof"].as_str().context("undo proof")?,
        "--json",
    ])?;
    ensure!(
        undone["status"] == "undone"
            && smoke.json(&board)? == original
            && smoke.json(&show)?["data"] == before["data"],
        "batch undo lost original work"
    );
    Ok(())
}

pub(super) fn verify_daily_edits(bin_dir: &Path, home: PathBuf) -> Result<()> {
    fs::create_dir(&home)?;
    let smoke = Smoke { bin_dir, home };
    let mcb = |args: &[&str]| smoke.run_cli("mcbtodo", args);
    mcb(&["init"])?;
    let mut daemon = smoke.start_daemon()?;
    ensure!(
        mcb(&["next", "--ids"])?.is_empty(),
        "expected a fresh workspace"
    );
    let first = mcb(&["add", "起草", "--ids"])?;
    let review = mcb(&["add", "复核", "--after", first.trim(), "--ids"])?;
    ensure!(mcb(&["why", "复核", "--ids"])? == first, "missing blocker");
    mcb(&["inbox", "查资料"])?;
    mcb(&["inbox", "file", "查资料"])?;
    ensure!(
        mcb(&["inbox", "--ids"])?.is_empty(),
        "assigned note still visible"
    );
    mcb(&["due", "起草", "2026-12-20"])?;
    mcb(&["schedule", "起草", "2026-12-18T09:00", "10:00"])?;
    mcb(&["schedule", "查资料", "2026-12-18T11:00", "12:00"])?;
    let show = ["show", "起草", "--json"];
    let before = smoke.json(&show)?;
    verify_day_plan(&smoke, &before)?;
    // Batch apply and undo each advance the query version even after exact restoration.
    let before = smoke.json(&show)?;
    let preview = smoke.json(&[
        "move",
        "起草",
        "2026-12-18T10:30",
        "11:30",
        "--preview",
        "--json",
    ])?;
    ensure!(
        preview["preview"] == true
            && preview["conflicts"][0]["title"] == "查资料"
            && smoke.json(&show)? == before,
        "preview changed work or missed the conflict"
    );
    mcb(&["move", "起草", "2026-12-18T10:00", "11:00"])?;
    ensure!(
        mcb(&["why", "复核", "--ids"])? == first,
        "scheduling unlocked work"
    );
    ensure!(
        mcb(&["done", "起草", "--ids"])? == review,
        "wrong unlock set"
    );
    daemon.stop()?;
    let mut daemon = smoke.start_daemon()?;
    let work = smoke.json(&show)?;
    let data = &work["data"];
    ensure!(
        data["blocks"].as_array().is_some_and(|b| b.len() == 1)
            && data["blocks"][0]["when"]["start"]
                .as_str()
                .is_some_and(|s| s.contains("T10:00:"))
            && data["item"]["deadline"]["value"] == "2026-12-20"
            && data["item"]["status"] == "completed"
            && mcb(&["done", "起草", "--ids"])?.is_empty()
            && mcb(&["why", "复核", "--ids"])?.is_empty(),
        "restart lost schedule, deadline or completion state"
    );
    daemon.stop()?;
    Ok(())
}

pub(super) fn verify_daily_queries(smoke: &Smoke<'_>, planned: &Value) -> Result<()> {
    let short = |args: &[&str]| smoke.run_cli("mcbtodo", args);
    let expected = format!("{MAPPING_UNIT}\n{TRANSLATION_UNIT}\n");
    ensure!(
        short(&["next", "--ids"])? == expected
            && short(&["why", "Test the page table", "--ids"])? == expected,
        "the two ready branches must also be the test's direct blockers"
    );

    let mut batch = smoke
        .command("mcbtodo")
        .args(["show", "--stdin", "--summary", "--ids"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    batch
        .stdin
        .take()
        .context("missing batch input")?
        .write_all(expected.as_bytes())?;
    let result = batch.wait_with_output()?;
    ensure!(
        result.status.success() && result.stdout == expected.as_bytes(),
        "batch did not preserve ordered ready IDs"
    );
    let show = ["show", MAPPING_UNIT, "--json"];
    let page: Value = serde_json::from_str(&short(&show)?)?;
    let data = &page["data"];
    ensure!(
        page == smoke.json(&show)?
            && data["item"]["id"] == MAPPING_UNIT
            && page["total"] == 3
            && data["blocks"][0]["when"]["start"].is_string()
            && data["prerequisites"][0]["id"] == READ_SPEC_UNIT
            && data["dependents"][0]["id"] == TEST_UNIT,
        "both CLI names must return the same version and direct links: {page}"
    );
    let today: Value = serde_json::from_str(&short(&["today", "--date", "2026-11-20", "--json"])?)?;
    // The storage projection groups by source. Today is chronological.
    let by_source = |rows: &Value| -> Result<Vec<String>> {
        let mut values = rows
            .as_array()
            .context("calendar items")?
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>();
        values.sort_unstable();
        Ok(values)
    };
    ensure!(
        today["version"].is_string()
            && today["version"] == page["version"]
            && by_source(&today["data"]["items"])? == by_source(planned)?,
        "the daemon's calendar must include the TUI time block at the same version: {today}"
    );
    Ok(())
}
