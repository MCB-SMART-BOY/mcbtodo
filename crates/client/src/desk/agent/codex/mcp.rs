//! Codex does not include a call ID in MCP elicitation. Only a single
//! unambiguous local run call after a fresh status can be presented.
use super::{BTreeMap, BTreeSet, Context, Result, Value, ensure, json, string};
use crate::workspace::AssignedRunStatus;
use mcbtodo_domain::Id;

#[derive(Default)]
pub(super) struct Runs {
    seen: BTreeSet<String>,
    requested: BTreeSet<Id>,
    binding: Option<(String, Id, Id, Id, Id)>,
    status: Option<AssignedRunStatus>,
    next: Option<String>,
}

impl Runs {
    pub(super) fn started(&mut self, item: &Value, tools: &BTreeMap<String, Value>) -> Result<()> {
        let id = string(&item["id"])?;
        ensure!(self.seen.insert(id.into()), "Codex 重复启动 MCP 工具");
        self.next = None;
        if tools
            .values()
            .filter(|t| t["type"] == "mcpToolCall")
            .count()
            != 1
        {
            self.status = None;
            return Ok(());
        }
        if item["tool"] == "run_status" {
            self.status = None;
        }
        // Only the immediately following call may consume a status.
        self.next = Some(id.into());
        Ok(())
    }

    pub(super) fn completed(&mut self, started: &Value, item: &Value) {
        self.status = None;
        if self.next.take().as_deref() != item["id"].as_str() {
            return;
        }
        if let Some((server, status)) = read_status(started, item) {
            let key = (
                server,
                status.item,
                status.scope,
                status.user,
                status.session,
            );
            if self.binding.get_or_insert_with(|| key.clone()) == &key {
                self.status = Some(status);
            }
        }
    }

    pub(super) fn review<'a>(
        &mut self,
        p: &Value,
        tools: &'a BTreeMap<String, Value>,
    ) -> Result<(&'a str, AssignedRunStatus)> {
        let status = self
            .status
            .take()
            .context("请先通过同一服务核对单项执行状态")?;
        let id = self.next.take().context("无法唯一确定 MCP 调用")?;
        let item = tools.get(&id).context("MCP 工具已结束")?;
        let server = string(&item["server"])?;
        let args = &item["arguments"];
        let meta = &p["_meta"];
        ensure!(
            self.binding.as_ref().is_some_and(|b| b.0 == server)
                && item["type"] == "mcpToolCall"
                && item["status"] == "inProgress"
                && item["readOnlyHint"] == false
                && local(item)
                && p["serverName"] == server
                && p.get("environmentId") == Some(&Value::Null)
                && p["mode"] == "form"
                && p["message"].is_string()
                && p.as_object()
                    .is_some_and(|fields| fields.keys().all(|key| matches!(
                        key.as_str(),
                        "threadId"
                            | "turnId"
                            | "serverName"
                            | "environmentId"
                            | "mode"
                            | "message"
                            | "requestedSchema"
                            | "_meta"
                    )))
                && p["requestedSchema"] == json!({"type":"object","properties":{}})
                && meta["codex_approval_kind"] == "mcp_tool_call"
                && meta["tool_name"] == item["tool"]
                && meta["tool_params"] == *args
                && meta["tool_annotations"]
                    == json!({
                        "readOnlyHint": false, "destructiveHint": true,
                        "idempotentHint": false, "openWorldHint": true
                    }),
            "MCP 审批与本轮单项工具不符"
        );
        let request = uuid(&args["request_id"])?;
        let run = uuid(&args["run"])?;
        let len = args.as_object().context("单项执行参数无效")?.len();
        ensure!(
            args["base"] == json!(status.base)
                && match string(&item["tool"])? {
                    "run_start" =>
                        len == 3 && status.ready && status.can_start && status.run.is_none(),
                    "run_finish" =>
                        len == 5
                            && status.can_finish
                            && status.run == Some(run)
                            && args["success"].is_boolean()
                            && valid_text(&args["result"]),
                    "run_stop" =>
                        len == 4
                            && status.can_finish
                            && status.run == Some(run)
                            && valid_text(&args["reason"]),
                    _ => false,
                },
            "请核对本轮工具的工作版本、运行和参数"
        );
        ensure!(
            self.requested.insert(request),
            "同一请求只能提交一次，请查询原回执"
        );
        Ok((string(&item["id"])?, status))
    }
}

fn valid_text(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 8192 && !s.contains('\0'))
}

fn local(v: &Value) -> bool {
    v.get("environmentId") == Some(&Value::Null)
        && v["appContext"].is_null()
        && v["pluginId"].is_null()
        && v["mcpAppUi"].is_null()
}

fn uuid(v: &Value) -> Result<Id> {
    string(v)?
        .parse::<Id>()
        .ok()
        .filter(|id| !id.is_nil())
        .context("单项执行标识无效")
}

fn read_status(started: &Value, item: &Value) -> Option<(String, AssignedRunStatus)> {
    let server = string(&item["server"]).ok()?;
    if server.len() > 64
        || !server
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || !local(started)
        || !local(item)
        || started["status"] != "inProgress"
        || item["status"] != "completed"
        || item["tool"] != "run_status"
        || item["readOnlyHint"] != true
        || item["arguments"] != json!({})
        || !item["error"].is_null()
        || ["id", "server", "tool", "arguments", "readOnlyHint"]
            .iter()
            .any(|k| started[k] != item[k])
    {
        return None;
    }
    let result = &item["result"];
    let structured = &result["structuredContent"];
    let [entry] = result["content"].as_array()?.as_slice() else {
        return None;
    };
    if entry["type"] != "text"
        || serde_json::from_str::<Value>(entry["text"].as_str()?).ok()? != *structured
    {
        return None;
    }
    let status: AssignedRunStatus = serde_json::from_value(structured.clone()).ok()?;
    if status.session.is_nil()
        || status.user.is_nil()
        || status.scope.is_nil()
        || status.item.is_nil()
        || status.run.is_some_and(|run| run.is_nil())
        || status.can_finish != status.run.is_some()
        || (status.can_start && (!status.ready || status.can_finish))
    {
        return None;
    }
    Some((server.into(), status))
}

pub(super) fn reply(id: &Value, allow: bool) -> Value {
    if allow {
        json!({"id":id,"result":{"action":"accept","content":{}}})
    } else {
        json!({"id":id,"result":{"action":"decline"}})
    }
}

#[cfg(test)]
mod tests;
