use super::{Failure, PiReply, PiRpc, PiUsage, check_response};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

struct Turn<'a, T> {
    io: &'a mut T,
    accepted: bool,
    id: &'a str,
}

impl<T: PiRpc> Turn<'_, T> {
    fn next(&mut self) -> Result<Value> {
        loop {
            let event = self.io.recv()?;
            ensure!(
                event["parentToolCallId"].is_null(),
                Failure("protocol", "Pi 不允许嵌套工具调用")
            );
            // Pi session events are untagged. The only id-bearing stream
            // exception is bash_execution_update, which is forbidden here.
            ensure!(
                event["type"] == "response" || event.get("id").is_none(),
                Failure("protocol", "Pi 会话事件含意外请求标识")
            );
            match event["type"].as_str() {
                Some("response") => {
                    ensure!(!self.accepted, Failure("protocol", "Pi 重复确认提问"));
                    accepted(&event, self.id)?;
                    self.accepted = true;
                }
                Some("queue_update") if empty(&event["steering"]) && empty(&event["followUp"]) => {
                    continue;
                }
                Some("agent_settled") if event["aborted"] == true => {
                    bail!(Failure("cancelled", "Pi 已取消"))
                }
                Some("extension_ui_request") => bail!(Failure("protocol", "Pi 请求了未授权的交互")),
                _ => return Ok(event),
            }
        }
    }

    fn expect(&mut self, kind: &str) -> Result<Value> {
        let event = self.next()?;
        ensure!(
            event["type"] == kind,
            Failure("protocol", "Pi 事件顺序异常或请求了未授权操作")
        );
        Ok(event)
    }
}

fn empty(value: &Value) -> bool {
    value.as_array().is_some_and(Vec::is_empty)
}

pub(super) fn run(
    io: &mut impl PiRpc,
    prompt: &str,
    model: &str,
    id: &str,
) -> Result<(PiReply, u64)> {
    io.send(&json!({"id":id,"type":"prompt","message":prompt}), true)?;
    let mut turn = Turn {
        io,
        accepted: false,
        id,
    };
    turn.expect("agent_start")?;
    turn.expect("turn_start")?;
    let mut start = turn.expect("message_start")?;
    let system = if start["message"]["role"] == "system" {
        check_context(&start["message"])?;
        ensure!(
            turn.expect("message_end")?["message"] == start["message"],
            Failure("protocol", "Pi 系统消息不一致")
        );
        let system = start["message"].take();
        start = turn.expect("message_start")?;
        Some(system)
    } else {
        None
    };
    let content = &start["message"]["content"];
    let matches_prompt = content == prompt
        || matches!(content.as_array().map(Vec::as_slice), Some([block]) if block["type"]=="text" && block["text"]==prompt);
    ensure!(
        matches_prompt
            && start["message"]["role"] == "user"
            && turn.expect("message_end")?["message"] == start["message"],
        Failure("protocol", "Pi 提问消息不一致")
    );
    let assistant = turn.expect("message_start")?;
    ensure!(
        assistant["message"]["role"] == "assistant",
        Failure("protocol", "Pi 未开始回答")
    );
    for (field, expected) in [
        ("model", model),
        ("provider", "mcbtodo"),
        ("api", "openai-completions"),
    ] {
        ensure!(
            assistant["message"]
                .get(field)
                .is_none_or(|v| v == expected),
            Failure("model", "Pi 开始回答时模型已改变")
        );
    }
    check_blocks(&assistant["message"])?;
    let message = loop {
        let mut event = turn.next()?;
        match event["type"].as_str() {
            Some("message_update") => {
                let update = &event["assistantMessageEvent"];
                match update["type"].as_str() {
                    Some("text_delta") => turn.io.delta(
                        update["delta"]
                            .as_str()
                            .context(Failure("protocol", "Pi 文本增量无效"))?,
                    )?,
                    Some(
                        "text_start" | "text_end" | "thinking_start" | "thinking_delta"
                        | "thinking_end",
                    ) => (),
                    _ => bail!(Failure("protocol", "Pi 返回了不支持的增量或工具调用")),
                }
            }
            Some("message_end") => break event["message"].take(),
            _ => bail!(Failure("protocol", "Pi 回答中断或请求了未授权操作")),
        }
    };
    let reply = finish(&message, model)?;
    let end = turn.expect("turn_end")?;
    ensure!(
        empty(&end["toolResults"]) && end["message"] == message,
        Failure("protocol", "Pi 轮次结果不一致或包含工具")
    );
    let run = turn.expect("agent_end")?;
    ensure!(
        run["willRetry"] == false,
        Failure("protocol", "Pi 试图重试")
    );
    let messages = run["messages"]
        .as_array()
        .context(Failure("protocol", "Pi 运行结果缺失"))?;
    let added = messages.len() as u64;
    let messages = match (system.as_ref(), messages.as_slice()) {
        (Some(expected), [actual, rest @ ..]) if actual == expected => rest,
        (None, rest) => rest,
        _ => bail!(Failure("protocol", "Pi 系统上下文不一致")),
    };
    ensure!(
        messages.len() == 2 && messages[0] == start["message"] && messages[1] == message,
        Failure("protocol", "Pi 运行结果不一致")
    );
    ensure!(
        turn.expect("agent_settled")?["aborted"] == false,
        Failure("protocol", "Pi 未正常结束")
    );
    if !turn.accepted {
        accepted(&turn.io.recv()?, id)?;
    }
    Ok((reply, added))
}

fn check_context(message: &Value) -> Result<()> {
    ensure!(
        message["toolsAdded"].is_null() || empty(&message["toolsAdded"]),
        Failure("protocol", "Pi 不允许增加工具")
    );
    Ok(())
}

fn check_blocks(message: &Value) -> Result<&[Value]> {
    let blocks = message["content"]
        .as_array()
        .context(Failure("protocol", "Pi 回答格式无效"))?;
    ensure!(
        blocks
            .iter()
            .all(|v| matches!(v["type"].as_str(), Some("text" | "thinking"))),
        Failure("protocol", "Pi 回答包含工具或非文本内容")
    );
    Ok(blocks)
}

fn finish(message: &Value, model: &str) -> Result<PiReply> {
    ensure!(
        message["role"] == "assistant",
        Failure("protocol", "Pi 回答角色无效")
    );
    match message["stopReason"].as_str() {
        Some("stop") => (),
        Some("aborted") => bail!(Failure("cancelled", "Pi 已取消")),
        Some("length") => bail!(Failure("incomplete", "Pi 回答被截断")),
        Some("error") => bail!(Failure("unknown", "Pi 未正常完成回答")),
        Some("deferred" | "pending") => bail!(Failure("incomplete", "Pi 回答尚未完成")),
        _ => bail!(Failure("protocol", "Pi 回答终态无效或请求了工具")),
    }
    ensure!(
        message["model"] == model
            && message["provider"] == "mcbtodo"
            && message["api"] == "openai-completions"
            && message["errorMessage"].is_null(),
        Failure("protocol", "Pi 回答来源或状态异常")
    );
    let mut text = String::new();
    for block in check_blocks(message)? {
        if block["type"] == "text" {
            text.push_str(
                block["text"]
                    .as_str()
                    .context(Failure("protocol", "Pi 回答文本无效"))?,
            );
        }
    }
    ensure!(
        !text.trim().is_empty(),
        Failure("incomplete", "Pi 未返回文字")
    );
    let count = |key: &str| {
        message["usage"][key]
            .as_u64()
            .context(Failure("protocol", "Pi 用量无效"))
    };
    Ok(PiReply {
        text,
        model: model.into(),
        usage: PiUsage {
            input: count("input")?,
            output: count("output")?,
            cache_read: count("cacheRead")?,
            cache_write: count("cacheWrite")?,
            total_tokens: count("totalTokens")?,
        },
    })
}

fn accepted(response: &Value, id: &str) -> Result<()> {
    check_response(response, &json!(id), &json!("prompt"))?;
    ensure!(
        response["data"]["disposition"] == "started",
        Failure("protocol", "Pi 未启动本次提问")
    );
    Ok(())
}
