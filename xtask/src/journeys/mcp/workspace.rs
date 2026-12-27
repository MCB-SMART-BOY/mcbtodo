//! Live CLI and MCP clients sharing a root-bound Meros owner.
use super::*;

// Compare end-to-end calls for the exact same edit, alternating which goes
// first. Session::call includes parsing text and structured content. Byte
// counts measure compact structuredContent only, outside the timed path.
pub(crate) fn mcp_board(bin: &Path, samples: usize) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let ws = Workspace::new(bin, scratch.path())?;
    let root: Value = serde_json::from_str(&ws.cli(&["workspace", "init", "Planning"])?)?;
    let id = |n| format!("60000000-0000-4000-9000-{n:012}");
    let actions: Vec<_> = (0..256)
        .map(|n| json!({"op":"add","home":root["root"],"id":id(n),"title":format!("work-{n:04}")}))
        .collect();
    let seed = json!({"request_id":id(256),"base":root,"actions":actions});
    ws.input(&["workspace", "apply"], Some(&seed.to_string()))?;
    let _owner = ws.start()?;
    let mut client = Session::reader(&ws)?;
    let mut previous = client.call("daily_workbench", json!({"date":DATE}))?;
    ensure!(
        list(&previous["view"]["rows"])?.len() == 256,
        "expected the complete initial workbench"
    );
    for sample in 0..samples {
        let title = format!("changed-{sample:05}");
        ws.cli(&["edit", &id(0), &title])?;
        let full = json!({"date":DATE});
        let patch = json!({"date":DATE,"previous_date":DATE,"base":previous["view"]["cursor"]});
        let mut measure = |args| -> Result<(Value, u128)> {
            let start = Instant::now();
            let data = client.call("daily_workbench", args)?;
            Ok((data, start.elapsed().as_nanos()))
        };
        let ((all, full_ns), (delta, delta_ns)) = if sample % 2 == 0 {
            (measure(full)?, measure(patch)?)
        } else {
            let changed = measure(patch)?;
            (measure(full)?, changed)
        };
        ensure!(
            delta["reset"] == false
                && all["reset"] == true
                && delta["view"]["cursor"] == all["view"]["cursor"]
                && list(&delta["view"]["rows"])?.len() == 1
                && list(&all["view"]["rows"])?.len() == 256
                && delta["view"]["rows"][0]["item"]["title"] == title
                && delta["view"]["rows"][0] == all["view"]["rows"][0],
            "single-row MCP response differs from full refresh"
        );
        println!(
            "{}",
            json!({"sample":sample+1,"items":256,"full_ns":full_ns,"delta_ns":delta_ns,
            "full_bytes":serde_json::to_vec(&all)?.len(),"delta_bytes":serde_json::to_vec(&delta)?.len()})
        );
        previous = all;
    }
    client.finish()
}

// Both stdio sessions stay connected across an owner restart. The CLI reads
// the same preview, races a decision and verifies the durable business facts.
pub(super) fn single_root(ws: &Workspace, codex: Option<&Path>) -> Result<()> {
    ws.cli(&["workspace", "init", "Daily"])?;
    let mut daemon = ws.start()?;
    let first = ws.cli(&["add", "写报告", "--ids"])?;
    let a = first.trim();
    let next = ws.cli(&["add", "发布", "--after", a, "--ids"])?;
    let b = next.trim();
    ws.cli(&["schedule", a, "2026-12-18T09:00", "10:00"])?;
    ensure!(
        !ws.command("mcbtodo")
            .args(["mcp", "serve", "--allow-daily-writes"])
            .output()?
            .status
            .success(),
        "Markdown delegation accepted for a SQLite plan"
    );
    let mut reader = Session::handshake(ws, false)?;
    let mut planner = Session::planner(ws)?;
    let tools = reader.inventory()?;
    let delegated = planner.inventory()?;
    reader.rejected(
        "daily_workbench",
        json!({"previous_date":DATE}),
        "invalid_arguments",
    )?;
    for name in ["daily_plan_revise", "daily_plan_apply", "daily_plan_undo"] {
        ensure!(
            tools.get(name).is_none() && delegated[name]["annotations"]["destructiveHint"] == true,
            "unexpected {name} permissions"
        );
        reader.denied(name, json!({}))?;
    }
    for name in [
        "propose_graph_diff",
        "daily_done",
        "daily_add",
        "workspace_submit",
        "workspace_apply",
    ] {
        ensure!(
            delegated.get(name).is_none(),
            "unexpected {name} in delegated session"
        );
        planner.denied(name, json!({}))?;
    }
    let board = reader.call("daily_workbench", json!({"date":DATE}))?;
    let view = &board["view"];
    let row = &view["rows"][0];
    let base = &view["cursor"];
    let follow = json!({"date":DATE,"base":base,"previous_date":DATE});
    ensure!(
        board["reset"] == true
            && row["yesterday"] == true
            && row["item"]["id"] == a
            && *view == ws.json(&["workbench", "--date", DATE])?
            && reader.call("daily_why", json!({"target":b}))?["rows"][0]["blocked_by"]
                == json!([a]),
        "CLI and MCP workbench disagree"
    );
    let revision = &base["digest"];
    let edits = json!([
        {"action":"move","id":a,"expected_revision":revision,"original":row["item"]["block"],"start":"2026-12-19T09:00","end":"10:00"},
        {"action":"edit","id":a,"expected_revision":revision,"title":"校订报告"},
        {"action":"due","id":b,"expected_revision":revision,"date":DATE}
    ]);
    reader.rejected(
        "daily_plan_draft",
        json!({"edits":edits,"apply":true}),
        "invalid_arguments",
    )?;
    let plan = reader.call("daily_plan_draft", json!({"edits":edits}))?;
    let id = text(&plan["id"])?;
    let shown = || -> Result<_> {
        let mut value = ws.json(&["plan", "show", id])?;
        ensure!(
            value
                .as_object_mut()
                .context("Expected a plan")?
                .remove("schema")
                == Some(json!("mcb.plan")),
            "Unexpected plan schema"
        );
        Ok(value)
    };
    let reviewed = |p: &Value| json!({"id":id,"proof":p["proof"]});
    ensure!(
        shown()? == plan && plan["source"] == "MCP" && plan["status"] == "draft",
        "different shared previews"
    );
    if let Some(binary) = codex {
        let mut other = Session::codex(ws, binary, false)?;
        ensure!(
            other.call("daily_plan_show", json!({"id":id}))? == plan
                && other.call("daily_workbench", json!({"date":DATE}))?["plans"][0]["id"] == id,
            "Codex could not continue a draft from a different MCP client"
        );
        other.finish()?;
    }
    reader.denied("daily_plan_apply", reviewed(&plan))?;
    let stale = reader.rejected("daily_plan_draft", json!({"edits":edits}), "stale_version")?;
    ensure!(
        stale["outcome"] == "rejected"
            && stale["code"] == "conflict"
            && stale["action"] == "refresh"
    );
    let draft = reader.call("daily_workbench", follow.clone())?;
    ensure!(
        draft["reset"] == false
            && list(&draft["view"]["rows"])?.is_empty()
            && ids(&draft["plans"])? == [id],
        "draft changed work or skipped the plan subscriber"
    );
    // A concurrent CLI edit invalidates exactly the decision we reviewed.
    ws.cli(&["edit", a, "草稿"])?;
    let expired = planner.rejected("daily_plan_apply", reviewed(&plan), "stale_plan_proof")?;
    ensure!(
        expired["outcome"] == "rejected"
            && expired["action"] == "check_plan"
            && expired["code"] == "conflict"
            && expired["plan_id"] == id
            && expired.get("proof").is_none()
    );
    let local = planner.rejected(
        "daily_plan_revise",
        json!({"id":id,"only":[1],"proof":plan["proof"]}),
        "stale_plan_proof",
    )?;
    ensure!(
        local["outcome"] == "not_sent" && local["action"] == "check_plan" && local["plan_id"] == id
    );
    let fresh = reader.call("daily_plan_show", json!({"id":id}))?;
    ensure!(
        fresh["proof"] != plan["proof"] && fresh["rows"][1]["before"] == "草稿",
        "stale preview"
    );
    let choose = |only: Value| json!({"id":id,"proof":fresh["proof"],"only":only});
    planner.rejected("daily_plan_revise", choose(json!([0])), "invalid_arguments")?;
    planner.rejected(
        "daily_plan_revise",
        choose(json!([1, 1])),
        "invalid_arguments",
    )?;
    let revised = planner.call("daily_plan_revise", choose(json!([1, 2])))?;
    ensure!(
        revised["rows"][2]["selected"] == false && shown()? == revised,
        "partial acceptance lost"
    );
    planner.rejected("daily_plan_apply", reviewed(&fresh), "stale_plan_proof")?;
    let current = reader.call("daily_show", json!({"target":a}))?;
    let mut alternatives = edits;
    for edit in alternatives
        .as_array_mut()
        .context("expected original draft")?
    {
        edit["expected_revision"] = current["cursor"]["digest"].clone();
    }
    alternatives[1]["title"] = json!("校订终稿");
    let revised = planner.call(
        "daily_plan_revise",
        json!({"id":id,"proof":revised["proof"],"only":[1,2],"edits":alternatives}),
    )?;
    ensure!(
        shown()? == revised && revised["rows"][1]["after"] == "校订终稿",
        "replacement not visible"
    );
    let cursor = &reader.call("daily_show", json!({"target":a}))?["cursor"];
    let applied = planner.call("daily_plan_apply", reviewed(&revised))?;
    let retry = planner.call("daily_plan_apply", reviewed(&revised))?;
    let changes = json!({"base":cursor,"limit":1});
    let page = reader.call("workspace_changes", changes.clone())?;
    let changed = reader.call("daily_workbench", follow.clone())?;
    ensure!(
        applied == retry
            && applied["status"] == "applied"
            && shown()? == applied
            && list(&page["batches"])?.len() == 1
            && page["batches"][0]["cursor"] == page["head"]
            && changed["view"]["cursor"] == page["head"]
            && changed["reset"] == false
            && list(&changed["view"]["rows"])?.len() == 1
            && changed["view"]["rows"][0]["item"]["title"] == "校订终稿"
            && changed["view"]["rows"][0]["today"] == true
            && ws.json(&["show", b])?["rows"][0]["item"].get("due") == Some(&Value::Null),
        "partial adoption was not a single durable decision"
    );
    let tomorrow = reader.call(
        "daily_workbench",
        json!({"date":"2026-12-20","base":page["head"],"previous_date":DATE}),
    )?;
    ensure!(
        tomorrow["reset"] == true && tomorrow["view"]["rows"][0]["yesterday"] == true,
        "missed day rollover"
    );
    daemon.stop()?;
    reader.rejected("daily_workbench", json!({}), "unavailable")?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    let mut daemon = ws.start()?;
    ensure!(
        page == reader.call("workspace_changes", changes)?
            && shown()? == applied
            && reader.call("daily_workbench", follow)?["reset"] == true,
        "recovery lost plan or replay"
    );
    reader.denied("daily_plan_undo", reviewed(&applied))?;
    let undone = planner.call("daily_plan_undo", reviewed(&applied))?;
    let restored = reader.call("daily_show", json!({"target":a}))?;
    ensure!(
        undone["status"] == "undone"
            && shown()? == undone
            && restored["rows"][0]["item"]["title"] == "草稿"
            && restored["rows"][0]["item"]["block"] == row["item"]["block"],
        "undo lost another client's edit"
    );
    scoped_session(ws, &mut reader, a, id)?;
    segmented_plan(ws, &mut reader, &mut planner)?;
    // A live connection must not read a replacement workspace, even at the
    // same path, or exercise its delegated permissions against that root.
    daemon.stop()?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    fs::rename(ws.paths.vault_root(), ws.paths.home_dir().join("original"))?;
    ws.cli(&["workspace", "init", "Replacement"])?;
    let _other = ws.start()?;
    reader.rejected("daily_plan_list", json!({}), "root_changed")?;
    planner.rejected("daily_plan_undo", reviewed(&applied), "root_changed")?;
    reader.finish()?;
    planner.finish()
}

// Use real MCP and CLI processes. The first two destinations deliberately
// coincide with other rows' original intervals, so validating one row at a
// time or replaying the primary slot three times would lose data.
fn segmented_plan(ws: &Workspace, reader: &mut Session, planner: &mut Session) -> Result<()> {
    let added = ws.cli(&["add", "三段研读", "--ids"])?;
    let id = added.trim();
    ws.cli(&["schedule", id, "2027-01-04T09:00", "10:00"])?;
    ws.cli(&["schedule", id, "2027-01-05T09:00", "10:00", "--append"])?;
    ws.cli(&["schedule", id, "2027-01-06T09:00", "10:00", "--append"])?;
    let show = || -> Result<Value> { Ok(ws.json(&["show", id])?["rows"][0]["item"].take()) };
    let old = show()?;
    let current = reader.call("daily_show", json!({"target":id}))?;
    let item = &current["rows"][0]["item"];
    ensure!(item["extra_blocks"] == old["extra_blocks"] && list(&item["extra_blocks"])?.len() == 2);
    let edits: Vec<Value> = [
        &item["block"],
        &item["extra_blocks"][0],
        &item["extra_blocks"][1],
    ]
    .into_iter()
    .enumerate()
    .map(|(idx, original)| {
        json!({
        "action":"move","id":id,"original":original,
        "expected_revision":current["cursor"]["digest"],
        "start":format!("2027-01-0{}T09:00",idx+5),"end":"10:00"})
    })
    .collect();
    let draft = reader.call("daily_plan_draft", json!({"edits":edits}))?;
    ensure!(
        list(&draft["issues"])?.is_empty() && list(&draft["rows"])?.len() == 3 && show()? == old,
        "draft should cover all three intervals without changing work: {draft}"
    );
    let decision = |p: &Value| json!({"id":p["id"],"proof":p["proof"]});
    let applied = planner.call("daily_plan_apply", decision(&draft))?;
    let after = show()?;
    ensure!(
        after["block"] == old["extra_blocks"][0]
            && after["extra_blocks"][0] == old["extra_blocks"][1]
            && after["extra_blocks"][1]["start"] == "2027-01-07T09:00:00Z"
            && list(&after["extra_blocks"])?.len() == 2,
        "MCP shift and CLI readback disagree: {after}"
    );
    planner.call("daily_plan_undo", decision(&applied))?;
    let restored = show()?;
    ensure!(
        restored["block"] == old["block"] && restored["extra_blocks"] == old["extra_blocks"],
        "undo did not restore the complete schedule"
    );
    println!("MCP three-interval move, CLI readback and atomic undo passed");
    Ok(())
}

fn scoped_session(
    ws: &Workspace,
    root: &mut Session,
    outside: &str,
    outside_plan: &str,
) -> Result<()> {
    let created: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "发布"])?)?;
    let scope = text(&created["created"][0])?;
    let child: Value =
        serde_json::from_str(&ws.cli(&["workspace", "scope", "子范围", "--home", scope])?)?;
    let nested = ws.cli(&[
        "add",
        "仅子范围",
        "--to",
        text(&child["created"][0])?,
        "--ids",
    ])?;
    let inside = ws.cli(&["add", "核实清单", "--to", scope, "--ids"])?;
    let item = inside.trim();
    let week = root.call("daily_week", json!({"date":DATE}))?;
    ensure!(
        week == ws.json(&["week", "--date", DATE])? && week["scope"].is_null(),
        "unscoped MCP week differs from CLI"
    );
    let scopes = root.call("workspace_scopes", json!({}))?;
    ensure!(ids(&scopes["scopes"])?.contains(&scope), "scope discovery");
    ensure!(
        !ws.command("mcbtodo")
            .args(["mcp", "serve", "--scope", outside])
            .output()?
            .status
            .success(),
        "accepted work UUID as a scope"
    );
    let mut session = Session::scoped(ws, scope, false)?;
    let tools = session.inventory()?;
    for name in [
        "workspace_changes",
        "workspace_scopes",
        "workspace_submit",
        "daily_plan_apply",
    ] {
        ensure!(tools.get(name).is_none(), "scope leaked {name}");
        session.denied(name, json!({}))?;
    }
    let week = session.call("daily_week", json!({"date":DATE}))?;
    ensure!(
        week == ws.json(&["--scope", scope, "week", "--date", DATE])?
            && week["scope"] == scope
            && week["rows"][0]["id"] == item
            && list(&week["rows"])?.len() == 1
            && !week.to_string().contains("execution"),
        "scoped MCP week differs from CLI"
    );
    let board = session.call("daily_workbench", json!({"date":DATE}))?;
    ensure!(
        list(&board["view"]["rows"])?.len() == 1
            && board["view"]["rows"][0]["item"]["id"] == item
            && board.get("scopes").is_none()
            && board["view"] == ws.json(&["--scope", scope, "workbench", "--date", DATE])?
            && list(&board["plans"])?.is_empty(),
        "unexpected scope view"
    );
    session.rejected("daily_show", json!({"target":outside}), "invalid_request")?;
    session.rejected(
        "daily_plan_show",
        json!({"id":outside_plan}),
        "invalid_request",
    )?;
    let revision = &board["view"]["cursor"]["digest"];
    let due = |id| json!({"action":"due","id":id,"date":DATE,"expected_revision":revision});
    ensure!(
        root.call("daily_show", json!({"target":item}))?["rows"][0]["item"]["id"] == item,
        "global view omitted a child scope"
    );
    root.rejected(
        "daily_plan_draft",
        json!({"edits":[due(item)]}),
        "invalid_request",
    )?;
    session.rejected(
        "daily_plan_draft",
        json!({"edits":[due(item),due(outside)]}),
        "invalid_request",
    )?;
    let link =
        json!({"action":"depend","id":item,"prerequisite":outside,"expected_revision":revision});
    session.rejected(
        "daily_plan_draft",
        json!({"edits":[link]}),
        "invalid_request",
    )?;
    let draft = session.call("daily_plan_draft", json!({"edits":[due(item)]}))?;
    root.rejected(
        "daily_plan_show",
        json!({"id":draft["id"]}),
        "invalid_request",
    )?;
    let id = text(&draft["id"])?;
    let proposal = ws.json(&["--scope", scope, "plan", "show", id])?;
    let hint = ws.cli(&["--scope", scope, "plan", "show", id])?;
    ensure!(
        hint.contains(&format!(
            "--scope {scope} plan apply {id} --proof {}",
            text(&proposal["proof"])?
        )),
        "lost scope in the approval command"
    );
    ensure!(
        proposal["proof"] == draft["proof"],
        "another client could not review the agent draft"
    );
    let applied = ws.json(&[
        "--scope",
        scope,
        "plan",
        "apply",
        id,
        "--proof",
        text(&proposal["proof"])?,
    ])?;
    ensure!(
        applied["status"] == "applied"
            && session.call("daily_show", json!({"target":item}))?["rows"][0]["item"]["due"]
                == DATE,
        "scope decision missing from MCP"
    );
    ws.cli(&[
        "--scope",
        scope,
        "plan",
        "undo",
        id,
        "--proof",
        text(&applied["proof"])?,
    ])?;
    ws.cli(&["workspace", "collect", scope, nested.trim()])?;
    let collected = session.call("daily_show", json!({"target":nested.trim()}))?;
    ensure!(
        collected["rows"][0]["item"]["id"] == nested.trim(),
        "missing directly collected work"
    );
    ensure!(
        session.call("daily_plan_show", json!({"id":id}))?["status"] == "undone"
            && ids(&session.call("daily_plan_list", json!({}))?["plans"])? == [text(&draft["id"])?],
        "scoped proposal missing"
    );
    delegated_work(ws, &mut session, scope, item, outside, &draft)?;
    session.finish()
}

fn delegated_work(
    ws: &Workspace,
    session: &mut Session,
    scope: &str,
    item: &str,
    outside: &str,
    draft: &Value,
) -> Result<()> {
    let day = session.call("daily_workbench", json!({"date":DATE}))?;
    let base = &day["view"]["cursor"];
    let mut actor = Session::scoped(ws, scope, true)?;
    let catalog = actor.inventory()?;
    let submit = "workspace_submit";
    ensure!(
        day["scope"] == scope
            && catalog[submit]["annotations"]["destructiveHint"] == true
            && catalog.get("daily_plan_apply").is_none()
            && catalog.get("workspace_changes").is_none(),
        "work delegation mixed with plan or log access"
    );
    actor.denied(
        "daily_plan_apply",
        json!({"id":draft["id"],"proof":draft["proof"]}),
    )?;
    let key = |n| format!("70000000-0000-4000-9000-{n:012}");
    let request = |n, base: &Value, actions: Value| json!({"request":{"request_id":key(n),"base":base,"actions":actions}});
    let new = key(10);
    let add = json!({"op":"add","id":new,"home":scope,"title":"送审","requires":[item]});
    let edit = json!({"op":"due","id":new,"due":DATE});
    let create = request(1, base, json!([add, edit]));
    session.denied(submit, create.clone())?;
    for forbidden in [
        json!({"op":"edit","id":outside,"title":"overreach"}),
        json!({"op":"add","id":new,"home":base["root"],"title":"wrong scope"}),
        json!({"op":"require","id":item,"prerequisite":outside,"present":true}),
        json!({"op":"scope","id":new,"home":scope,"name":"forbidden"}),
        json!({"op":"put","id":new,"home":scope,"media":"text/plain","text":"forbidden"}),
        json!({"op":"undo","commit":new}),
    ] {
        let code = if matches!(forbidden["op"].as_str(), Some("scope" | "put" | "undo")) {
            "invalid_arguments"
        } else {
            "permission_denied"
        };
        actor.rejected(submit, request(1, base, json!([forbidden])), code)?;
    }
    let receipt = actor.call(submit, create.clone())?;
    ensure!(
        receipt["created"] == json!([new]) && actor.call(submit, create)? == receipt,
        "work admission or receipt replay failed"
    );
    actor.rejected(submit, request(1, base, json!([add])), "conflict")?;
    let change = json!([{"op":"done","items":[item]}]);
    actor.rejected(submit, request(2, base, change.clone()), "stale_version")?;
    let complete = request(2, &receipt["cursor"], change);
    let done = actor.call(submit, complete.clone())?;
    let replay: Value = serde_json::from_str(&ws.cli(&["workspace", "receipt", &key(2)])?)?;
    ensure!(
        replay == done && done["unlocked"] == json!([new]) && list(&done["events"])?.len() == 1,
        "workspace receipt or downstream unlock missing"
    );
    actor.finish()?;
    let mut replacement = Session::scoped(ws, scope, true)?;
    let reopened = replacement.call(
        submit,
        request(3, &done["cursor"], json!([{"op":"reopen","items":[item]}])),
    )?;
    ensure!(
        replacement.call(submit, complete)? == done
            && session.call("daily_why", json!({"target":new}))?["rows"][0]["blocked_by"]
                == json!([item])
            && session.call("daily_today", json!({"date":DATE}))?["cursor"] == reopened["cursor"],
        "retry after agent replacement changed work"
    );
    for malformed in [
        json!({"op":"due","id":new}),
        json!({"op":"schedule","id":new}),
        json!({"op":"record_plan","record":draft}),
    ] {
        replacement.rejected(
            submit,
            request(4, &reopened["cursor"], json!([malformed])),
            "invalid_arguments",
        )?;
    }
    let block = json!({"start":"2026-12-19T11:00:00Z","end":"2026-12-19T11:30:00Z"});
    let revise = json!([
        {"op":"edit","id":new,"title":"核对"},
        {"op":"schedule","id":new,"block":block},
        {"op":"require","id":new,"prerequisite":item,"present":false}
    ]);
    let scheduled = replacement.call(submit, request(4, &reopened["cursor"], revise))?;
    let observed = session.call("daily_show", json!({"target":new}))?;
    let row = &observed["rows"][0];
    ensure!(
        row["item"]["title"] == "核对" && row["item"]["block"] == block && row["ready"] == true,
        "schedule or dependency update missing from other client"
    );
    let defer = json!([
        {"op":"due","id":new,"due":null},
        {"op":"schedule","id":new,"block":null},
        {"op":"inbox","id":new,"present":true}
    ]);
    replacement.call(submit, request(5, &scheduled["cursor"], defer))?;
    let inbox = session.call("daily_inbox", json!({}))?;
    ensure!(
        list(&inbox["rows"])?
            .iter()
            .any(|row| row["item"]["id"] == new),
        "deferred work missing from other client's inbox"
    );
    replacement.finish()
}
