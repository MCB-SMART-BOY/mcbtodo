use super::*;
use crate::desk::agent::codex::Approvals;

fn status(active: Option<Id>) -> (Value, Value) {
    let body = json!({
        "base":{"root":Id::new_v4(),"epoch":Id::new_v4(),"seq":2,"digest":"d"},
        "scope":Id::new_v4(),"user":Id::new_v4(),"session":Id::new_v4(),"item":Id::new_v4(),
        "can_start":active.is_none(),"ready":true,"can_finish":active.is_some(),"run":active
    });
    let start = json!({"type":"mcpToolCall","id":"s","server":"single","environmentId":null,
        "status":"inProgress","tool":"run_status","arguments":{},"readOnlyHint":true});
    let mut end = start.clone();
    end["status"] = json!("completed");
    end["result"] =
        json!({"content":[{"type":"text","text":body.to_string()}],"structuredContent":body});
    (start, end)
}

fn pending(tool: &str) -> Result<(Runs, Value, BTreeMap<String, Value>)> {
    let run = Id::new_v4();
    let (s, e) = status((tool != "run_start").then_some(run));
    let mut args = json!({"base":e["result"]["structuredContent"]["base"],"request_id":Id::new_v4(),"run":run});
    if tool == "run_finish" {
        args["success"] = json!(true);
        args["result"] = json!("两次核对通过");
    } else if tool == "run_stop" {
        args["reason"] = json!("需要调整输入");
    }
    let call = json!({"type":"mcpToolCall","server":"single","environmentId":null,
        "id":"w","status":"inProgress","tool":tool,"arguments":args,"readOnlyHint":false});
    let p = json!({"threadId":"t","turnId":"u","serverName":"single","environmentId":null,
        "mode":"form","message":"do not rely on this message","requestedSchema":{"type":"object","properties":{}},
        "_meta":{"codex_approval_kind":"mcp_tool_call","persist":["session","always"],"tool_name":tool,
        "tool_params":args,"tool_params_display":[],"tool_annotations":{
            "readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true}}});
    let mut runs = Runs::default();
    runs.started(&s, &BTreeMap::from([("s".into(), s.clone())]))?;
    runs.completed(&s, &e);
    let tools = BTreeMap::from([("w".into(), call.clone())]);
    runs.started(&call, &tools)?;
    Ok((runs, p, tools))
}

#[test]
fn only_one_approval_for_one_bound_run_step() -> Result<()> {
    for op in ["run_start", "run_finish", "run_stop"] {
        let (mut runs, p, calls) = pending(op)?;
        let (id, _) = runs.review(&p, &calls)?;
        let req = json!({"method":"mcpServer/elicitation/request","params":p,"id":0});
        let mut approvals = Approvals::default();
        assert!(approvals.claim(&req, "old", "u", id).is_err());
        assert!(approvals.claim(&req, "t", "old", id).is_err());
        approvals.claim(&req, "t", "u", id)?;
        assert!(approvals.claim(&req, "t", "u", "other").is_err());
        assert!(runs.review(&p, &calls).is_err());
        assert_eq!(
            reply(&req["id"], true),
            json!({"id":0,"result":{"action":"accept","content":{}}})
        );
        assert_eq!(
            reply(&req["id"], false),
            json!({"id":0,"result":{"action":"decline"}})
        );
    }
    Ok(())
}

#[test]
fn no_login_arbitrary_form_or_misbound_tool() -> Result<()> {
    for (field, replacement) in [
        ("/mode", json!("url")),
        ("/mode", json!("openaiForm")),
        (
            "/requestedSchema/properties",
            json!({"secret":{"type":"string"}}),
        ),
        ("/environmentId", json!("remote")),
        ("/serverName", json!("other")),
        ("/_meta/tool_name", json!("run_stop")),
        ("/_meta/tool_params/run", json!(Id::new_v4())),
        ("/_meta/codex_approval_kind", json!("other")),
        ("/_meta/tool_annotations/readOnlyHint", json!(true)),
        ("/message", json!(null)),
    ] {
        let (mut runs, mut p, calls) = pending("run_start")?;
        *p.pointer_mut(field).unwrap() = replacement;
        assert!(runs.review(&p, &calls).is_err(), "{field}");
    }
    for field in ["url", "itemId", "elicitationId"] {
        let (mut runs, mut p, calls) = pending("run_start")?;
        p[field] = json!("unrelated");
        assert!(runs.review(&p, &calls).is_err(), "{field}");
    }
    Ok(())
}

#[test]
fn even_matching_params_do_not_license_another_operation_or_run() -> Result<()> {
    for (field, value) in [
        ("base", json!({})),
        ("run", json!(Id::new_v4())),
        ("request_id", json!(Id::nil())),
        ("success", json!("yes")),
        ("result", json!(" ")),
        ("assign", json!(true)),
    ] {
        let (mut runs, mut p, mut calls) = pending("run_finish")?;
        calls.get_mut("w").unwrap()["arguments"][field] = value.clone();
        p["_meta"]["tool_params"][field] = value;
        assert!(runs.review(&p, &calls).is_err(), "{field}");
    }
    let (mut runs, p, calls) = pending("assign")?;
    assert!(runs.review(&p, &calls).is_err());
    Ok(())
}

#[test]
fn ambiguous_calls_stale_status_and_changed_session_do_not_authorize() -> Result<()> {
    let (mut runs, p, mut tools) = pending("run_start")?;
    let mut other = tools["w"].clone();
    other["id"] = json!("concurrent");
    tools.insert("concurrent".into(), other.clone());
    runs.started(&other, &tools)?;
    assert!(runs.review(&p, &tools).is_err());
    assert!(runs.started(&other, &tools).is_err());
    let (s, mut e) = status(None);
    assert!(read_status(&s, &e).is_some());
    e["result"]["content"][0]["text"] = json!("{}");
    assert!(read_status(&s, &e).is_none());
    let (mut runs, _, _) = pending("run_start")?;
    let (mut s, mut e) = status(None);
    s["id"] = json!("new");
    e["id"] = s["id"].clone();
    runs.started(&s, &BTreeMap::from([("new".into(), s.clone())]))?;
    runs.completed(&s, &e);
    assert!(runs.status.is_none());
    Ok(())
}
