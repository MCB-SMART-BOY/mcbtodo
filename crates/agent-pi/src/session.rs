//! Pi v1.12.0 core/slash-commands.ts and modes/interactive/interactive-mode.ts
//! (onSubmit, handleSessionCommand) use the same AgentSession.getSessionStats()
//! as RPC get_session_stats. Built-ins are absent from RPC get_commands.

use super::{Failure, PiReply, PiRpc, PiUsage, check_response};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub struct PiReadOnlyCommand {
    /// Complete spelling for the editor, including the slash.
    pub name: &'static str,
    pub help: &'static str,
    pub argument_hint: Option<&'static str>,
}

const SESSION: PiReadOnlyCommand = PiReadOnlyCommand {
    name: "/session",
    help: "查看当前 Pi 会话的消息、用量和上下文统计",
    argument_hint: None,
};

pub fn read_only_commands() -> &'static [PiReadOnlyCommand] {
    &[SESSION]
}

pub fn is_read_only_command(input: &str) -> bool {
    input.trim() == SESSION.name
}

pub(super) fn stats(
    io: &mut impl PiRpc,
    model: &str,
    id: &str,
    binding: Option<&super::live::Binding>,
) -> Result<PiReply> {
    let query = json!({"type":"get_session_stats","id":id});
    io.send(&query, true)?;
    let record = io.recv()?;
    check_response(&record, &query["id"], &query["type"])?;
    let data = &record["data"];
    ensure!(
        data["sessionFile"].is_null(),
        Failure("session", "Pi 统计来自持久化会话")
    );
    let scope = if let Some(binding) = binding {
        ensure!(
            data["sessionId"] == binding.id
                && data["totalMessages"] == binding.messages
                && data["userMessages"] == binding.turns
                && data["assistantMessages"] == binding.turns,
            Failure("session", "Pi 统计与当前会话不一致")
        );
        "统计包含当前 Pi 进程中已完成的轮次，本次查询未调用模型。"
    } else {
        "每次请求都新建会话，本次查询未调用模型，统计不含此前对话。"
    };
    let text = summary(data, scope)?;
    Ok(PiReply {
        text,
        model: model.to_owned(),
        // Session totals belong only in the summary. This query does no inference.
        usage: PiUsage {
            input: 0,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            total_tokens: 0,
        },
    })
}

const INVALID: Failure = Failure("protocol", "Pi 会话统计无效");

fn count(value: &Value) -> Result<u64> {
    value.as_u64().context(INVALID)
}

// Only project numbers. Never format session names, IDs, paths or arbitrary fields.
fn summary(data: &Value, scope: &str) -> Result<String> {
    let total = count(&data["totalMessages"])?;
    let users = count(&data["userMessages"])?;
    let replies = count(&data["assistantMessages"])?;
    let calls = count(&data["toolCalls"])?;
    let results = count(&data["toolResults"])?;
    ensure!(
        calls == 0 && results == 0,
        Failure("session", "Pi 统计包含未授权工具活动")
    );
    let tokens = &data["tokens"];
    let cached = count(&tokens["cacheRead"])?;
    let written = count(&tokens["cacheWrite"])?;
    let input = count(&tokens["input"])?
        .checked_add(cached)
        .and_then(|v| v.checked_add(written))
        .context(INVALID)?;
    let output = count(&tokens["output"])?;
    let sum = count(&tokens["total"])?;
    ensure!(input.checked_add(output) == Some(sum), INVALID);
    let cost = data["cost"]
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .context(INVALID)?;
    let mut text = format!(
        "Pi 临时会话\n{scope}\n消息共 {total} 条，用户 {users} 条，助手 {replies} 条，工具调用 {calls} 次，工具结果 {results} 条。\nToken 共 {sum}，输入 {input}（含缓存读取 {cached}、写入 {written}），输出 {output}。"
    );
    if cost > 0.0 {
        text.push_str(&format!("\nPi 估算费用为 {cost:.3} 美元。"));
    }
    if let Some(context) = data.get("contextUsage") {
        let window = count(&context["contextWindow"])?;
        ensure!(window > 0, INVALID);
        let used = context.get("tokens").context(INVALID)?;
        if used.is_null() {
            text.push_str(&format!("\n上下文窗口为 {window} token，当前用量未知。"));
        } else {
            text.push_str(&format!(
                "\n上下文估计已用 {} / {window} token。",
                count(used)?
            ));
        }
    }
    Ok(text)
}
