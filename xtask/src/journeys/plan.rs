//! An Agent proposes, two real CLI clients compete to revise, a human commits.
//! The assertions check externally visible effects, including after hard restarts.
use std::collections::BTreeSet;

use serde_json::json;

use super::{
    mcp::{DATE, append},
    session::Session,
    *,
};

pub(super) fn draft(ws: &Workspace, [a, b, c]: [&str; 3], codex: Option<&Path>) -> Result<Value> {
    let mut s = Session::handshake(ws, false)?;
    let tools = s.inventory()?;
    ensure!(
        tools["daily_plan_draft"].is_object() && tools.get("daily_edit").is_none(),
        "default permissions"
    );
    for name in ["daily_plan_apply", "daily_plan_undo", "daily_plan_revise"] {
        s.denied(name, json!({}))?;
    }
    s.rejected(
        "daily_plan_draft",
        json!({"edits":[{"action":"clear_due","id":a}]}),
        "invalid_arguments",
    )?;
    ensure!(
        ws.cli(&["plan", "list", "--ids"])?.is_empty(),
        "invalid draft persisted"
    );
    if let Some(binary) = codex {
        s.finish()?;
        s = Session::codex(ws, binary, false)?;
    }
    let board = s.call("daily_workbench", json!({"date":DATE}))?;
    let pending = list(&board["pending"])?
        .iter()
        .find(|r| r["item"]["id"] == a)
        .context("pending work")?;
    let ready = ids(&board["ready"])?;
    ensure!(
        pending["yesterday"] == true
            && pending["unscheduled"] == true
            && ready.contains(&b)
            && !ready.contains(&c),
        "pending or ready listing"
    );
    let revision = &board["revisions"];
    let plan=s.call("daily_plan_draft",json!({"edits":[
        {"action":"move","id":a,"expected_revision":revision[a],"original":pending["previous"],"start":"2026-12-19 09:00","end":"10:00"},
        {"action":"schedule","id":b,"expected_revision":revision[b],"start":"2026-12-19 09:30","end":"10:30"},
        {"action":"due","id":c,"expected_revision":revision[c],"date":"2026-12-21"}
    ]}))?;
    ensure!(
        plan["status"] == "draft"
            && plan["source"] == "MCP"
            && ids(&plan["rows"])? == [a, b, c]
            && !list(&plan["conflicts"])?.is_empty(),
        "missing overlap in MCP draft"
    );
    let id = text(&plan["id"])?;
    let shown = s.call("daily_plan_show", json!({"id":id}))?;
    ensure!(
        text(&shown["proof"])? == text(&plan["proof"])?
            && ids(&s.call("daily_plan_list", json!({}))?["plans"])?.contains(&id),
        "MCP plan readback"
    );
    s.finish()?;
    Ok(plan)
}

fn denied(ws: &Workspace, action: &str, id: &str, proof: &str) -> Result<()> {
    let result = ws
        .command("mcbtodo")
        .args(["plan", action, id, "--proof", proof])
        .output()?;
    ensure!(
        result.status.code() == Some(4)
            && result.stdout.is_empty()
            && String::from_utf8_lossy(&result.stderr).contains(&format!("mcbtodo plan show {id}")),
        "expected stale {action} and recovery hint"
    );
    Ok(())
}

fn race(ws: &Workspace, id: &str, proof: &str) -> Result<()> {
    let mut clients = Vec::new();
    for only in ["1,2", "2,3"] {
        clients.push(Daemon(
            ws.command("mcbtodo")
                .args(["plan", "revise", id, "--proof", proof, "--only", only])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        ));
    }
    let mut codes = Vec::new();
    for mut child in clients {
        codes.push(child.0.wait()?.code());
    }
    codes.sort_unstable();
    ensure!(
        codes == [Some(0), Some(4)],
        "concurrent edits should have a single winner: {codes:?}"
    );
    denied(ws, "apply", id, proof)
}

fn apply(ws: &Workspace, plan: &Value) -> Result<()> {
    let applied = ws.json(&[
        "plan",
        "apply",
        text(&plan["id"])?,
        "--proof",
        text(&plan["proof"])?,
    ])?;
    ensure!(applied["status"] == "applied", "plan not applied");
    Ok(())
}

fn concurrent_edits(ws: &Workspace, a: &str, b: &str, file: &Path, original: &Value) -> Result<()> {
    let stdin = |edits: Value| -> Result<Value> {
        let output = ws.input(
            &["plan", "draft", "--stdin", "--json"],
            Some(&edits.to_string()),
        )?;
        Ok(serde_json::from_str(&output)?)
    };
    let due = json!({"action":"due","target":"核对记录","date":DATE});
    let plan = stdin(json!([{"action":"edit","target":a,"title":"复核结论"},due]))?;
    let id = text(&plan["id"])?;
    append(file, "Independent edit.")?;
    denied(ws, "apply", id, text(&plan["proof"])?)?;
    ensure!(ws.show(a)?["revision"] == *original, "partial publication");
    let stale = ws.json(&["plan", "show", id])?;
    ensure!(!list(&stale["issues"])?.is_empty(), "conflict missing");
    let partial = ws.json(&[
        "plan",
        "revise",
        id,
        "--proof",
        text(&stale["proof"])?,
        "--only",
        "1",
    ])?;
    apply(ws, &partial)?;
    ensure!(
        ws.show(a)?["item"]["title"] == "复核结论"
            && fs::read_to_string(file)?.contains("Independent edit."),
        "partial acceptance overwrote external text"
    );
    let later = stdin(json!([{"action":"due","target":a,"date":DATE},due]))?;
    apply(ws, &later)?;
    let id = text(&later["id"])?;
    let undo = ws.json(&["plan", "show", id])?;
    let agenda = ws.cli(&["workbench", "--date", DATE])?;
    ensure!(
        agenda.contains(&format!("due {DATE}"))
            && agenda.contains("mcbtodo plan list")
            && ws.show(b)?["item"]["deadline"]["value"] == DATE,
        "workbench deadline or plan missing"
    );
    let revision = ws.show(a)?["revision"].take();
    append(file, "Concurrent note.")?;
    let bytes = fs::read(file)?;
    denied(ws, "undo", id, text(&undo["proof"])?)?;
    ensure!(
        ws.show(a)?["revision"] == revision && fs::read(file)? == bytes,
        "stale undo changed work"
    );
    ws.cli(&["validate"])?;
    Ok(())
}

fn large_board(ws: &Workspace, file: &Path, b: &str) -> Result<()> {
    let source = fs::read_to_string(file)?;
    ensure!(
        source.contains(b) && source.contains("# 核对记录"),
        "wrong large-board template"
    );
    let mut generated = BTreeSet::new();
    for n in 0..160 {
        let id = format!("90000000-0000-4000-8000-{n:012}");
        let path = file.with_file_name(format!("{id}.md"));
        fs::File::create_new(path)?.write_all(
            source
                .replace(b, &id)
                .replace("# 核对记录", &format!("# Check {n}"))
                .as_bytes(),
        )?;
        generated.insert(id);
    }
    let _daemon = ws.start()?;
    let mut board = ws.json(&["workbench", "--date", DATE])?;
    ensure!(
        board["schema"] == "mcb.workbench/v1" && serde_json::to_vec(&board)?.len() > 65536,
        "expected multi-frame response"
    );
    let ready = ids(&board["ready"])?;
    let raw = ws.cli(&["workbench", "--date", DATE, "--ids"])?;
    let unique: BTreeSet<_> = raw.lines().collect();
    ensure!(
        unique.len() == raw.lines().count()
            && generated
                .iter()
                .all(|id| unique.contains(id.as_str()) && ready.contains(&id.as_str())),
        "duplicate or missing work on paged board"
    );
    let mut session = Session::handshake(ws, false)?;
    board.as_object_mut().context("workbench")?.remove("schema");
    ensure!(
        session.call("daily_workbench", json!({"date":DATE}))? == board,
        "CLI and MCP boards diverged"
    );
    session.finish()
}

pub(super) fn verify(ws: &Workspace, codex: Option<&Path>) -> Result<()> {
    let mut daemon = ws.start()?;
    ensure!(
        ws.cli(&["workbench", "--date", DATE])?
            .contains("mcbtodo add"),
        "missing empty-state hint"
    );
    let a = ws.cli(&["add", "整理评审结论", "--ids"])?;
    let b = ws.cli(&["add", "核对记录", "--ids"])?;
    let c = ws.cli(&["add", "发送报告", "--after", a.trim(), "--ids"])?;
    let keys = [a.trim(), b.trim(), c.trim()];
    let [a, b, c] = keys;
    ws.cli(&["schedule", a, "2026-12-18T09:00", "10:00"])?;
    let snapshot = || {
        keys.iter()
            .map(|id| Ok(ws.show(id)?["revision"].take()))
            .collect::<Result<Vec<Value>>>()
    };
    let before = snapshot()?;
    let plan = draft(ws, keys, codex)?;
    ensure!(snapshot()? == before, "Agent draft changed work");
    let id = text(&plan["id"])?;
    let proof = text(&plan["proof"])?;
    daemon.stop()?;
    daemon = ws.start()?;
    ensure!(
        ws.json(&["plan", "show", id])?["proof"] == proof,
        "proof changed across restart"
    );
    race(ws, id, proof)?;

    let current = ws.json(&["plan", "show", id])?;
    let revised = ws.json(&[
        "plan",
        "revise",
        id,
        "--proof",
        text(&current["proof"])?,
        "--only",
        "1,2",
        "--time",
        "2",
        "2026-12-19T10:00",
        "11:00",
    ])?;
    let choices: Vec<_> = list(&revised["rows"])?
        .iter()
        .map(|r| r["selected"].as_bool())
        .collect();
    ensure!(
        choices == [Some(true), Some(true), Some(false)]
            && list(&revised["conflicts"])?.is_empty()
            && snapshot()? == before,
        "revised plan"
    );
    apply(ws, &revised)?;
    let board = ws.json(&["workbench", "--date", DATE])?;
    let timeline = ids(&board["timeline"])?;
    ensure!(
        timeline.contains(&a)
            && timeline.contains(&b)
            && list(&ws.show(a)?["blocks"])?.len() == 1
            && ws.show(c)?["revision"] == before[2],
        "partial plan result"
    );
    daemon.stop()?;
    daemon = ws.start()?;
    let applied = ws.json(&["plan", "show", id])?;
    let undone = ws.json(&["plan", "undo", id, "--proof", text(&applied["proof"])?])?;
    ensure!(
        undone["status"] == "undone" && snapshot()? == before,
        "undo failed after restart"
    );

    let quick = ws.json(&[
        "plan",
        "draft",
        "--schedule",
        "整理评审结论",
        "2026-12-19T09:00",
        "10:00",
        "--schedule",
        "核对记录",
        "2026-12-19T09:30",
        "10:30",
        "--due",
        "发送报告",
        "2026-12-21",
    ])?;
    ensure!(
        ids(&quick["rows"])? == keys && !list(&quick["conflicts"])?.is_empty(),
        "quick draft missing conflict"
    );
    let id = text(&quick["id"])?;
    let preview = ws.cli(&["plan", "show", id])?;
    ensure!(
        preview.contains("Time block")
            && preview.contains("Deadline")
            && preview.contains(&format!(
                "mcbtodo plan apply {id} --proof {}",
                text(&quick["proof"])?
            ))
            && snapshot()? == before,
        "invalid draft preview"
    );
    let file = ws.unit(b)?;
    concurrent_edits(ws, a, b, &file, &before[0])?;
    daemon.stop()?;
    large_board(ws, &file, b)
}
