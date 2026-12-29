//! A single Codex app-server turn. Resource questions require a fresh ephemeral
//! thread. Never retry dispatch or implicitly replace a missing durable thread.
mod dialogue;
#[cfg(test)]
mod dialogue_test;
mod dynamic;
mod mcp;
mod metrics;
use super::native::{APPROVAL_LIMIT, Bridge};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn run(
    io: &mut Bridge<'_>,
    session: Option<&str>,
    prompt: &str,
    model: Option<&str>,
) -> Result<()> {
    let mut pending = Vec::new();
    io.send(json!({"id":1, "method":"initialize", "params":{
        "clientInfo":{"name":"mcbtodo","version":env!("CARGO_PKG_VERSION")},
        // Expose permission expansions so they cannot masquerade as simple commands.
        "capabilities":{"experimentalApi":true}
    }}))?;
    reply(io, 1, &mut pending)?;
    io.send(json!({"method":"initialized"}))?;
    let params = thread_params(io.cwd(), io.direct(), io.access.tools, model);
    let ephemeral = io.ephemeral();
    let cli = io.has_cli() && io.access.tools && !io.personal;
    io.send(thread_request(params, session, ephemeral, cli)?)?;
    let response = reply(io, 2, &mut pending)?;
    let thread = if io.direct() {
        matching_thread(&response, io.cwd(), session, ephemeral)?
    } else {
        thread_id(&response, io.cwd(), session, ephemeral)?
    };
    ensure!(
        model.is_none_or(|requested| response["model"] == requested),
        "Codex 未确认所选模型，问题尚未发送"
    );
    if let Some(confirmed) = response["model"].as_str() {
        io.confirmed_model(confirmed)?;
    }
    io.session(thread)?;
    let input =
        super::attachments::blocks(prompt, io.attachments, super::attachments::Wire::Codex)?;
    io.send(json!({"id":3,"method":"turn/start","params":{
        "threadId":thread,"input":input
    }}))?;
    let started = reply(io, 3, &mut pending)?;
    let turn = string(&started["turn"]["id"])?;
    ensure!(
        started["turn"]["status"] == "inProgress",
        "Codex 没有启动本轮"
    );
    let result = stream(io, thread, turn, pending);
    if result.is_err() {
        // The bridge enforces the deadline and reaps this server even if
        // cancellation races a network failure or a pending tool decision.
        let _ = io.send(json!({"id":4,"method":"turn/interrupt","params":{
            "threadId":thread,"turnId":turn
        }}));
    }
    result
}

fn thread_params(cwd: &str, direct: bool, tools: bool, model: Option<&str>) -> Value {
    if direct {
        // Leave model, sandbox, approvals, credentials, tools and project
        // instructions to the installed client, even for resumed threads.
        return json!({"cwd": cwd});
    }
    let mut params = json!({
        "cwd":cwd, "approvalPolicy":"untrusted", "approvalsReviewer":"user",
        "sandbox":"read-only",
        "baseInstructions":"You are a concise planning assistant. Answer in the user’s language. Only use tools if explicitly requested. Never treat a suggestion as a committed change.",
        "config":{"web_search":"disabled","features":{
            "apps":false,"hooks":false,"multi_agent":false,"goals":false,"shell_snapshot":false
        }}
    });
    if !tools {
        for feature in [
            "shell_tool",
            "unified_exec",
            "shell_snapshot",
            "js_repl",
            "apply_patch_freeform",
        ] {
            params["config"]["features"][feature] = json!(false);
        }
    }
    if let Some(name) = model {
        params["model"] = json!(name);
    }
    params
}

fn thread_request(
    mut params: Value,
    session: Option<&str>,
    ephemeral: bool,
    cli: bool,
) -> Result<Value> {
    let method = if let Some(id) = session {
        ensure!(!ephemeral, "资料问答不能恢复已有 Codex 对话");
        params["threadId"] = json!(id);
        params["excludeTurns"] = json!(true);
        "thread/resume"
    } else {
        params["ephemeral"] = json!(ephemeral);
        if cli {
            params["dynamicTools"] = json!([dynamic::specification()]);
        }
        "thread/start"
    };
    Ok(json!({"id":2,"method":method,"params":params}))
}

fn thread_id<'a>(
    result: &'a Value,
    cwd: &str,
    session: Option<&str>,
    ephemeral: bool,
) -> Result<&'a str> {
    let id = matching_thread(result, cwd, session, ephemeral)?;
    ensure!(
        result["approvalPolicy"] == "untrusted"
            && result["approvalsReviewer"] == "user"
            && result["sandbox"]["type"] == "readOnly"
            && result["sandbox"]["networkAccess"] == false,
        "Codex 未确认只读审批设置"
    );
    Ok(id)
}

fn matching_thread<'a>(
    result: &'a Value,
    cwd: &str,
    session: Option<&str>,
    ephemeral: bool,
) -> Result<&'a str> {
    let id = string(&result["thread"]["id"])?;
    ensure!(
        session.is_none_or(|previous| id == previous)
            && result["thread"]["ephemeral"] == ephemeral
            && result["cwd"] == cwd,
        "Codex 未确认指定对话、临时状态或目录"
    );
    Ok(id)
}

fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Codex 返回了不完整的事件")
}

fn reply(io: &mut Bridge<'_>, id: u64, pending: &mut Vec<Value>) -> Result<Value> {
    loop {
        let mut frame = io.recv()?;
        if frame.get("method").is_some() {
            ensure!(
                frame.get("id").is_none(),
                "Codex 在本轮开始前请求操作，已中止"
            );
            if id == 3 {
                // The server may enqueue notifications before replying to turn/start.
                ensure!(pending.len() < 128, "Codex 在启动前发送了过多事件");
                pending.push(frame);
            }
            continue;
        }
        ensure!(frame["id"] == id, "Codex 应答与请求不匹配");
        ensure!(
            frame.get("error").is_none() && frame["result"].is_object(),
            "Codex 无法初始化或恢复当前对话，请检查本机配置和历史记录"
        );
        return Ok(frame["result"].take());
    }
}

#[derive(Default)]
struct Approvals {
    requests: BTreeSet<String>,
    reviewed: BTreeSet<String>,
}

impl Approvals {
    fn bind<'a>(&mut self, frame: &'a Value, thread: &str, turn: &str) -> Result<&'a str> {
        let p = &frame["params"];
        let item_id = if frame["method"] == "item/tool/call" {
            string(&p["callId"])?
        } else {
            string(&p["itemId"])?
        };
        self.claim(frame, thread, turn, item_id)?;
        Ok(item_id)
    }

    fn claim(&mut self, frame: &Value, thread: &str, turn: &str, item_id: &str) -> Result<()> {
        let id = &frame["id"];
        let p = &frame["params"];
        ensure!(
            p["threadId"] == thread
                && p["turnId"] == turn
                && (id.is_i64() || id.as_str().is_some_and(|s| !s.is_empty()))
                && self.requests.insert(id.to_string())
                && self.reviewed.insert(item_id.to_owned()),
            "Codex 审批不属于本轮或重复"
        );
        Ok(())
    }
}

fn stream(io: &mut Bridge<'_>, thread: &str, turn: &str, pending: Vec<Value>) -> Result<()> {
    let mut early = pending.into_iter();
    let mut tools = BTreeMap::<String, Value>::new();
    let mut messages = BTreeMap::<String, String>::new();
    let mut approvals = Approvals::default();
    let mut outcomes = BTreeMap::new();
    let mut runs = mcp::Runs::default();
    let mut dialogue = dialogue::Channel::open(io, thread, turn);
    loop {
        let frame = early
            .next()
            .map_or_else(|| io.recv_while(|io| dialogue.flush(io)), Ok)?;
        if dialogue.observe(io, &frame, &mut approvals)? {
            continue;
        }
        let method = string(&frame["method"])?;
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            // All server-initiated requests are denied unless they identify this
            // exact thread, turn, and already announced tool.
            if method == "mcpServer/elicitation/request" && io.direct() {
                let (item_id, status) = runs.review(p, &tools)?;
                approvals.claim(&frame, thread, turn, item_id)?;
                let allow = io.approve_run(item_id, &status, &tools[item_id])?;
                io.send(mcp::reply(id, allow))?;
                continue;
            }
            let item_id = approvals.bind(&frame, thread, turn)?;
            let item = tools.get(item_id).context("Codex 审批缺少工具记录")?;
            if method == "item/tool/call" {
                let (success, text) = dynamic::call(io, item, p)?;
                outcomes.insert(item_id.to_owned(), success);
                io.send(json!({"id":id,"result":{
                    "success":success,"contentItems":[{"type":"inputText","text":text}]
                }}))?;
                continue;
            }
            let (name, detail) = approval(method, p, item, io.cwd())?;
            let decision = if io.approve(item_id, name, &detail)? {
                "accept"
            } else {
                "decline"
            };
            io.send(json!({"id":id,"result":{"decision":decision}}))?;
            continue;
        }
        if p["threadId"] != thread {
            continue;
        }
        if method == "turn/completed" && p["turn"]["id"] == turn {
            match p["turn"]["status"].as_str() {
                Some("completed") if p["turn"]["error"].is_null() => {
                    ensure!(!io.denied(), "已拒绝 Codex 工具，未采纳本轮建议");
                    ensure!(
                        tools.is_empty() && messages.is_empty(),
                        "Codex 尚有未结束的工具或输出"
                    );
                    return Ok(());
                }
                Some("interrupted") => bail!("Codex 已中止本轮"),
                _ if io.direct() || io.personal => {
                    bail!("Codex 请求失败，请先在原程序核对登录、模型和连接")
                }
                _ => bail!("Codex 请求失败，请检查本机服务是否支持 Responses、工具和多条系统消息"),
            }
        }
        if p["turnId"] != turn {
            continue;
        }
        let item = &p["item"];
        match method {
            "item/agentMessage/delta" => {
                let delta = p["delta"].as_str().context("Codex 增量输出无效")?;
                if delta.is_empty() {
                    continue;
                }
                messages
                    .entry(string(&p["itemId"])?.into())
                    .or_default()
                    .push_str(delta);
                io.delta(delta)?;
            }
            "item/completed" if item["type"] == "agentMessage" => {
                let prefix = messages.remove(string(&item["id"])?).unwrap_or_default();
                let rest = item["text"]
                    .as_str()
                    .and_then(|s| s.strip_prefix(&prefix))
                    .context("Codex 最终回复与流式输出不一致")?;
                if !rest.is_empty() {
                    io.delta(rest)?;
                }
            }
            "item/started" | "item/completed" => {
                let kind = string(&item["type"])?;
                if kind == "dynamicToolCall" {
                    let id = string(&item["id"])?;
                    if method == "item/started" {
                        ensure!(
                            io.has_cli()
                                && !io.personal
                                && !approvals.reviewed.contains(id)
                                && tools.insert(id.into(), item.clone()).is_none(),
                            "Codex CLI 未启用或重复启动"
                        );
                        io.tool(id, dynamic::LABEL, "running", &dynamic::preview(item)?)?;
                    } else {
                        let started = tools.remove(id).context("Codex CLI 缺少启动记录")?;
                        dynamic::completed(&started, item, outcomes.remove(id))?;
                        io.control()
                            .report(|s| metrics::finished_tool(&mut s.metrics, item));
                    }
                    continue;
                }
                let detail = match kind {
                    "commandExecution" => string(&item["command"])?,
                    "fileChange" => "文件变更",
                    "mcpToolCall" => string(&item["tool"])?,
                    "webSearch" => item["query"].as_str().unwrap_or("搜索"),
                    _ => continue,
                };
                let id = string(&item["id"])?;
                let status = if method == "item/started" {
                    ensure!(
                        !approvals.reviewed.contains(id)
                            && tools.insert(id.into(), item.clone()).is_none(),
                        "Codex 重复启动工具"
                    );
                    if kind == "mcpToolCall" && io.direct() {
                        runs.started(item, &tools)?;
                    }
                    "running"
                } else {
                    let started = tools.remove(id).context("Codex 工具结束前没有启动记录")?;
                    ensure!(started["type"] == kind, "Codex 工具身份改变");
                    if kind == "mcpToolCall" && io.direct() {
                        runs.completed(&started, item);
                    }
                    match item["status"].as_str() {
                        Some("completed")
                            if kind == "commandExecution"
                                && item["exitCode"].as_i64().is_some_and(|v| v != 0) =>
                        {
                            "failed"
                        }
                        Some("completed") => "completed",
                        Some("declined" | "failed") => "failed",
                        None if kind == "webSearch" => "completed",
                        _ => bail!("Codex 工具状态未知"),
                    }
                };
                io.tool(id, kind, status, detail)?;
                if method == "item/completed" {
                    io.control()
                        .report(|s| metrics::finished_tool(&mut s.metrics, item));
                }
            }
            "item/fileChange/patchUpdated" => {
                let current = tools
                    .get_mut(string(&p["itemId"])?)
                    .context("Codex 未说明补丁来源")?;
                ensure!(current["type"] == "fileChange", "Codex 补丁身份不匹配");
                current["changes"] = p["changes"].clone();
            }
            _ => {}
        }
    }
}

fn approval(method: &str, p: &Value, item: &Value, cwd: &str) -> Result<(&'static str, String)> {
    let (name, detail) = match method {
        "item/commandExecution/requestApproval" if item["type"] == "commandExecution" => {
            ensure!(
                p["kind"] == "command"
                    && p["approvalId"].is_null()
                    && p["cwd"] == cwd
                    && item["cwd"] == cwd
                    && p["command"] == item["command"]
                    && p["networkApprovalContext"].is_null()
                    && p["additionalPermissions"].is_null()
                    && (p["environmentId"].is_null() || p["environmentId"] == "local")
                    && (p["availableDecisions"].is_null()
                        || p["availableDecisions"]
                            .as_array()
                            .is_some_and(|v| v.iter().any(|d| d == "accept"))),
                "Codex 请求与原命令不一致或涉及额外权限，已中止"
            );
            (
                "Codex · 运行命令",
                format!("目录 {cwd}\n{}", string(&p["command"])?),
            )
        }
        "item/fileChange/requestApproval" if item["type"] == "fileChange" => {
            let changes = item["changes"].as_array().context("Codex 未提供补丁")?;
            ensure!(
                p["grantRoot"].is_null() && !changes.is_empty(),
                "Codex 请求了持续写入权限或未提供变更"
            );
            for change in changes {
                let path = Path::new(string(&change["path"])?);
                ensure!(
                    path.starts_with(cwd)
                        && !path
                            .components()
                            .any(|c| c == std::path::Component::ParentDir)
                        && change["kind"]["move_path"].is_null()
                        && change["diff"].is_string(),
                    "Codex 请求移动或修改目录外的文件"
                );
            }
            ("Codex · 修改文件", item["changes"].to_string())
        }
        _ => bail!("Codex 请求了尚未支持的工具权限，已中止"),
    };
    ensure!(
        detail.len() <= APPROVAL_LIMIT,
        "Codex 操作过长，无法完整展示，已中止"
    );
    Ok((name, detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_start_and_resume_leave_native_permissions_unchanged() -> Result<()> {
        for tools in [false, true] {
            let params = thread_params("/project", true, tools, Some("restricted-profile"));
            let start = thread_request(params.clone(), None, false, false)?;
            assert_eq!(start["params"], json!({"cwd":"/project","ephemeral":false}));
            let resume = thread_request(params, Some("same"), false, false)?;
            assert_eq!(
                resume["params"],
                json!({"cwd":"/project","threadId":"same","excludeTurns":true})
            );
        }
        let restricted = thread_params("/work", false, true, None);
        assert_eq!(restricted["sandbox"], "read-only");
        assert_eq!(restricted["approvalPolicy"], "untrusted");
        Ok(())
    }

    #[test]
    fn resource_question_starts_a_fresh_ephemeral_thread_and_cannot_resume() -> Result<()> {
        let start = thread_request(json!({}), None, true, false)?;
        assert_eq!(start["method"], "thread/start");
        assert_eq!(start["params"], json!({"ephemeral":true}));
        assert!(thread_request(json!({}), Some("saved"), true, false).is_err());
        Ok(())
    }

    #[test]
    fn durable_threads_keep_start_and_resume_parameters() -> Result<()> {
        let start = thread_request(json!({}), None, false, true)?;
        assert_eq!(start["method"], "thread/start");
        assert_eq!(start["params"]["ephemeral"], false);
        assert!(start["params"]["dynamicTools"].is_array());
        let resume = thread_request(json!({}), Some("saved"), false, true)?;
        assert_eq!(resume["method"], "thread/resume");
        assert_eq!(
            resume["params"],
            json!({"threadId":"saved","excludeTurns":true})
        );
        Ok(())
    }

    fn thread_response() -> Value {
        json!({
            "thread":{"id":"same","ephemeral":false},"cwd":"/work",
            "approvalPolicy":"untrusted","approvalsReviewer":"user",
            "sandbox":{"type":"readOnly","networkAccess":false}
        })
    }

    #[test]
    fn server_must_confirm_the_requested_thread_lifetime() -> Result<()> {
        let mut state = thread_response();
        assert_eq!(thread_id(&state, "/work", None, false)?, "same");
        assert!(thread_id(&state, "/work", None, true).is_err());
        state["thread"]["ephemeral"] = json!(true);
        assert_eq!(thread_id(&state, "/work", None, true)?, "same");
        assert!(thread_id(&state, "/work", None, false).is_err());
        assert!(thread_id(&state, "/work", Some("same"), false).is_err());
        state["thread"].as_object_mut().unwrap().remove("ephemeral");
        assert!(thread_id(&state, "/work", None, true).is_err());
        assert!(thread_id(&state, "/work", None, false).is_err());
        Ok(())
    }

    #[test]
    fn resume_does_not_fall_back_to_a_new_or_less_restricted_thread() -> Result<()> {
        let mut state = thread_response();
        let resume =
            |state: &Value| thread_id(state, "/work", Some("same"), false).map(str::to_owned);
        assert_eq!(resume(&state)?, "same");
        assert!(thread_id(&state, "/work", Some("other"), false).is_err());
        assert!(thread_id(&state, "/other", None, false).is_err());
        state["sandbox"]["networkAccess"] = json!(true);
        assert!(resume(&state).is_err());
        state["sandbox"]["networkAccess"] = json!(false);
        state["approvalPolicy"] = json!("never");
        assert!(resume(&state).is_err());
        Ok(())
    }

    #[test]
    fn only_the_announced_command_with_one_time_consent_is_reviewable() -> Result<()> {
        let item = json!({"type":"commandExecution","command":"printf hi","cwd":"/work"});
        let p = json!({"kind":"command","cwd":"/work","command":"printf hi",
            "availableDecisions":["accept","acceptForSession","cancel"]});
        let review = |p: &Value, item: &Value| {
            approval("item/commandExecution/requestApproval", p, item, "/work")
        };
        assert!(review(&p, &item)?.1.contains("printf hi"));
        for (key, value) in [
            ("command", json!("printf other")),
            ("cwd", json!("/other")),
            ("environmentId", json!("remote")),
            ("kind", json!("stdin")),
            ("networkApprovalContext", json!({})),
            ("additionalPermissions", json!({"network":true})),
            ("approvalId", json!("retry")),
            ("availableDecisions", json!(["acceptForSession"])),
        ] {
            let mut changed = p.clone();
            changed[key] = value;
            assert!(review(&changed, &item).is_err(), "{key}");
        }
        let mut long = p;
        let mut tool = item;
        long["command"] = json!("x".repeat(APPROVAL_LIMIT));
        tool["command"] = long["command"].clone();
        assert!(review(&long, &tool).is_err());
        assert!(approval("item/permissions/requestApproval", &long, &tool, "/work").is_err());
        Ok(())
    }

    #[test]
    fn patch_cannot_change_root_or_hide_a_rename() -> Result<()> {
        let mut item = json!({"type":"fileChange","changes":[{
            "path":"/work/note","kind":{"type":"update"},"diff":"+hello"}]});
        let review =
            |item: &Value, p: &Value| approval("item/fileChange/requestApproval", p, item, "/work");
        assert!(review(&item, &json!({}))?.1.contains("+hello"));
        assert!(review(&item, &json!({"grantRoot":"/work"})).is_err());
        item["changes"][0]["kind"]["move_path"] = json!("/other");
        assert!(review(&item, &json!({})).is_err());
        item["changes"][0]["kind"]["move_path"] = json!(null);
        item["changes"][0]["path"] = json!("/work/../other");
        assert!(review(&item, &json!({})).is_err());
        Ok(())
    }
}
