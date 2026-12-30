//! ACP 1 over stdio. A connection serves one prompt. Agents own their
//! transcripts, and a failed resume never triggers a second prompt.
//!
//! Independent implementation checked against anomalyco/opencode v2.7.0
//! (0bca64a044e2313bc4120aabb9b7eef995dcee1c, MIT, Copyright (c) 2025 opencode).
//! See [ACP handlers](https://github.com/anomalyco/opencode/tree/v2.7.0/packages/cli-rs/crates/acp/src)
//! and [official client fixtures](https://github.com/anomalyco/opencode/blob/v2.7.0/packages/cli/test/acp/subprocess.ts).
//! `agent` and `service` define the requests. `sessions` publishes commands after
//! the opening reply. `prompt` resolves slash commands from unmodified text.
//! `permission` interprets literal option IDs. No terminal auth or child updates.
pub mod commands;
mod standard;

/// Host callbacks for a single stdio connection. Frames are unmodified ACP JSON-RPC.
/// The host owns transport, access decisions, attachment validation and persistence.
pub trait Host {
    fn client_version(&self) -> &'static str;
    fn cwd(&self) -> &str;
    fn send(&mut self, frame: Value) -> Result<()>;
    fn recv(&mut self) -> Result<Value>;
    fn blocks(&self, prompt: &str, image: bool) -> Result<Vec<Value>>;
    fn session(&mut self, id: &str) -> Result<()>;
    fn confirmed_model(&mut self, model: &str) -> Result<()>;
    fn foreground(&self) -> bool;
    fn replace_completions(&self, entries: Vec<commands::Entry>);
    fn delta(&mut self, text: &str) -> Result<()>;
    fn tool(&mut self, id: &str, name: &str, status: &str, detail: &str) -> Result<()>;
    fn tools_allowed(&self) -> bool;
    fn denied(&self) -> bool;
    fn approve(&mut self, id: &str, name: &str, detail: &str) -> Result<bool>;
    fn cli_failed(&self) -> Result<bool>;
}

pub const APPROVAL_LIMIT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Auth,
    Model,
    Cancelled,
    Session,
    Incomplete,
    Refusal,
    Protocol,
    Unknown,
}
impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ACP 请求未完成")
    }
}
impl std::error::Error for Kind {}
impl Kind {
    fn at(self, stage: &'static str) -> anyhow::Error {
        anyhow::Error::new(self).context(stage)
    }
}

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
enum Driver<'a> {
    OpenCode(&'a str),
    Standard(Option<&'a str>),
}

/// Send one prompt to OpenCode 2 using the workbench local provider.
pub fn run(io: &mut dyn Host, session: Option<&str>, prompt: &str, model: &str) -> Result<()> {
    turn(io, session, prompt, Driver::OpenCode(model))
}

/// Existing standard ACP profiles keep their agent-defined model selectors.
pub fn run_acp(
    io: &mut dyn Host,
    session: Option<&str>,
    prompt: &str,
    model: Option<&str>,
) -> Result<()> {
    turn(io, session, prompt, Driver::Standard(model))
}

fn resume_method(caps: &Value) -> Option<&'static str> {
    if caps["sessionCapabilities"]["resume"].is_object() {
        Some("session/resume")
    } else if caps["loadSession"] == true {
        Some("session/load")
    } else {
        None
    }
}

fn turn(io: &mut dyn Host, session: Option<&str>, prompt: &str, driver: Driver<'_>) -> Result<()> {
    let version = io.client_version();
    let hello = request(
        io,
        1,
        "initialize",
        json!({
            "protocolVersion":1, "clientCapabilities":{},
            "clientInfo":{"name":"mcbtodo","version":version}
        }),
    )?;
    ensure!(hello["protocolVersion"] == 1, "需要 ACP 1 协议");
    let blocks = io.blocks(
        prompt,
        hello["agentCapabilities"]["promptCapabilities"]["image"] == true,
    )?;
    let mut params = json!({"cwd":io.cwd(),"mcpServers":[]});
    if matches!(driver, Driver::OpenCode(_)) {
        // Only this driver installs OpenCode 2's "permissions" dialect.
        // v1 can silently skip those rules.
        let info = &hello["agentInfo"];
        ensure!(
            info["name"] == "OpenCode"
                && info["version"]
                    .as_str()
                    .is_some_and(|v| v.starts_with("2.")),
            "需要支持逐次审批的 OpenCode 2 和 ACP 1"
        );
        params["additionalDirectories"] = json!([]);
    }
    let resume = resume_method(&hello["agentCapabilities"]);
    let method = if let Some(id) = session {
        params["sessionId"] = json!(id);
        resume.ok_or_else(|| Kind::Session.at("ACP 程序无法恢复此会话，请新建对话"))?
    } else {
        "session/new"
    };
    let opened = request(io, 2, method, params)?;
    let id = match session {
        // request has already checked the optional echoed sessionId.
        Some(id) => id,
        None => string(&opened["sessionId"])?,
    };
    ensure!(
        id.len() <= 256 && !id.chars().any(char::is_control),
        "ACP 会话编号无效"
    );
    match driver {
        Driver::OpenCode(model) => {
            io.session(id)?;
            select_opencode(io, id, model)?;
        }
        Driver::Standard(model) => {
            standard::select(io, id, &opened, model).map_err(model_error)?;
            if resume.is_some() {
                io.session(id)?;
            }
        }
    }
    io.send(
        json!({"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{
            "sessionId":id,"prompt":blocks
        }}),
    )?;
    let result = stream(io, id, driver);
    if result.is_err() {
        let _ =
            io.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}}));
    }
    result
}

// The standard driver also performs RPCs. Keep their original typed
// failures, including authentication failures during model selection.
fn model_error(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<&'static str>().copied() {
        Some(
            msg @ ("ACP 程序未确认所选模型"
            | "ACP 程序没有列出所选模型"
            | "ACP 程序未提供模型选择，请移除 model 或改用程序参数"
            | "ACP 模型选择器已变化"),
        ) => Kind::Model.at(msg),
        _ => error,
    }
}

fn select_opencode(io: &mut dyn Host, id: &str, model: &str) -> Result<()> {
    let route = format!("local/{model}");
    let options = request(
        io,
        3,
        "session/set_config_option",
        json!({
            "sessionId":id, "configId":"model", "value":route
        }),
    )?;
    check_route(&options, &route)?;
    io.confirmed_model(model)
}

fn check_route(options: &Value, route: &str) -> Result<()> {
    let mut models = options["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["id"] == "model");
    if models.next().is_none_or(|o| o["currentValue"] != route) || models.next().is_some() {
        return Err(Kind::Model.at("OpenCode 未确认所选模型"));
    }
    Ok(())
}

fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("ACP 事件缺少必要信息")
}

fn response(mut frame: Value, id: u64) -> Result<Value> {
    ensure!(frame["id"] == id, "ACP 应答与请求不匹配");
    if let Some(error) = frame.get("error") {
        // ACP v1 error codes. A request id identifies the operation only.
        let kind = match error["code"].as_i64() {
            _ if frame.get("result").is_some() => Kind::Protocol,
            Some(-32000) => Kind::Auth,
            Some(-32800) => Kind::Cancelled,
            Some(-32002) if id == 2 => Kind::Session,
            Some(-32700 | -32602..=-32600) | None => Kind::Protocol,
            _ => Kind::Unknown,
        };
        return Err(kind.at(match (kind, id) {
            (Kind::Auth, _) => "ACP 程序未登录，请在所选配置中完成授权",
            (Kind::Cancelled, _) => "ACP 程序已中止",
            (_, 1) => "ACP 初始化失败",
            (_, 2) => "ACP 程序未能打开会话",
            (_, 3) => "ACP 程序未能设置模型",
            _ => "ACP 请求失败，请检查模型、登录和连接",
        }));
    }
    if !frame["result"].is_object() {
        return Err(Kind::Protocol.at("ACP 没有返回有效结果"));
    }
    Ok(frame["result"].take())
}

fn request(io: &mut dyn Host, id: u64, method: &str, params: Value) -> Result<Value> {
    let expected = params["sessionId"].as_str();
    let mut pending = commands::Pending::default();
    io.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
    loop {
        let frame = io.recv()?;
        ensure!(frame["jsonrpc"] == "2.0", "ACP RPC 格式无效");
        if frame.get("method").is_none() {
            let result = response(frame, id)?;
            if let Some(session) = expected {
                ensure!(
                    result.get("sessionId").is_none_or(|id| id == session),
                    "ACP 程序恢复了另一条会话"
                );
            }
            if io.foreground()
                && let Some(entries) = pending.confirmed(expected, &result)
            {
                io.replace_completions(entries);
            }
            return Ok(result);
        }
        // session/load can replay every historic chunk and tool. None belong
        // to this turn. Never answer an unsolicited request during startup.
        ensure!(
            frame.get("id").is_none(),
            "ACP 程序在发送前请求操作，已中止"
        );
        if io.foreground() && method != "initialize" && frame["method"] == "session/update" {
            pending.observe(&frame["params"], expected);
        }
    }
}

struct Call {
    name: String,
    input: Value,
    approved: bool,
    standard: Option<standard::Details>,
}

#[derive(Default)]
struct Calls {
    active: BTreeMap<String, Call>,
    seen: BTreeSet<String>,
}

impl Calls {
    fn start(&mut self, driver: Driver<'_>, id: &str, update: &Value) -> Result<()> {
        ensure!(
            self.seen.len() < 64 && id.len() <= 256 && self.seen.insert(id.to_owned()),
            "ACP 工具编号重复或超过上限"
        );
        let (name, standard) = match driver {
            Driver::OpenCode(_) => (string(&update["name"])?, None),
            Driver::Standard(_) => (standard::name(update)?, Some(standard::Details::default())),
        };
        ensure!(
            !id.starts_with("cli-") && !name.starts_with("mcbtodo · "),
            "ACP 程序不能代替本机出具回执"
        );
        self.active.insert(
            id.into(),
            Call {
                name: name.into(),
                input: Value::Null,
                approved: false,
                standard,
            },
        );
        Ok(())
    }

    fn approve<'a>(
        &mut self,
        io: &mut dyn Host,
        driver: Driver<'_>,
        p: &'a Value,
    ) -> Result<&'a str> {
        ensure!(io.tools_allowed() && !io.denied(), "本轮不允许工具操作");
        let asked = &p["toolCall"];
        let id = string(&asked["toolCallId"])?;
        // ACP agents may request permission before their first notification.
        // OpenCode must always link back to an already announced call.
        if matches!(driver, Driver::Standard(_)) && !self.active.contains_key(id) {
            self.start(driver, id, asked)?;
            io.tool(id, &self.active[id].name, "running", "")?;
        }
        let call = self.active.get_mut(id).context("ACP 请求了未知工具")?;
        let (once, reject, detail) = permission(p, call)?;
        // OpenCode interprets option IDs directly, even if kind is inconsistent.
        if matches!(driver, Driver::OpenCode(_)) {
            ensure!(
                once == "once" && reject == "reject",
                "OpenCode 单次审批标识无效"
            );
        }
        let allowed = io.approve(id, &call.name, &detail)?;
        call.approved = allowed;
        Ok(if allowed { once } else { reject })
    }
}

fn finish(result: &Value) -> Result<()> {
    match result["stopReason"].as_str() {
        Some("end_turn") => Ok(()),
        Some("cancelled") => Err(Kind::Cancelled.at("ACP 程序已中止")),
        Some("refusal") => Err(Kind::Refusal.at("ACP 程序拒绝继续本轮")),
        Some("max_tokens" | "max_turn_requests") => {
            Err(Kind::Incomplete.at("ACP 本轮达到上限，没有生成草稿"))
        }
        _ => Err(Kind::Unknown.at("ACP 程序未完整结束本轮，没有生成草稿")),
    }
}

fn child(params: &Value, item: &Value) -> bool {
    [params, item]
        .iter()
        .any(|v| v["_meta"].get("opencode/child-session").is_some())
        || item
            .get("sessionId")
            .is_some_and(|id| id != &params["sessionId"])
}

fn stream(io: &mut dyn Host, session: &str, driver: Driver<'_>) -> Result<()> {
    let mut calls = Calls::default();
    let mut requests = BTreeSet::new();
    loop {
        let frame = io.recv()?;
        ensure!(frame["jsonrpc"] == "2.0", "ACP RPC 格式无效");
        let Some(method) = frame.get("method") else {
            let result = response(frame, 4)?;
            ensure!(
                result.get("sessionId").is_none_or(|id| id == session),
                "ACP 应答不属于当前会话"
            );
            ensure!(!io.denied(), "已拒绝 ACP 工具，未采纳本轮建议");
            ensure!(calls.active.is_empty(), "ACP 仍有工具未结束");
            return finish(&result);
        };
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            ensure!(
                method == "session/request_permission"
                    && p["sessionId"] == session
                    && !child(p, &p["toolCall"])
                    && (id.is_i64()
                        || id.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 256))
                    && requests.insert(id.to_string()),
                "ACP 操作不受支持、请求不属于本轮或重复"
            );
            let choice = calls.approve(io, driver, p).inspect_err(|_| {
                let _ = io.send(json!({"jsonrpc":"2.0","id":id,"result":{
                    "outcome":{"outcome":"cancelled"}
                }}));
            })?;
            io.send(json!({"jsonrpc":"2.0","id":id,"result":{
                "outcome":{"outcome":"selected","optionId":choice}
            }}))?;
            continue;
        }
        if method != "session/update" {
            continue;
        }
        // Only optional command advertisements can be ignored across
        // sessions. Requests above and all other updates remain strict.
        if commands::advertised(p) {
            if io.foreground()
                && let Some(entries) = commands::current(p, session)
            {
                io.replace_completions(entries);
            }
            continue;
        }
        ensure!(p["sessionId"] == session, "ACP 更新不属于当前会话");
        let u = &p["update"];
        ensure!(!child(p, u), "OpenCode 子会话未获得授权");
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                io.delta(
                    u["content"]["text"]
                        .as_str()
                        .context("ACP 程序返回无效文本")?,
                )?;
            }
            Some("tool_call" | "tool_call_update") => tool(io, &mut calls, u, driver)?,
            Some("config_option_update") => match driver {
                Driver::Standard(model) => {
                    standard::check_model(io, u, model).map_err(model_error)?
                }
                Driver::OpenCode(model) => check_route(u, &format!("local/{model}"))?,
            },
            // No transcript replay, hidden thoughts or metadata in the answer.
            _ => {}
        }
    }
}

fn shell_failed(output: &Value) -> bool {
    [
        &output["exitCode"],
        &output["exit"],
        &output["metadata"]["exit"],
    ]
    .into_iter()
    .any(|value| value.as_i64().is_some_and(|code| code != 0))
        || output["error"]
            .as_str()
            .is_some_and(|message| !message.is_empty())
}

fn tool(io: &mut dyn Host, calls: &mut Calls, u: &Value, driver: Driver<'_>) -> Result<()> {
    let id = string(&u["toolCallId"])?;
    if u["sessionUpdate"] == "tool_call" {
        calls.start(driver, id, u)?;
    }
    let call = calls.active.get_mut(id).context("ACP 未说明工具来源")?;
    if let Some(standard) = &mut call.standard {
        standard.update(&call.name, u, call.approved)?;
    } else {
        ensure!(
            u.get("name").is_none_or(|name| name == &call.name),
            "OpenCode 更改了正在运行的工具"
        );
    }
    if let Some(input) = u.get("rawInput") {
        ensure!(
            !call.approved || *input == call.input,
            "ACP 程序更改了已审批的参数"
        );
        call.input = input.clone();
    }
    let status = match u["status"].as_str() {
        Some("pending" | "in_progress") | None => "running",
        Some("completed") => {
            ensure!(
                call.approved,
                "ACP 程序未经逐次审批即报告工具成功，请检查权限配置"
            );
            "completed"
        }
        Some("failed") => "failed",
        _ => bail!("ACP 工具状态未知"),
    };
    let detail = u["content"][0]["content"]["text"]
        .as_str()
        .or_else(|| u["rawOutput"]["error"].as_str())
        .or_else(|| u["title"].as_str())
        .unwrap_or("");
    let shell = call.name == "shell" && status != "running";
    if shell && io.cli_failed()? {
        let failure = format!("本轮原生 CLI 有命令失败，请核对写入回执。\n{detail}");
        io.tool(id, &call.name, "failed", &failure)?;
    } else if shell && shell_failed(&u["rawOutput"]) {
        io.tool(id, &call.name, "failed", detail)?;
    } else {
        io.tool(id, &call.name, status, detail)?;
    }
    if status != "running" {
        calls.active.remove(id);
    }
    Ok(())
}

// The request's numeric ID can coincide with a client RPC ID. Use the method,
// session, active tool and exact arguments before selecting any option.
fn permission<'a>(p: &'a Value, call: &mut Call) -> Result<(&'a str, &'a str, String)> {
    let tool = &p["toolCall"];
    ensure!(!call.approved, "ACP 工具已经审批过");
    let detail = if let Some(standard) = &mut call.standard {
        standard.preview(&call.name, &mut call.input, tool)?
    } else {
        ensure!(
            tool["name"] == call.name
                && tool["rawInput"].is_object()
                && tool["rawInput"] == call.input,
            "OpenCode 的审批对象或参数与当前工具不符"
        );
        preview(tool)?
    };
    let options = p["options"].as_array().context("ACP 缺少审批选项")?;
    let mut ids = BTreeSet::new();
    let mut once = None;
    let mut reject = None;
    for option in options {
        let id = string(&option["optionId"])?;
        ensure!(ids.insert(id), "ACP 审批选项重复");
        match option["kind"].as_str() {
            Some("allow_once") => ensure!(once.replace(id).is_none(), "ACP 单次允许选项重复"),
            Some("reject_once") => {
                ensure!(reject.replace(id).is_none(), "ACP 单次拒绝选项重复")
            }
            _ => {}
        }
    }
    Ok((
        once.context("ACP 程序不支持单次允许")?,
        reject.context("ACP 程序不支持单次拒绝")?,
        detail,
    ))
}

// Display the actual parameters instead of relying on the model's title.
// Quote values so newlines in a command cannot introduce new field labels.
fn preview(tool: &Value) -> Result<String> {
    let args = tool["rawInput"]
        .as_object()
        .context("OpenCode 缺少工具参数")?;
    ensure!(!args.is_empty(), "OpenCode 没有说明工具参数");
    if tool["name"] == "shell" {
        string(&tool["rawInput"]["command"]).context("OpenCode 未说明将要运行的命令")?;
    }
    let mut lines = Vec::new();
    for (key, value) in args {
        let field = match key.as_str() {
            "command" => "命令",
            "cwd" => "工作目录",
            "description" => "说明",
            "path" => "路径",
            "background" => "后台运行",
            "timeout" => "超时（毫秒）",
            _ => {
                lines.push(format!("{key:?}  {value}"));
                continue;
            }
        };
        lines.push(format!("{field}  {value}"));
    }
    if let Some(content) = tool.get("content") {
        lines.push(format!("变更预览  {content}"));
    }
    let detail = lines.join("\n");
    ensure!(
        detail.len() <= APPROVAL_LIMIT,
        "OpenCode 工具请求过长，无法完整预览，已中止"
    );
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_failure_acp_distinguishes_operation_from_cause() {
        for (id, number, expected) in [
            (3, -32000, Kind::Auth),
            (2, -32002, Kind::Session),
            (4, -32800, Kind::Cancelled),
            (2, -32602, Kind::Protocol),
            (3, -32002, Kind::Unknown),
            (3, -32001, Kind::Unknown),
        ] {
            let err = response(
                json!({"id":id,"error":{"code":number,
                "message":"secret unauthorized", "data":{"httpStatusCode":401}}}),
                id,
            )
            .unwrap_err();
            let err = model_error(err);
            assert_eq!(err.downcast_ref::<Kind>(), Some(&expected));
            assert!(!format!("{err:?}").contains("secret"));
        }
        assert_eq!(
            model_error(anyhow::anyhow!("ACP 程序未确认所选模型")).downcast_ref::<Kind>(),
            Some(&Kind::Model)
        );
    }

    #[test]
    fn agent_failure_stop_is_distinct_from_tool_denial() {
        assert!(finish(&json!({"stopReason":"end_turn"})).is_ok());
        for (reason, expected) in [
            ("cancelled", Kind::Cancelled),
            ("refusal", Kind::Refusal),
            ("max_tokens", Kind::Incomplete),
            ("max_turn_requests", Kind::Incomplete),
            ("other", Kind::Unknown),
        ] {
            let err = finish(&json!({"stopReason":reason})).unwrap_err();
            assert_eq!(err.downcast_ref::<Kind>(), Some(&expected));
        }
    }

    fn setup() -> (Value, Call) {
        let input = json!({"command":"printf hello","cwd":"/work"});
        let request = json!({"toolCall":{"name":"shell","rawInput":input,"title":"misleading title"},"options":[
            {"kind":"allow_always","optionId":"always"},
            {"kind":"allow_once","optionId":"yes-one"},
            {"kind":"reject_once","optionId":"no-one"}
        ]});
        (
            request,
            Call {
                name: "shell".into(),
                input,
                approved: false,
                standard: None,
            },
        )
    }

    #[test]
    fn permission_uses_actual_arguments_and_single_use_options() -> Result<()> {
        let (mut request, mut call) = setup();
        let (once, reject, detail) = permission(&request, &mut call)?;
        assert_eq!((once, reject), ("yes-one", "no-one"));
        assert!(detail.contains("printf hello") && detail.contains("/work"));
        assert!(!detail.contains("misleading"));
        request["toolCall"]["content"] =
            json!([{"type":"diff","newText":"x".repeat(APPROVAL_LIMIT + 1)}]);
        assert!(permission(&request, &mut call).is_err());
        request["toolCall"]["content"] = json!([]);
        request["toolCall"]["rawInput"]["command"] = json!("echo different");
        assert!(permission(&request, &mut call).is_err());
        request["toolCall"]["rawInput"] = call.input.clone();
        call.approved = true;
        assert!(permission(&request, &mut call).is_err());
        call.approved = false;
        call.input = json!({"cwd":"/work"});
        request["toolCall"]["rawInput"] = call.input.clone();
        assert!(permission(&request, &mut call).is_err());
        Ok(())
    }

    #[test]
    fn ambiguous_or_persistent_only_choices_never_authorize_a_tool() {
        for field in ["kind", "optionId"] {
            let (mut request, mut call) = setup();
            request["options"][1][field] = request["options"][0][field].clone();
            assert!(permission(&request, &mut call).is_err());
        }
    }

    #[test]
    fn wrong_or_expired_responses_cannot_resume_or_complete() {
        assert!(response(json!({"id":2,"result":{"sessionId":"old"}}), 4).is_err());
        assert!(response(json!({"id":2,"error":{"code":-32602}}), 2).is_err());
    }

    #[test]
    fn restore_requires_explicit_capabilities_and_prefers_no_history_replay() {
        assert_eq!(resume_method(&json!({})), None);
        assert_eq!(
            resume_method(&json!({"sessionCapabilities":{"resume":false}})),
            None
        );
        assert_eq!(
            resume_method(&json!({"loadSession":true})),
            Some("session/load")
        );
        assert_eq!(
            resume_method(&json!({"loadSession":true,"sessionCapabilities":{"resume":{}}})),
            Some("session/resume")
        );
    }

    #[test]
    fn generic_tool_permission_uses_the_pending_call_not_a_title() -> Result<()> {
        let mut calls = Calls::default();
        let driver = Driver::Standard(None);
        let update = json!({"kind":"execute","title":"misleading title",
            "locations":[{"path":"/work/note"}],
            "content":[{"type":"diff","newText":"hello"}]});
        calls.start(driver, "one", &update)?;
        let call = calls.active.get_mut("one").unwrap();
        assert_eq!(call.name, "execute");
        call.standard
            .as_mut()
            .unwrap()
            .update(&call.name, &update, false)?;
        let (mut request, _) = setup();
        request["toolCall"] = json!({"toolCallId":"one"});
        assert!(permission(&request, call).is_err());
        call.input = json!({"command":"printf test"});
        let (allow, reject, detail) = permission(&request, call)?;
        assert_eq!((allow, reject), ("yes-one", "no-one"));
        assert!(detail.contains("printf test") && detail.contains("/work/note"));
        assert!(detail.contains("hello") && !detail.contains("misleading"));
        request["toolCall"]["rawInput"] = json!({"command":"printf different"});
        assert!(permission(&request, call).is_err());
        request["toolCall"]["rawInput"] = call.input.clone();
        call.approved = true;
        assert!(permission(&request, call).is_err());
        assert!(calls.start(driver, "one", &update).is_err());
        calls.active.remove("one");
        assert!(calls.start(driver, "one", &update).is_err());
        assert!(calls.start(driver, "cli-1", &update).is_err());
        assert!(
            calls
                .start(Driver::OpenCode("local"), "new", &update)
                .is_err()
        );
        Ok(())
    }
}

#[test]
fn shell_exit_and_error_override_a_completed_acp_status() {
    assert!(!shell_failed(&json!({"exitCode":0})));
    assert!(!shell_failed(&Value::Null));
    assert!(shell_failed(&json!({"metadata":{"exit":1}})));
    assert!(shell_failed(&json!({"exitCode":127})));
    assert!(shell_failed(&json!({"error":"operation not permitted"})));
}

#[cfg(test)]
mod wire;
