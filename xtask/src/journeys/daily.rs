use super::*;

pub(crate) fn daily(bin_dir: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let source = Workspace::new(bin_dir, &scratch.path().join("source"))?;
    source.cli(&["init"])?;
    let service = source.start()?;
    ensure!(
        source.cli(&["next", "--ids"])?.is_empty(),
        "expected empty workspace"
    );
    let add = |args: &[&str]| -> Result<String> {
        let id = source.cli(args)?;
        ensure!(id.trim().len() == 36, "missing ID from {args:?}");
        Ok(id.trim().to_owned())
    };
    let a = add(&["add", "Draft", "--ids"])?;
    let b = add(&["add", "Check", "--after", &a, "--ids"])?;
    let c = add(&["add", "Publish", "--after", &b, "--ids"])?;
    ensure!(
        source.cli(&["next", "--ids"])?.trim() == a && source.show(&c)?["item"]["blocked"] == true,
        "wrong initial readiness"
    );
    let plan = source.json(&[
        "plan",
        "draft",
        "--schedule",
        &a,
        "2030-10-01T09:00",
        "10:00",
        "--due",
        &b,
        "2030-10-02",
    ])?;
    let id = text(&plan["id"])?;
    ensure!(
        plan["status"] == "draft"
            && ids(&plan["rows"])? == [&a, &b]
            && list(&source.show(&a)?["blocks"])?.is_empty(),
        "draft changed work"
    );
    let applied = source.json(&["plan", "apply", id, "--proof", text(&plan["proof"])?])?;
    ensure!(applied["status"] == "applied", "plan was not applied");

    // Reverse the chain, include a duplicate, then repeat after restart and migration.
    let input = format!("{b}\n{a}\n{b}\n");
    let done = |ws: &Workspace| -> Result<Value> {
        let reply: Value =
            serde_json::from_str(&ws.input(&["done", "--stdin", "--json"], Some(&input))?)?;
        ensure!(
            reply["schema"] == "mcb.done_batch/v1"
                && reply.get("projection_warning").is_some_and(|w| w.is_null())
                && ids(&reply["items"])? == [&b, &a],
            "wrong receipt {reply}"
        );
        Ok(reply)
    };
    let receipt = done(&source)?;
    ensure!(
        ids(&receipt["unlocked"])? == [&c],
        "expected only C to unlock"
    );
    let events = source.events()?;
    ensure!(
        events.len() == 2
            && events[0]["event"]["work_unit_id"] == a
            && events[1]["event"]["work_unit_id"] == b
            && text(&events[0]["event"]["event_id"])? != text(&events[1]["event"]["event_id"])?,
        "events must follow dependencies"
    );
    for (index, event) in events.iter().enumerate() {
        ensure!(
            text(&event["event"]["event_id"])? == text(&receipt["items"][1 - index]["event_id"])?,
            "event not in receipt"
        );
    }
    // The timed benchmark uses OS pipes. Exercise an actual user shell here as well.
    let bash = if Path::new("/bin/bash").is_file() {
        "/bin/bash"
    } else {
        "/run/current-system/sw/bin/bash"
    };
    let piped = source.command(bash)
        .args(["--noprofile", "--norc", "-o", "pipefail", "-c",
            r#"printf '%s\n' "$2" "$3" | "$1" show --stdin --summary --ids | "$1" done --stdin --json"#,
            "mcb-pipeline"])
        .arg(bin_dir.join("mcbtodo")).args([&b, &a])
        .output()?;
    ensure!(
        piped.status.success(),
        "shell pipeline failed: {}",
        String::from_utf8_lossy(&piped.stderr)
    );
    let replay_receipt: Value = serde_json::from_slice(&piped.stdout)?;
    ensure!(
        ids(&replay_receipt["items"])? == [&b, &a]
            && list(&replay_receipt["unlocked"])?.is_empty()
            && source.events()? == events,
        "shell replay duplicated effects or changed receipt order"
    );
    drop(service);

    let replay = |ws: &Workspace| -> Result<()> {
        let _service = ws.start()?;
        let repeated = done(ws)?;
        ensure!(
            list(&repeated["unlocked"])?.is_empty()
                && list(&repeated["items"])?
                    .iter()
                    .all(|row| row.get("event_id") == Some(&Value::Null)),
            "duplicate unlock or event"
        );
        ensure!(
            ws.events()? == events && ws.cli(&["next", "--ids"])?.trim() == c,
            "replay changed history or readiness"
        );
        let first = ws.show(&a)?;
        let second = ws.show(&b)?;
        ensure!(
            first["item"]["status"] == "completed"
                && second["item"]["status"] == "completed"
                && first["revision"] == receipt["items"][1]["revision"]
                && second["revision"] == receipt["items"][0]["revision"]
                && ws.show(&c)?["item"]["blocked"] == false,
            "inconsistent restored status"
        );
        ensure!(
            first["blocks"][0]["when"]["start"] == "2030-10-01T09:00:00Z"
                && second["item"]["deadline"]["value"] == "2030-10-02"
                && ws.json(&["plan", "show", id])?["status"] == "applied",
            "plan or schedule lost"
        );
        ws.cli(&["validate"])?;
        Ok(())
    };
    replay(&source).context("restarting the original workspace")?;
    let archive = scratch.path().join("backup");
    let target = scratch.path().join("target");
    let backup = archive.to_str().context("backup path")?;
    source.cli(&["backup", backup])?;
    source.cli(&["backup", "--verify", backup])?;
    source.cli(&["restore", backup, target.to_str().context("target path")?])?;
    let restored = Workspace::new(bin_dir, &target)?;
    ensure!(
        restored
            .paths
            .state_dir()
            .join("automation-paused")
            .is_file(),
        "automation not paused after restore"
    );
    replay(&restored).context("replaying a restored workspace")?;
    println!(
        "Daily journey passed (empty workspace, dependencies, plan, batch, restart, verified restore)"
    );
    Ok(())
}
