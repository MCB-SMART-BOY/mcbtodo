//! One foreground turn on an exclusively leased Codex app-server connection.
//! Resource questions require a fresh ephemeral thread. Never retry dispatch
//! or implicitly replace a missing durable thread.
mod dialogue;
#[cfg(test)]
mod dialogue_test;
mod dynamic;
mod mcp;
mod metrics;
mod skills;
use super::failure::Kind;
use super::native::{APPROVAL_LIMIT, Bridge};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use mcbtodo_agent_codex::app_server::{
    self as codex, Approvals, Failure, Notification, matching_thread, string,
};

impl codex::Stdio for Bridge<'_> {
    fn send(&mut self, frame: Value) -> Result<()> {
        Bridge::send(self, frame)
    }
    fn cancelled(&self) -> bool {
        self.control().check().is_err()
    }
    fn recv_interrupt(&mut self, deadline: std::time::Instant) -> Result<Value> {
        self.codex_shutdown_frame(deadline)
    }
    fn recv(&mut self) -> Result<Value> {
        Bridge::recv(self)
    }
}

fn diagnostic(error: anyhow::Error, stage: &'static str) -> anyhow::Error {
    let Some(failure) = error.downcast_ref::<Failure>() else {
        return error;
    };
    let kind = match failure {
        Failure::Auth => Kind::Auth,
        Failure::RateLimit => Kind::RateLimit,
        Failure::Quota => Kind::Quota,
        Failure::Context => Kind::Context,
        Failure::Model => Kind::Model,
        Failure::Service => Kind::Service,
        Failure::Timeout => Kind::Timeout,
        Failure::Cancelled => Kind::Cancelled,
        Failure::Incomplete => Kind::Incomplete,
        Failure::Protocol => Kind::Protocol,
        Failure::Unknown => Kind::Unknown,
    };
    kind.at(stage)
}

pub(super) fn run(
    io: &mut Bridge<'_>,
    connection: &mut codex::Session,
    session: Option<&str>,
    prompt: &str,
    model: Option<&str>,
) -> Result<()> {
    let initialized = connection
        .initialize(io, env!("CARGO_PKG_VERSION"))
        .map_err(|e| diagnostic(e, "Codex 初始化失败"))?;
    let params = thread_params(io.cwd(), Route::for_bridge(io), io.access.tools, model);
    let ephemeral = io.ephemeral();
    let cli = io.has_cli() && io.access.tools && !io.personal;
    let response = connection
        .open_thread(
            io,
            params,
            session,
            ephemeral,
            cli.then(dynamic::specification),
        )
        .map_err(|e| diagnostic(e, "Codex 未能打开会话"))?;
    let thread = if io.direct() {
        matching_thread(&response, io.cwd(), session, ephemeral)?
    } else {
        thread_id(&response, io.cwd(), session, ephemeral)?
    };
    if model.is_some_and(|requested| response["model"] != requested) {
        return Err(Kind::Model.at("Codex 未确认所选模型，问题尚未发送"));
    }
    if let Some(confirmed) = response["model"].as_str() {
        io.confirmed_model(confirmed)?;
    }
    io.session(thread)?;
    io.codex_thread = Some(thread.to_owned());
    let input =
        super::attachments::blocks(prompt, io.attachments, super::attachments::Wire::Codex)?;
    let message = io
        .foreground()
        .then(|| mcbtodo_domain::Id::new_v4().to_string());
    let started = connection
        .start_turn(io, thread, input, message.as_deref())
        .map_err(|e| diagnostic(e, "Codex 未确认本轮开始"))?;
    let turn = started.id.as_str();
    let discovery = skills::Discovery::start(io, &initialized, thread, connection);
    let mut terminal = false;
    let result = stream(
        io,
        connection,
        thread,
        turn,
        started.pending,
        discovery,
        &mut terminal,
    );
    if result.as_ref().is_err_and(disconnected) {
        return result;
    }
    if !terminal && let Err(error) = result {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        let cancelled = io.control().check().is_err();
        let confirmation = connection.interrupt(io, thread, turn, deadline);
        if !cancelled {
            // Preserve the original diagnostic for timeouts, denied operations
            // and wire errors even when cleanup also required an interrupt.
            return Err(error);
        }
        return Err(error.context(codex::InterruptReceipt::from_exchange(confirmation)));
    }
    result
}

pub(super) fn disconnected(error: &anyhow::Error) -> bool {
    error.is::<super::AgentProcessExit>()
        || error.downcast_ref::<std::io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::UnexpectedEof
            )
        })
}

/// Recovery has no prompt argument and cannot start a turn. Revalidate the
/// original read-only policy before fetching any history.
pub(super) fn recover(
    io: &mut Bridge<'_>,
    connection: &mut codex::Session,
    replay: &codex::Replay,
    model: Option<&str>,
) -> Result<String> {
    let cwd = io.cwd().to_owned();
    let params = thread_params(&cwd, Route::for_bridge(io), io.access.tools, model);
    connection.initialize(io, env!("CARGO_PKG_VERSION"))?;
    let previous = Some(replay.thread());
    let response = connection.open_thread(io, params, previous, false, None)?;
    if io.direct() {
        matching_thread(&response, &cwd, previous, false)?;
    } else {
        thread_id(&response, &cwd, previous, false)?;
    }
    ensure!(
        model.is_none_or(|expected| response["model"] == expected),
        "重连后模型已变化"
    );
    replay.recover(connection, io, &cwd)
}

enum Route {
    Project,
    Account,
    Loopback,
}

impl Route {
    fn for_bridge(io: &Bridge<'_>) -> Self {
        if io.direct() {
            Self::Project
        } else if io.personal {
            Self::Account
        } else {
            Self::Loopback
        }
    }
}

fn thread_params(cwd: &str, route: Route, tools: bool, model: Option<&str>) -> Value {
    if matches!(route, Route::Project) {
        // Leave model, sandbox, approvals, credentials, tools and project
        // instructions to the installed client, even for resumed threads.
        return json!({"cwd": cwd});
    }
    let mut params = json!({
        "cwd":cwd, "approvalPolicy":"untrusted", "approvalsReviewer":"user",
        "sandbox":"read-only",
        "config":{"web_search":"disabled","features":{
            "apps":false,"hooks":false,"multi_agent":false,"goals":false,"shell_snapshot":false
        }}
    });
    const INSTRUCTIONS: &str = "You are a concise planning assistant. Answer in the user’s language. Only use tools if explicitly requested. Never treat a suggestion as a committed change.";
    if matches!(route, Route::Loopback) {
        // The app-server groups developer instructions with its permissions
        // and skills. Suppress its separate prefix: some local Responses
        // servers map each developer message to a separate system message,
        // which single-system chat templates reject.
        params["baseInstructions"] = json!("");
        params["developerInstructions"] = json!(INSTRUCTIONS);
    } else {
        params["baseInstructions"] = json!(INSTRUCTIONS);
    }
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

fn stream(
    io: &mut Bridge<'_>,
    connection: &mut codex::Session,
    thread: &str,
    turn: &str,
    pending: Vec<Value>,
    mut discovery: Option<skills::Discovery>,
    terminal: &mut bool,
) -> Result<()> {
    let mut early = std::collections::VecDeque::from(pending);
    let mut active = codex::Turn::new(thread, turn);
    let mut tools = BTreeMap::<String, Value>::new();
    let mut approvals = Approvals::default();
    let mut outcomes = BTreeMap::new();
    let mut runs = mcp::Runs::default();
    let mut dialogue = dialogue::Channel::open(io, thread, turn);
    loop {
        let frame = early
            .pop_front()
            .or_else(|| connection.next_event(thread))
            .map_or_else(|| io.recv_while(|io| dialogue.flush(io, connection)), Ok)?;
        if connection.route_other(thread, &frame)? {
            continue;
        }
        // Optional client replies must never satisfy a steer or a server request.
        if let Some(probe) = &mut discovery
            && probe.observe(&frame, io.cwd(), |entries| {
                if io.foreground() {
                    io.control().replace_completions(entries);
                }
            })
        {
            connection.discard_late_probe(&frame);
            continue;
        }
        if connection.discard_late_probe(&frame) {
            continue;
        }
        if frame.get("id").is_none() {
            connection.observe_notification(&frame)?;
            *terminal = frame["method"] == "turn/completed"
                && frame["params"]["threadId"] == thread
                && frame["params"]["turn"]["id"] == turn;
        }
        if dialogue.observe(io, &frame, &mut approvals, connection)? {
            continue;
        }
        let method = string(&frame["method"])?;
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            // All server-initiated requests are denied unless they identify this
            // exact thread, turn, and already announced tool.
            let run = if method == "mcpServer/elicitation/request" && io.direct() {
                Some(runs.review(p, &tools)?)
            } else {
                None
            };
            let item_id = if let Some((item_id, _)) = &run {
                approvals.claim(&frame, thread, turn, item_id)?;
                *item_id
            } else {
                approvals.bind(&frame, thread, turn)?
            };
            let item = tools.get(item_id).context("Codex 审批缺少工具记录")?;
            while let Some(next) = connection.next_event(thread) {
                early.push_back(next);
            }
            let mut watch = codex::ApprovalWatch::new(thread, turn, id, item_id);
            let result = early.iter().try_for_each(|next| watch.inspect(next));
            *terminal = watch.terminal();
            result.map_err(|e| diagnostic(e, "Codex 本轮请求失败"))?;
            let result = io.with_codex_approval(watch, terminal, |io| {
                let response = if let Some((_, status)) = run {
                    mcp::reply(id, io.approve_run(item_id, &status, item)?)
                } else if method == "item/tool/call" {
                    let (success, text) = dynamic::call(io, item, p)?;
                    outcomes.insert(item_id.to_owned(), success);
                    codex::tool_response(id, success, &text)
                } else {
                    let (name, detail) = approval(method, p, item, io.cwd())?;
                    codex::approval_response(id, io.approve(item_id, name, &detail)?)
                };
                io.send(response)
            });
            result.map_err(|e| diagnostic(e, "Codex 本轮请求失败"))?;
            continue;
        }
        let (method, p) = match active
            .observe(&frame)
            .map_err(|e| diagnostic(e, "Codex 本轮请求失败"))?
        {
            Notification::Ignore => continue,
            Notification::Text(text) => {
                connection.cache_text(&frame, text)?;
                io.delta(text)?;
                continue;
            }
            Notification::Completed => {
                if !dialogue.settled() {
                    connection.retire();
                }
                ensure!(!io.denied(), "已拒绝 Codex 工具，未采纳本轮建议");
                ensure!(tools.is_empty(), "Codex 尚有未结束的工具或输出");
                return Ok(());
            }
            Notification::Item(method, p) => (method, p),
        };
        let item = &p["item"];
        match method {
            "item/started" | "item/completed" => {
                let kind = string(&item["type"])?;
                if kind == "dynamicToolCall" {
                    let id = string(&item["id"])?;
                    if method == "item/started" {
                        ensure!(
                            io.has_cli()
                                && !io.personal
                                && !approvals.reviewed(id)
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
                        !approvals.reviewed(id) && tools.insert(id.into(), item.clone()).is_none(),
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

    use crate::desk::Desk;

    #[test]
    fn agent_failure_mapping_keeps_only_the_category() {
        let error = diagnostic(Failure::Auth.into(), "Codex 本轮请求失败").context("外层");
        assert_eq!(Desk::agent_failure_code(&error), Some("auth"));
        assert_eq!(
            Desk::agent_failure_code(&anyhow::anyhow!("unauthorized")),
            None
        );
    }

    #[test]
    fn receipt_is_from_the_matched_wire_exchange_and_not_program_text() {
        for (receipt, code) in [
            (codex::InterruptReceipt::Confirmed, "interrupt_confirmed"),
            (
                codex::InterruptReceipt::Unconfirmed,
                "interrupt_unconfirmed",
            ),
        ] {
            let error = anyhow::anyhow!("stop").context(receipt).context("outer");
            assert_eq!(Desk::agent_failure_code(&error), Some(code));
            assert_eq!(
                Desk::agent_failure_code(&anyhow::Error::msg(receipt.to_string())),
                None
            );
        }
        let lost = Kind::HistoryUnconfirmed.at("原轮次未恢复");
        assert_eq!(Desk::agent_failure_code(&lost), Some("history_unconfirmed"));
    }

    #[test]
    fn project_start_and_resume_leave_native_permissions_unchanged() {
        for tools in [true, false] {
            assert_eq!(
                thread_params(
                    "/project",
                    Route::Project,
                    tools,
                    Some("restricted-profile")
                ),
                json!({"cwd":"/project"})
            );
        }
        let restricted = thread_params("/work", Route::Account, true, None);
        assert_eq!(restricted["sandbox"], "read-only");
        assert_eq!(restricted["approvalPolicy"], "untrusted");
    }

    #[test]
    fn loopback_groups_instructions_without_changing_the_tool_or_permission_policy() {
        for tools in [false, true] {
            let model = Some("local-model");
            let mut account = thread_params("/work", Route::Account, tools, model);
            let mut local = thread_params("/work", Route::Loopback, tools, model);
            assert!(account.get("developerInstructions").is_none());
            assert_eq!(local["baseInstructions"], "");
            assert!(
                local["developerInstructions"]
                    .as_str()
                    .is_some_and(|t| !t.is_empty())
            );
            let instructions = local
                .as_object_mut()
                .unwrap()
                .remove("developerInstructions")
                .unwrap();
            assert_eq!(account["baseInstructions"], instructions);
            account["baseInstructions"] = json!("");
            assert_eq!(local, account);
        }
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
