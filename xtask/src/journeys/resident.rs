//! The public CLI creates every fact. No fixture database or internal SQL.
use super::*;

pub(crate) fn resident(bin: &Path) -> Result<()> {
    let scratch = private_dir(&std::env::temp_dir())?;
    let ws = Workspace::new(bin, scratch.path())?;
    let read = |args: &[&str]| -> Result<Value> { Ok(serde_json::from_str(&ws.cli(args)?)?) };
    let status = || read(&["workspace", "status"]);
    let start = read(&["workspace", "init", "Release"])?;
    ensure!(start["seq"] == 0, "root must start empty");
    let mut daemon = ws.start()?;
    let scope = read(&["workspace", "scope", "Publishing", "--project"])?;
    let home = text(&scope["created"][0])?;
    let draft = ws.cli(&["add", "Draft", "--to", home, "--ids"])?;
    let review = ws.cli(&["add", "Check", "--after", "Draft", "--ids"])?;
    let publish = ws.cli(&["add", "Publish", "--after", "Check", "--ids"])?;
    let (a, b, c) = (draft.trim(), review.trim(), publish.trim());
    let note: Value = serde_json::from_str(&ws.input(
        &["workspace", "resource", "put", "--home", home],
        Some("# Release notes\n"),
    )?)?;
    let doc = text(&note["created"][0])?;
    for owner in [home, a, b] {
        ws.cli(&["workspace", "link", owner, doc])?;
    }
    ws.cli(&["due", a, "2026-12-19"])?;
    ws.cli(&[
        "--timezone",
        "Asia/Shanghai",
        "schedule",
        a,
        "2026-12-19T23:15",
        "2026-12-20T00:00",
    ])?;
    ensure!(
        ws.cli(&["why", b, "--ids"])?.trim() == a,
        "expected a blocked successor"
    );
    let view = |name, day| ws.json(&["--timezone", "Asia/Shanghai", name, "--date", day]);
    let today = view("today", "2026-12-19")?;
    let tomorrow = view("review", "2026-12-20")?;
    let row = &tomorrow["rows"][0];
    ensure!(
        today["cursor"] == tomorrow["cursor"]
            && row["item"]["id"] == a
            && row["yesterday"] == true
            && row["unscheduled"] == true
            && row["overdue"] == true,
        "midnight must not change facts"
    );
    let base = ws.cli(&["workspace", "head"])?;
    let prepared = ws.input(
        &["done", "--stdin", "--prepare"],
        Some(&format!("{b}\n{a}\n{b}\n")),
    )?;
    let apply = || ws.input(&["workspace", "apply"], Some(&prepared));
    let page = || ws.input(&["workspace", "changes", "--after", "-"], Some(&base));
    let receipt = apply()?;
    let result: Value = serde_json::from_str(&receipt)?;
    ensure!(
        result["completed"] == serde_json::json!([a, b])
            && result["unlocked"] == serde_json::json!([c]),
        "wrong completion order or unlock set"
    );
    let hot = page()?;
    ensure!(
        status()?["memory_pages"] == 1 && ws.cli(&["next", "--ids"])?.trim() == c,
        "missed warm publication"
    );
    daemon.stop()?;
    // Remove only the killed fixture's stale socket, so the readiness
    // check cannot mistake an offline CLI fallback for the new daemon.
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    let mut daemon = ws.start()?;
    ensure!(
        receipt == apply()? && hot == page()?,
        "changed receipt or replay after restart"
    );
    let state = status()?;
    ensure!(
        state["published"] == 0 && state["journal_pages"] == 1,
        "replayed a command or bypassed the owner"
    );
    let commit = text(&result["commit"])?;
    let preview = ws.json(&["undo", commit, "--preview"])?;
    ws.cli(&["undo", commit, "--confirm", text(&preview["proof"])?])?;
    ensure!(
        receipt == apply()? && ws.cli(&["next", "--ids"])?.trim() == a,
        "undo/retry reapplied completion"
    );
    ensure!(
        ws.cli(&["workspace", "resource", "read", doc])? == "# Release notes\n",
        "body lost"
    );
    let final_view = view("workbench", "2026-12-20")?;
    let committed = read(&["workspace", "show"])?;
    ensure!(
        list(&committed["events"])?.len() == 4
            && list(&committed["items"])?.len() == 3
            && list(&committed["resources"])?.len() == 1
            && committed["cursor"] == final_view["cursor"]
            && status()?["published"] == 1,
        "wrong facts after undo"
    );
    daemon.stop()?;
    ensure!(
        read(&["workspace", "show"])? == committed,
        "independent reopen disagrees"
    );
    println!(
        "Resident journey passed (two days, shared notes, batch, restart, journal, retry, undo, {} commits)",
        committed["cursor"]["seq"]
    );
    crew::proof::parity(bin)
}

/// Return the prerequisite and its blocked successor.
pub(crate) fn seed_resident(ws: &Workspace, items: usize) -> Result<(String, String)> {
    use serde_json::json;
    let root: Value = serde_json::from_str(&ws.cli(&["workspace", "init", "Check"])?)?;
    let id = |n| format!("60000000-0000-4000-9000-{n:012}");
    let mut actions: Vec<_> = (0..items).map(|n| {
        let deps = if n == 1 { vec![id(0)] } else { vec![] };
        json!({"op":"add","home":root["root"],"id":id(n),"title":format!("work-{n:04}"),"requires":deps})
    }).collect();
    actions.push(json!({"op":"due","id":id(1),"due":"2026-12-19"}));
    let seed = json!({"request_id":id(items),"base":root,"actions":actions});
    ws.input(&["workspace", "apply"], Some(&seed.to_string()))?;
    Ok((id(0), id(1)))
}

// Keep process startup, request preparation, IPC and stdout in this clock.
// Data generation and owner startup are outside it. Every CLI invocation is
// a fresh process, including the warm reads. Compare the same answers.
pub(crate) fn resident_cli(bin: &Path, samples: usize) -> Result<()> {
    use serde_json::json;
    for sample in 0..samples {
        for case in 0..4 {
            let case = (sample + case) % 4;
            let live = case & 1 == 1;
            let items = if case < 2 { 3 } else { 3073 };
            let scratch = private_dir(&std::env::temp_dir())?;
            let ws = Workspace::new(bin, scratch.path())?;
            let (prerequisite, successor) = seed_resident(&ws, items)?;
            let _owner = live.then(|| ws.start()).transpose()?;
            let measure = |args: &[&str]| -> Result<(Value, u128)> {
                let start = Instant::now();
                let reply = ws.cli(args)?;
                let elapsed = start.elapsed().as_nanos();
                Ok((serde_json::from_str(&reply)?, elapsed))
            };
            let query = ["today", "--date", "2026-12-19", "--json"];
            let (prior, _) = measure(&query)?;
            let (hot, hot_ns) = measure(&query)?;
            ensure!(
                hot == prior && hot["rows"][0]["ready"] == false,
                "expected blocked work"
            );
            let (receipt, done_ns) = measure(&["done", &prerequisite, "--json"])?;
            let (today, today_ns) = measure(&query)?;
            let (next, next_ns) = measure(&["next", "--limit", "1", "--json"])?;
            let (status, _) = measure(&["workspace", "status"])?;
            ensure!(
                receipt["unlocked"] == json!([successor])
                    && receipt["cursor"]["seq"] == 2
                    && today["cursor"] == receipt["cursor"]
                    && next["cursor"] == today["cursor"]
                    && list(&today["rows"])?.len() == 1
                    && today["rows"][0]["ready"] == true
                    && today["rows"][0]["item"]["id"] == successor
                    // Next is current-day, Today has a fixed civil date.
                    && list(&next["rows"])?.len() == 1
                    && next["rows"][0]["ready"] == true
                    && today["rows"][0]["item"] == next["rows"][0]["item"]
                    && status["published"] == u64::from(live),
                "inconsistent facts (resident={live}) {receipt} {today} {next} {status}"
            );
            println!(
                "{}",
                json!({"sample":sample+1,"items":items,"live":live,"hot_ns":hot_ns,
                "done_ns":done_ns,"today_ns":today_ns,"next_ns":next_ns})
            );
        }
    }
    Ok(())
}
