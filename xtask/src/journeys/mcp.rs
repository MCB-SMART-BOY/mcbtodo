//! Exercise the default read/draft connection and the separately delegated one.
use serde_json::json;

use super::{session::Session, *};

pub(super) const DATE: &str = "2026-12-19";

fn expected(receipt: &Value, mut fields: Value) -> Value {
    fields["id"] = receipt["id"].clone();
    fields["expected_revision"] = receipt["revision"].clone();
    fields
}

pub(super) fn append(path: &Path, note: &str) -> Result<()> {
    writeln!(fs::OpenOptions::new().append(true).open(path)?, "\n{note}")?;
    Ok(())
}

fn check_permissions(ws: &Workspace) -> Result<()> {
    ensure!(
        !ws.command("mcbtodo")
            .args(["mcp", "serve", "--allow-plan-decisions"])
            .output()?
            .status
            .success(),
        "SQLite plan authority granted on a Markdown connection"
    );
    let other = ws.paths.home_dir().join("other");
    fs::create_dir(&other)?;
    let external = ws
        .command("mcbtodo")
        .arg("--vault")
        .arg(other)
        .args(["mcp", "serve", "--allow-daily-writes"])
        .output()?;
    ensure!(
        !external.status.success(),
        "write delegation outside the default vault"
    );

    let mut session = Session::reader(ws)?;
    let tools = session.inventory()?;
    for name in ["daily_review", "daily_preview_undo"] {
        ensure!(
            tools[name]["annotations"]["readOnlyHint"] == true,
            "missing read-only hint on {name}"
        );
    }
    for name in ["daily_add", "daily_undo", "daily_done"] {
        ensure!(tools.get(name).is_none(), "unauthorized {name}");
    }
    session.denied("daily_add", json!({"title":"No"}))?;
    ensure!(
        ws.cli(&["next", "--ids"])?.is_empty(),
        "refused edit persisted"
    );
    session.finish()
}

fn writes(ws: &Workspace, mut daemon: Daemon, codex: Option<&Path>) -> Result<()> {
    let mut s = Session::handshake(ws, true)?;
    let tools = s.inventory()?;
    ensure!(
        tools["daily_move"].is_object() && tools["daily_review"].is_object(),
        "delegated tools"
    );
    let note = s.call("daily_capture", json!({"title":"Draft"}))?;
    let work = s.call("daily_file", expected(&note, json!({})))?;
    let a = text(&work["id"])?;
    let follow = s.call("daily_add", json!({"title":"Publish","after":[a]}))?;
    let b = text(&follow["id"])?;
    ensure!(
        s.call("daily_why", json!({"target":b}))?["data"]["blockers"][0]["id"] == a,
        "wrong blocker"
    );
    s.rejected(
        "daily_depend",
        expected(&work, json!({"prerequisite":b})),
        "invalid_request",
    )?;
    s.rejected("daily_done", expected(&follow, json!({})), "rejected")?;
    let independent = s.call(
        "daily_undepend",
        expected(&follow, json!({"prerequisite":a})),
    )?;
    ensure!(ws.show(b)?["item"]["blocked"] == false, "stale blocker");
    s.call(
        "daily_depend",
        expected(&independent, json!({"prerequisite":a})),
    )?;
    ensure!(ws.show(b)?["item"]["blocked"] == true, "missing blocker");

    let due = s.call("daily_due", expected(&work, json!({"date":"2026-12-18"})))?;
    let first = s.call(
        "daily_schedule",
        expected(&due, json!({"start":"2026-12-18 09:00","end":"10:00"})),
    )?;
    let review = s.call("daily_review", json!({"date":DATE,"limit":1}))?;
    let row = &review["data"]["items"][0];
    ensure!(
        review["total"] == 2
            && row["item"]["id"] == a
            && row["yesterday"] == true
            && row["overdue"] == true
            && row["unscheduled"] == true
            && row["previous"] == first["after"],
        "carryover mismatch"
    );
    let rest = s.call(
        "daily_review",
        json!({"date":DATE,"version":review["version"],"offset":review["next_offset"]}),
    )?;
    ensure!(
        rest["data"]["items"][0]["item"]["id"] == b && rest["version"] == review["version"],
        "stale review page"
    );

    let mut plan = expected(
        &first,
        json!({"original":row["previous"],"start":format!("{DATE} 10:15"),"end":"11:15"}),
    );
    ensure!(
        s.call("daily_preview_schedule", plan.clone())?["preview"] == true
            && ws.show(a)?["blocks"][0]["when"] == row["previous"],
        "schedule preview wrote work"
    );
    let file = ws.unit(a)?;
    let note = "Handwritten note from an external editor.";
    append(&file, note)?;
    s.rejected("daily_move", plan.clone(), "stale_revision")?;
    let observed = s.call("daily_show", json!({"target":a}))?;
    ensure!(
        observed["data"]["blocks"][0]["when"] == row["previous"],
        "stale move persisted"
    );
    plan["expected_revision"] = observed["data"]["revision"].clone();
    let moved = s.call("daily_move", plan)?;
    ensure!(
        s.call("daily_today", json!({"date":DATE}))?["data"]["items"][0]["id"] == a
            && ws.show(a)?["blocks"][0]["when"] == moved["after"],
        "move missing"
    );
    let empty = s.call(
        "daily_unschedule",
        expected(&moved, json!({"original":moved["after"]})),
    )?;
    ensure!(
        list(&ws.show(a)?["blocks"])?.is_empty(),
        "unschedule failed"
    );

    daemon.stop()?;
    let _restarted = ws.start()?;
    let target = expected(&empty, json!({}));
    let preview = s.call("daily_preview_undo", target.clone())?;
    ensure!(
        preview["preview"] == true && preview["undo"]["field"] == "block",
        "undo preview"
    );
    s.rejected("daily_undo", target, "invalid_arguments")?;
    s.rejected(
        "daily_undo",
        expected(&empty, json!({"proof":"0".repeat(64)})),
        "stale_revision",
    )?;
    ensure!(
        list(&ws.show(a)?["blocks"])?.is_empty(),
        "unauthorized undo"
    );
    let undo = s.call(
        "daily_undo",
        expected(&empty, json!({"proof":preview["undo"]["proof"]})),
    )?;
    ensure!(
        ws.show(a)?["blocks"][0]["when"] == moved["after"],
        "undo after restart"
    );

    ws.cli(&["due", a, "2026-12-21"])?;
    s.rejected(
        "daily_edit",
        expected(&undo, json!({"title":"Obsolete revision"})),
        "stale_revision",
    )?;
    let read = s.call("daily_show", json!({"target":a}))?;
    let renamed = s.call(
        "daily_edit",
        json!({"id":a,"expected_revision":read["data"]["revision"],"title":"Revised draft"}),
    )?;
    ensure!(
        fs::read_to_string(&file)?.contains(note)
            && ws.show(a)?["item"]["title"] == "Revised draft",
        "concurrent edit lost"
    );
    let cleared = s.call("daily_clear_due", expected(&renamed, json!({})))?;
    ensure!(
        ws.show(a)?["item"].get("deadline") == Some(&Value::Null)
            && s.call("daily_next", json!({}))?["data"]["items"][0]["id"] == a,
        "ready state"
    );
    let done = s.call("daily_done", expected(&cleared, json!({})))?;
    ensure!(
        done["outcome"] == "confirmed"
            && done["completed"] == true
            && done["event_id"].is_string()
            && done["projection_warning"].is_null()
            && ids(&done["unlocked"])? == [b]
            && ws.show(b)?["item"]["blocked"] == false,
        "first unlock"
    );
    let reopened = s.call("daily_reopen", expected(&done, json!({})))?;
    ensure!(
        ws.show(b)?["item"]["blocked"] == true,
        "missing blocker after reopen"
    );
    let again = s.call("daily_done", expected(&reopened, json!({})))?;
    ensure!(ids(&again["unlocked"])? == [b], "second unlock");
    s.finish()?;
    ws.cli(&["validate"])?;

    if let Some(executable) = codex {
        let mut probe = Session::codex(ws, executable, true)?;
        ensure!(
            probe.call("daily_review", json!({"date":DATE}))?["data"]["items"][0]["item"]["id"]
                == b,
            "Codex review"
        );
        let created = probe.call("daily_add", json!({"title":"Proof of delegation"}))?;
        ensure!(
            ws.show(text(&created["id"])?)?["item"]["title"] == "Proof of delegation",
            "Codex direct write"
        );
        probe.finish()?;
    }
    Ok(())
}

mod workspace;
pub(crate) use workspace::mcp_board;

pub(crate) fn mcp(bin_dir: &Path, codex: Option<&Path>) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    workspace::single_root(
        &Workspace::new(bin_dir, &scratch.path().join("resident"))?,
        codex,
    )?;
    println!("MCP SQLite workbench, selection, concurrent edits, restart and undo passed");
    let ws = Workspace::new(bin_dir, &scratch.path().join("delegation"))?;
    ws.cli(&["init"])?;
    let daemon = ws.start()?;
    check_permissions(&ws)?;
    writes(&ws, daemon, codex)?;
    println!("MCP permissions, day review, external edits, undo, completion and reopening passed");
    let ws = Workspace::new(bin_dir, &scratch.path().join("plans"))?;
    ws.cli(&["init"])?;
    plan::verify(&ws, codex)?;
    println!("MCP shared plans passed");
    Ok(())
}
