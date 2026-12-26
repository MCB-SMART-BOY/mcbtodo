//! Succession on A. Every transition is observed through the native CLI.
//! Neither a roster swap nor a service restart distributes new credentials.
use super::*;

pub(super) fn deputy(local: &Workspace, a: &Workspace, m: &Value) -> Result<()> {
    let admin = target(local, MANAGEMENT);
    let course = target(local, SEMINAR);
    denied(a, &["audit"], "permission denied")?;
    let user = cli(&admin, &["whoami"])?;
    ensure!(user["session"] == m["management"] && user["user"]["owner"] == true);
    let team = text(&m["leads"])?;
    let lead = text(&m["users"][3])?;
    ready(a, "Pack")?;
    admin.cli(&["team", "remove", team, lead])?;
    ready(a, "Release")?;
    admin.cli(&["team", "add", team, lead])?;
    ready(a, "Publish")?;
    admin.cli(&[
        "team",
        "replace",
        team,
        text(&m["users"][6])?,
        text(&m["users"][8])?,
    ])?;

    ready(a, "Cutover")?;
    grant(
        &admin,
        text(&m["scope"])?,
        text(&m["users"][0])?,
        "read,write",
    )?;
    let class = cli(&course, &["whoami"])?;
    ensure!(
        class["rights"] == json!(["read", "write"])
            && class["session"] == m["class_sessions"]["9"]
            && class["scope"] == m["class"]
    );
    delegate(&admin, &m["users"][7], &m["root_grant"], "manage")?;
    // The founder removes both personal root grants and restarts A before
    // acknowledging Cutover. Two management tickets now share one ancestor.
    let finish = ready(a, "Finish")?;
    let managers = text(&m["managers"])?;
    let old = text(&m["users"][9])?;
    let new = text(&m["users"][7])?;
    let before = cli(&admin, &["workspace", "head"])?;
    check_tickets(&admin, m, false)?;
    for args in [
        vec!["revoke", text(&m["root_grant"])?],
        vec!["team", "remove", managers, old],
        vec!["team", "replace", managers, old, text(&m["users"][2])?],
    ] {
        denied(&admin, &args, "invalid workspace request")?;
        ensure!(
            cli(&admin, &["workspace", "head"])? == before,
            "failed management change committed"
        );
    }
    let transfer = cli(&admin, &["team", "replace", managers, old, new])?;
    ensure!(
        transfer["cursor"]["seq"].as_u64() == Some(before["seq"].as_u64().context("head")? + 1)
    );
    denied(&admin, &["whoami"], "authentication failed")?;
    denied(a, &["audit"], "permission denied")?;
    let request = a.cli(&["done", &finish, "--prepare"])?;
    let result = apply(a, &request)?;
    ensure!(result["actor"]["grant"] == m["ship_write"] && result["completed"] == json!([finish]));
    println!(
        "three last-path changes rejected; deputy handed root to auditor and finished via ordinary ticket"
    );

    // After handing over the duty roster, a receipt is still evidence of
    // our work. It does not authorize another submission.
    rights(a, json!(["read", "draft"]))?;
    rights(&course, json!([]))?;
    denied(&course, &["next", "--ids"], "permission denied")?;
    let id = serde_json::from_str::<Value>(&request)?["request_id"].take();
    let head = cli(a, &["workspace", "head"])?;
    ensure!(cli(a, &["workspace", "receipt", text(&id)?])? == result);
    let rejected = apply(a, &request)
        .err()
        .context("former writer could replay")?;
    ensure!(
        rejected.to_string().contains("permission denied"),
        "unexpected replay error: {rejected}"
    );
    ensure!(cli(a, &["workspace", "head"])? == head);
    let draft: Value = serde_json::from_str(&a.input(
        &["plan", "draft", "--stdin", "--json"],
        Some(&followup().to_string()),
    )?)?;
    ensure!(draft["status"] == "draft" && draft["issues"] == json!([]));
    println!(
        "duty retired on both scopes; historical receipt readable, replay denied, independent draft submitted"
    );
    Ok(())
}

fn followup() -> Value {
    json!([{"action":"create","key":"followup","title":"Followup","requires":[]}])
}

pub(super) fn take_duty(local: &Workspace, a: &Workspace, m: &Value) -> Result<()> {
    let class = target(local, SEMINAR);
    denied(&class, &["next", "--ids"], "permission denied")?;
    reviewer(a)?;
    rights(a, json!(["read", "decide", "write"]))?;
    rights(&class, json!(["read", "write"]))?;
    denied(a, &["audit"], "permission denied")?;
    let pending = wait("outgoing deputy's follow-up", || {
        let plans = a.cli(&["plan", "list", "--ids"])?;
        for id in plans.split_whitespace() {
            let plan = a.json(&["plan", "show", id])?;
            if plan["status"] == "draft" {
                return Ok(Some(plan));
            }
        }
        Ok(None)
    })?;
    ensure!(
        pending["issues"] == json!([])
            && list(&pending["rows"])?.len() == 1
            && pending["rows"][0]["selected"] == true
            && pending["rows"][0]["edit"] == followup()[0]
    );
    let applied = a.json(&[
        "plan",
        "apply",
        text(&pending["id"])?,
        "--proof",
        text(&pending["proof"])?,
    ])?;
    ensure!(applied["status"] == "applied");
    let result = complete(a, "Followup")?;
    ensure!(result["actor"]["grant"] == m["ship_write"]);
    class.cli(&["add", "ArchiveNotes", "--ids"])?;
    let notes = complete(&class, "ArchiveNotes")?;
    ensure!(notes["actor"]["grant"] == m["course_write"]);
    println!("reviewer used the original two duty grants on independent sessions");
    Ok(())
}

pub(super) fn retire_founder(ws: &Workspace, service: &mut Daemon, m: &Value) -> Result<()> {
    ready(ws, "Cutover")?;
    wait("successor covered through the deputy", || {
        let grants = cli(ws, &["grants"])?;
        Ok(list(&grants)?
            .iter()
            .any(|g| {
                g["parent"] == m["root_grant"]
                    && g["issuer"] == m["users"][9]
                    && g["user"] == m["users"][7]
                    && g["rights"] == json!(["manage"])
                    && g["revoked"] == false
            })
            .then_some(()))
    })?;
    ws.cli(&["revoke", text(&m["interim"])?])?;
    ws.cli(&["revoke", text(&m["initial"])?])?;
    denied(ws, &["whoami"], "no local manager binding")?;
    let ordinary = target(ws, A);
    for task in ["Cutover", "Resume"] {
        ready(&ordinary, task)?;
        restart(ws, &ordinary, service)?;
        denied(ws, &["whoami"], "no local manager binding")?;
        denied(&ordinary, &["audit"], "permission denied")?;
        complete(&ordinary, task)?;
    }
    println!(
        "founder's local binding absent on both reopens; Cutover and Resume signed with ordinary session"
    );
    // The new administrator grants the service operator access to the
    // handover notes only after reconciling the entire audit.
    rights(&ordinary, json!(["read", "notes", "write"]))?;
    denied(ws, &["whoami"], "no local manager binding")?;
    ensure!(service.0.try_wait()?.is_none());
    Ok(())
}

pub(super) fn successor(local: &Workspace, a: &Workspace, b: &Workspace, m: &Value) -> Result<()> {
    let admin = target(local, MANAGEMENT);
    complete(b, "Audit")?;
    ready(a, "Inspect")?;
    let identity = cli(&admin, &["whoami"])?;
    ensure!(
        identity["user"]["id"] == m["users"][7]
            && identity["session"] == m["successor"]
            && identity["user"]["owner"] == true
            && identity["cursor"]["root"] == m["a"]
    );
    denied(a, &["audit"], "permission denied")?;
    let snapshot = cli(&admin, &["workspace", "show"])?;
    let protected: Vec<_> = list(&snapshot["items"])?
        .iter()
        .filter(|i| matches!(i["title"].as_str(), Some("Private" | "Thesis")))
        .collect();
    ensure!(protected.len() == 2);
    complete(a, "Inspect")?;
    wait("deputy's ordinary Finish", || {
        Ok(a.cli(&["next", "--ids"])?.trim().is_empty().then_some(()))
    })?;
    let current = cli(&admin, &["whoami"])?;
    ensure!(current["session"] == identity["session"] && current["user"] == identity["user"]);
    denied(a, &["audit"], "permission denied")?;
    check_root(&admin, m)?;
    let before = cli(&admin, &["workspace", "head"])?;
    denied(
        &admin,
        &["session", "close", text(&m["successor"])?],
        "invalid workspace request",
    )?;
    ensure!(cli(&admin, &["workspace", "head"])? == before);
    // A second replace is a new conditional membership edit. Reissuing
    // the previous one must not append a second successful receipt.
    denied(
        &admin,
        &[
            "team",
            "replace",
            text(&m["managers"])?,
            text(&m["users"][9])?,
            text(&m["users"][7])?,
        ],
        "invalid workspace request",
    )?;
    ensure!(cli(&admin, &["workspace", "head"])? == before);
    let moved = cli(
        &admin,
        &[
            "team",
            "replace",
            text(&m["duty"])?,
            text(&m["users"][9])?,
            text(&m["users"][2])?,
        ],
    )?;
    ensure!(moved["cursor"]["seq"].as_u64() == Some(before["seq"].as_u64().context("head")? + 1));
    println!(
        "successor retained original ticket; only root path and last ticket protected; duty moved atomically"
    );
    wait("two-scope follow-up", || {
        let state = cli(&admin, &["workspace", "show"])?;
        Ok((list(&state["events"])?.len() >= 14).then_some(()))
    })?;

    // The service operator signs Resume only
    // after another restart, from the independent grant issued by VM 9.
    admin.cli(&["--scope", text(&m["scope"])?, "add", "Resume", "--ids"])?;
    wait("post-handover restart", || {
        Ok(a.cli(&["next", "--ids"])?.trim().is_empty().then_some(()))
    })?;
    check_root(&admin, m)?;
    ensure!(cli(&admin, &["team", "list", text(&m["duty"])?])? == json!([m["users"][2]]));
    check_audit(&admin, m, &protected)?;
    grant(
        &admin,
        text(&m["scope"])?,
        text(&m["users"][0])?,
        "read,notes",
    )?;
    println!(
        "A verified both transfers after restart, 15 ordered completions, four plan decisions and private root isolation"
    );
    Ok(())
}

fn check_root(admin: &Workspace, m: &Value) -> Result<()> {
    let managers = text(&m["managers"])?;
    ensure!(cli(admin, &["team", "list", managers])? == json!([m["users"][7]]));
    let grants = cli(admin, &["grants"])?;
    let roots: Vec<_> = list(&grants)?
        .iter()
        .filter(|g| {
            g["scope"] == m["a"]
                && g["revoked"] == false
                && list(&g["rights"]).is_ok_and(|r| r.contains(&json!("manage")))
        })
        .collect();
    ensure!(
        roots.len() == 1 && roots[0]["id"] == m["root_grant"] && roots[0]["team"] == m["managers"]
    );
    ensure!(list(&grants)?.iter().any(|g| g["parent"] == m["root_grant"]
        && g["user"] == m["users"][7]
        && g["revoked"] == true));
    check_tickets(admin, m, true)
}

fn check_tickets(admin: &Workspace, m: &Value, deputy_closed: bool) -> Result<()> {
    let sessions = cli(admin, &["session", "list"])?;
    let managers: Vec<_> = list(&sessions)?
        .iter()
        .filter(|s| s["management"] == true)
        .collect();
    ensure!(managers.len() == 2);
    for (id, closed) in [(&m["management"], deputy_closed), (&m["successor"], false)] {
        ensure!(
            managers
                .iter()
                .any(|s| s["id"] == *id && s["closed"] == closed)
        );
    }
    Ok(())
}

fn check_audit(admin: &Workspace, m: &Value, protected: &[&Value]) -> Result<()> {
    let state = cli(admin, &["workspace", "show"])?;
    let items = list(&state["items"])?;
    let events = list(&state["events"])?;
    ensure!(
        state["local_user"].is_null()
            && protected.iter().all(|i| items.contains(i))
            && items.len() == 17
            && events.len() == 15
    );
    let log = cli(admin, &["audit", "--limit", "256"])?;
    let log = list(&log)?;
    for (team, new, issuer, session) in [
        (&m["managers"], 7, 9, &m["management"]),
        (&m["duty"], 2, 7, &m["successor"]),
    ] {
        let entry = log
            .iter()
            .find(|e| {
                e["effect"]["roster"]["team"] == *team
                    && e["effect"]["roster"]["remove"] == m["users"][9]
                    && e["effect"]["roster"]["add"] == m["users"][new]
            })
            .context("missing handover")?;
        let actor = &entry["actor"];
        ensure!(
            actor["user"] == m["users"][issuer]
                && actor["session"] == *session
                && actor["scope"] == m["a"]
                && actor["grant"] == m["root_grant"]
        );
    }
    let mut decisions = log.iter().filter(|e| e["effect"]["plan"].is_object());
    for (n, status) in [(1, "draft"), (2, "applied"), (9, "draft"), (2, "applied")] {
        let d = decisions.next().context("plan audit")?;
        ensure!(
            d["effect"]["plan"]["status"] == status
                && d["actor"]["user"] == m["users"][n]
                && d["actor"]["session"] == m["sessions"][n]
        );
    }
    ensure!(decisions.next().is_none());
    let grants = cli(admin, &["grants"])?;
    let independent = list(&grants)?
        .iter()
        .find(|g| {
            g["scope"] == m["scope"]
                && g["issuer"] == m["users"][9]
                && g["user"] == m["users"][0]
                && g["parent"].is_null()
                && g["revoked"] == false
        })
        .context("missing independent grant to founder")?;
    let expected = edits();
    let rows = list(&expected)?;
    let titles = rows.iter().map(|r| text(&r["title"])).chain([
        Ok("Followup"),
        Ok("ArchiveNotes"),
        Ok("Resume"),
    ]);
    let actors = [4, 5, 4, 8, 3, 6, 4, 8, 7, 10, 0, 9, 2, 2, 0];
    ensure!(events.len() == actors.len() && events.len() == rows.len() + 3);
    for ((event, title), n) in events.iter().zip(titles).zip(actors) {
        let title = title?;
        let (scope, session) = if title == "ArchiveNotes" {
            (&m["class"], &m["class_sessions"]["2"])
        } else {
            (&m["scope"], &m["sessions"][n])
        };
        let item = items
            .iter()
            .find(|i| i["id"] == event["item"])
            .context("missing item")?;
        ensure!(item["title"] == title && item["home"] == *scope && item["status"] == "completed");
        let receipt = log
            .iter()
            .find(|e| e["completed"] == json!([item["id"]]))
            .context("missing receipt")?;
        let actor = &receipt["actor"];
        ensure!(
            actor["scope"] == *scope
                && actor["user"] == m["users"][n]
                && actor["session"] == *session
                && actor["grant"].is_string()
                && actor["input"] == "cli",
            "wrong actor for {title}"
        );
        match title {
            "Cutover" | "Resume" => ensure!(actor["grant"] == independent["id"]),
            "Finish" | "Followup" => ensure!(actor["grant"] == m["ship_write"]),
            "ArchiveNotes" => ensure!(actor["grant"] == m["course_write"]),
            _ => {}
        }
    }
    Ok(())
}
