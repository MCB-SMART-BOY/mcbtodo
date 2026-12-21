//! OpenCode ACP over stdio. One process serves one prompt. Only OpenCode
//! owns the remote transcript. Never replay a prompt when resume fails.
use super::native::{APPROVAL_LIMIT, Bridge};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn run(
    io: &mut Bridge<'_>,
    session: Option<&str>,
    prompt: &str,
    model: &str,
) -> Result<()> {
    let hello = request(
        io,
        1,
        "initialize",
        json!({
            "protocolVersion":1, "clientCapabilities":{},
            "clientInfo":{"name":"mcbtodo","version":env!("CARGO_PKG_VERSION")}
        }),
    )?;
    // The host installs OpenCode 2's "permissions" rules before spawning.
    // v1 has a different configuration dialect and can silently skip them.
    let info = &hello["agentInfo"];
    ensure!(
        hello["protocolVersion"] == 1
            && info["name"] == "OpenCode"
            && info["version"]
                .as_str()
                .is_some_and(|v| v.starts_with("2.")),
        "需要支持逐次审批的 OpenCode 2 和 ACP 1"
    );
    let mut params = json!({"cwd":io.cwd(),"mcpServers":[],"additionalDirectories":[]});
    let method = if let Some(id) = session {
        params["sessionId"] = json!(id);
        let caps = &hello["agentCapabilities"];
        if caps["sessionCapabilities"]["resume"].is_object() {
            "session/resume"
        } else {
            ensure!(caps["loadSession"] == true, "OpenCode 无法恢复此会话");
            "session/load"
        }
    } else {
        "session/new"
    };
    let opened = request(io, 2, method, params)?;
    let id = match session {
        Some(id) => {
            ensure!(
                opened.get("sessionId").is_none_or(|s| s == id),
                "OpenCode 恢复了另一条会话"
            );
            id
        }
        None => string(&opened["sessionId"])?,
    };
    io.session(id)?;
    let route = format!("local/{model}");
    let options = request(
        io,
        3,
        "session/set_config_option",
        json!({
            "sessionId":id, "configId":"model", "value":route
        }),
    )?;
    ensure!(
        options["configOptions"]
            .as_array()
            .is_some_and(|options| options
                .iter()
                .any(|o| o["id"] == "model" && o["currentValue"] == route)),
        "OpenCode 未确认所选模型"
    );
    io.confirmed_model(model)?;
    io.send(
        json!({"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{
            "sessionId":id,"prompt":[{"type":"text","text":prompt}]
        }}),
    )?;
    let result = stream(io, id);
    if result.is_err() {
        let _ =
            io.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}}));
    }
    result
}

fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("OpenCode 事件缺少必要信息")
}

fn response(mut frame: Value, id: u64) -> Result<Value> {
    ensure!(frame["id"] == id, "OpenCode 应答与请求不匹配");
    if let Some(error) = frame.get("error") {
        if error["code"] == -32000 {
            bail!("OpenCode 未登录，请在所选配置中完成授权");
        }
        match id {
            2 => bail!("OpenCode 无法打开该会话，请检查配置目录，或新建对话"),
            3 => bail!("OpenCode 未找到所选模型，请检查提供方及模型名称"),
            _ => bail!("OpenCode 请求失败，请检查模型、登录和连接"),
        }
    }
    ensure!(frame["result"].is_object(), "OpenCode 没有返回有效结果");
    Ok(frame["result"].take())
}

fn request(io: &mut Bridge<'_>, id: u64, method: &str, params: Value) -> Result<Value> {
    io.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
    loop {
        let frame = io.recv()?;
        ensure!(frame["jsonrpc"] == "2.0", "OpenCode RPC 格式无效");
        if frame.get("method").is_none() {
            return response(frame, id);
        }
        // session/load can replay every historic chunk and tool. None belong
        // to this turn. Never answer an unsolicited request during startup.
        ensure!(
            frame.get("id").is_none(),
            "OpenCode 在发送前请求操作，已中止"
        );
    }
}

struct Call {
    name: String,
    input: Value,
    approved: bool,
}

fn stream(io: &mut Bridge<'_>, session: &str) -> Result<()> {
    let mut calls = BTreeMap::new();
    let mut requests = BTreeSet::new();
    loop {
        let frame = io.recv()?;
        ensure!(frame["jsonrpc"] == "2.0", "OpenCode RPC 格式无效");
        let Some(method) = frame.get("method") else {
            let result = response(frame, 4)?;
            ensure!(!io.denied(), "已拒绝 OpenCode 工具，未采纳本轮建议");
            ensure!(calls.is_empty(), "OpenCode 仍有工具未结束");
            return match result["stopReason"].as_str() {
                Some("end_turn") => Ok(()),
                Some("cancelled") => bail!("OpenCode 已中止"),
                _ => bail!("OpenCode 未完整结束本轮，没有生成草稿"),
            };
        };
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            ensure!(!io.denied(), "本轮已经拒绝工具，不再请求审批");
            ensure!(
                method == "session/request_permission"
                    && p["sessionId"] == session
                    && (id.is_i64() || id.is_string())
                    && requests.insert(id.to_string()),
                "OpenCode 审批请求不属于本轮或重复"
            );
            let asked = &p["toolCall"];
            let call = calls
                .get_mut(string(&asked["toolCallId"])?)
                .context("OpenCode 请求了未知工具")?;
            let (once, reject, detail) = permission(p, call)?;
            let allowed = io.approve(string(&asked["toolCallId"])?, &call.name, &detail)?;
            call.approved = allowed;
            io.send(json!({"jsonrpc":"2.0","id":id,"result":{
                "outcome":{"outcome":"selected","optionId":if allowed { once } else { reject }}
            }}))?;
            continue;
        }
        if method != "session/update" || p["sessionId"] != session {
            continue;
        }
        let u = &p["update"];
        ensure!(
            u["_meta"].get("opencode/child-session").is_none(),
            "OpenCode 子会话未获得授权"
        );
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                io.delta(
                    u["content"]["text"]
                        .as_str()
                        .context("OpenCode 返回无效文本")?,
                )?;
            }
            Some("tool_call" | "tool_call_update") => tool(io, &mut calls, u)?,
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

fn tool(io: &mut Bridge<'_>, calls: &mut BTreeMap<String, Call>, u: &Value) -> Result<()> {
    let id = string(&u["toolCallId"])?;
    if u["sessionUpdate"] == "tool_call" {
        ensure!(
            calls.len() < 64 && !calls.contains_key(id),
            "OpenCode 工具重复启动或超过上限"
        );
        ensure!(
            !id.starts_with("cli-") && !string(&u["name"])?.starts_with("mcbtodo · "),
            "OpenCode 不能代替本机出具回执"
        );
        calls.insert(
            id.into(),
            Call {
                name: string(&u["name"])?.into(),
                input: Value::Null,
                approved: false,
            },
        );
    }
    let call = calls.get_mut(id).context("OpenCode 未说明工具来源")?;
    ensure!(
        u.get("name").is_none_or(|name| name == &call.name),
        "OpenCode 更改了正在运行的工具"
    );
    if let Some(input) = u.get("rawInput") {
        ensure!(
            !call.approved || *input == call.input,
            "OpenCode 更改了已审批的参数"
        );
        call.input = input.clone();
    }
    let status = match u["status"].as_str() {
        Some("pending" | "in_progress") | None => "running",
        Some("completed") => {
            ensure!(
                call.approved,
                "OpenCode 未经逐次审批即报告工具成功，请检查权限配置"
            );
            "completed"
        }
        Some("failed") => "failed",
        _ => bail!("OpenCode 工具状态未知"),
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
        calls.remove(id);
    }
    Ok(())
}

// The request's numeric ID can coincide with a client RPC ID. Use the method,
// session, active tool and exact arguments before selecting any option.
fn permission<'a>(p: &'a Value, call: &Call) -> Result<(&'a str, &'a str, String)> {
    let tool = &p["toolCall"];
    ensure!(
        tool["name"] == call.name
            && tool["rawInput"].is_object()
            && tool["rawInput"] == call.input
            && !call.approved,
        "OpenCode 的审批对象或参数与当前工具不符"
    );
    let options = p["options"].as_array().context("OpenCode 缺少审批选项")?;
    let mut ids = BTreeSet::new();
    let mut once = None;
    let mut reject = None;
    for option in options {
        let id = string(&option["optionId"])?;
        ensure!(ids.insert(id), "OpenCode 审批选项重复");
        match option["kind"].as_str() {
            Some("allow_once") => ensure!(once.replace(id).is_none(), "OpenCode 单次允许选项重复"),
            Some("reject_once") => {
                ensure!(reject.replace(id).is_none(), "OpenCode 单次拒绝选项重复")
            }
            _ => {}
        }
    }
    Ok((
        once.context("OpenCode 不支持单次允许")?,
        reject.context("OpenCode 不支持单次拒绝")?,
        preview(tool)?,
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
            },
        )
    }

    #[test]
    fn permission_uses_actual_arguments_and_single_use_options() -> Result<()> {
        let (mut request, mut call) = setup();
        let (once, reject, detail) = permission(&request, &call)?;
        assert_eq!((once, reject), ("yes-one", "no-one"));
        assert!(detail.contains("printf hello") && detail.contains("/work"));
        assert!(!detail.contains("misleading"));
        request["toolCall"]["content"] =
            json!([{"type":"diff","newText":"x".repeat(APPROVAL_LIMIT + 1)}]);
        assert!(permission(&request, &call).is_err());
        request["toolCall"]["content"] = json!([]);
        request["toolCall"]["rawInput"]["command"] = json!("echo different");
        assert!(permission(&request, &call).is_err());
        request["toolCall"]["rawInput"] = call.input.clone();
        call.approved = true;
        assert!(permission(&request, &call).is_err());
        call.approved = false;
        call.input = json!({"cwd":"/work"});
        request["toolCall"]["rawInput"] = call.input.clone();
        assert!(permission(&request, &call).is_err());
        Ok(())
    }

    #[test]
    fn ambiguous_or_persistent_only_choices_never_authorize_a_tool() {
        for field in ["kind", "optionId"] {
            let (mut request, call) = setup();
            request["options"][1][field] = request["options"][0][field].clone();
            assert!(permission(&request, &call).is_err());
        }
    }

    #[test]
    fn wrong_or_expired_responses_cannot_resume_or_complete() {
        assert!(response(json!({"id":2,"result":{"sessionId":"old"}}), 4).is_err());
        assert!(response(json!({"id":2,"error":{"code":-32602}}), 2).is_err());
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
