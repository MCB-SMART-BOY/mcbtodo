//! Codex records dynamic tools on thread creation. The app server announces
//! each call as an item before requesting the result from its client.
use super::{APPROVAL_LIMIT, Bridge, Context, Result, Value, ensure, json, string};

pub(super) const LABEL: &str = "mcbtodo · 原生 CLI";

pub(super) fn specification() -> Value {
    json!({
        "type":"function", "name":"mcbtodo", "deferLoading":false,
        "description":"Run one native mcbtodo daily command in the current workspace. Use only on explicit request. Pass argv without the program name, e.g. [\"inbox\",\"--json\"]. Never invoke a shell or change the vault, scope or timezone. Supply stdin only for --stdin. Writes need separate user approval.",
        "inputSchema":{
            "type":"object", "additionalProperties":false, "required":["argv"],
            "properties":{
                "argv":{"type":"array","items":{"type":"string"}},
                "stdin":{"type":"string"}
            }
        }
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    argv: Vec<String>,
    stdin: Option<String>,
}

fn announced(item: &Value, other: &Value) -> Result<Arguments> {
    ensure!(
        item["type"] == "dynamicToolCall"
            && item["status"] == "inProgress"
            && item["tool"] == "mcbtodo"
            && other["tool"] == item["tool"]
            && item["namespace"].is_null()
            && other["namespace"].is_null()
            && item["arguments"].is_object()
            && item["arguments"] == other["arguments"],
        "Codex CLI 工具或参数与启动记录不一致"
    );
    serde_json::from_value(item["arguments"].clone()).context("Codex CLI 参数无效")
}

pub(super) fn preview(item: &Value) -> Result<String> {
    let detail = item["arguments"].to_string();
    ensure!(detail.len() <= APPROVAL_LIMIT, "CLI 参数过长，无法完整展示");
    announced(item, item)?;
    Ok(detail)
}

pub(super) fn call(io: &mut Bridge<'_>, item: &Value, params: &Value) -> Result<(bool, String)> {
    ensure!(
        io.has_cli() && io.access.tools && !io.personal,
        "本轮未启用 CLI"
    );
    let args = announced(item, params)?;
    let id = string(&item["id"])?;
    let detail = item["arguments"].to_string();
    if !io.approve(id, LABEL, &detail)? {
        return Ok((false, "用户已拒绝本次命令，请停止。".into()));
    }
    io.before_codex_cli()?;
    let result = io.codex_cli(args.argv, args.stdin);
    // The local process decides the outcome, not a later provider message.
    let status = if matches!(&result, Ok((true, _))) {
        "completed"
    } else {
        "failed"
    };
    io.tool(id, LABEL, status, &detail)?;
    result
}

pub(super) fn completed(started: &Value, item: &Value, outcome: Option<bool>) -> Result<()> {
    announced(started, item)?;
    let ok = outcome.context("Codex CLI 缺少已审批的调用")?;
    ensure!(
        item["success"] == ok && item["status"] == if ok { "completed" } else { "failed" },
        "Codex CLI 完成状态与执行结果不一致"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Approvals;
    use super::*;

    fn started() -> Value {
        json!({
            "type":"dynamicToolCall","id":"call_1","namespace":null,"tool":"mcbtodo",
            "arguments":{"argv":["show","--stdin","--json"],"stdin":"一\n二"},
            "status":"inProgress","success":null
        })
    }

    #[test]
    fn call_id_and_rpc_id_are_each_single_use_in_the_announced_turn() -> Result<()> {
        let mut rpc = json!({"method":"item/tool/call", "id":0, "params":{
            "threadId":"t","turnId":"u","callId":"call_1"
        }});
        let mut seen = Approvals::default();
        assert!(seen.bind(&rpc, "other", "u").is_err());
        assert!(seen.bind(&rpc, "t", "other").is_err());
        assert_eq!(seen.bind(&rpc, "t", "u")?, "call_1");
        rpc["params"]["callId"] = json!("call_2");
        assert!(seen.bind(&rpc, "t", "u").is_err());
        rpc["params"]["callId"] = json!("call_1");
        rpc["id"] = json!(1);
        assert!(seen.bind(&rpc, "t", "u").is_err());
        Ok(())
    }

    #[test]
    fn complete_cli_preview_binds_both_argv_and_stdin() -> Result<()> {
        let item = started();
        let printed: Value = serde_json::from_str(&preview(&item)?)?;
        assert_eq!(printed, item["arguments"]);
        let call = json!({"tool":"mcbtodo","arguments":printed,"namespace":null});
        let args = announced(&item, &call)?;
        assert_eq!(args.argv, ["show", "--stdin", "--json"]);
        assert_eq!(args.stdin.as_deref(), Some("一\n二"));
        for key in ["argv", "stdin"] {
            let mut changed = call.clone();
            changed["arguments"][key] = json!(null);
            assert!(announced(&item, &changed).is_err());
        }
        for key in ["tool", "namespace"] {
            let mut changed = call.clone();
            changed[key] = json!("other");
            assert!(announced(&item, &changed).is_err());
        }
        let mut bad = started();
        bad["arguments"]["shell"] = json!(true);
        assert!(preview(&bad).is_err());
        bad["arguments"] = json!([["show"], null]);
        assert!(preview(&bad).is_err());
        bad["arguments"] = json!({"argv":["show", "x".repeat(APPROVAL_LIMIT)]});
        assert!(preview(&bad).is_err());
        Ok(())
    }

    #[test]
    fn missing_denied_or_failed_call_cannot_be_reported_as_success() -> Result<()> {
        let start = started();
        let mut end = start.clone();
        end["status"] = json!("completed");
        end["success"] = json!(true);
        completed(&start, &end, Some(true))?;
        assert!(completed(&start, &end, None).is_err());
        assert!(completed(&start, &end, Some(false)).is_err());
        end["success"] = json!(false);
        assert!(completed(&start, &end, Some(false)).is_err());
        end["status"] = json!("failed");
        completed(&start, &end, Some(false))?;
        end["arguments"]["stdin"] = json!("other");
        assert!(completed(&start, &end, Some(false)).is_err());
        Ok(())
    }
}
