//! A minimal, offline ACP 1 agent for mcbtodo's one-prompt connections.
//! Use protocol = "acp" and tools = true in shell-agents.toml. Try /ask hello,
//! /ask ask-tool, /ask slow (then /stop), and /ask --focus 明天截止.
//! Only empty session markers live in the private HOME. No prompts are saved.
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use mcbtodo_domain::Id;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
    path::Path,
    time::Duration,
};

const RUNTIME: &str = "$runtime|openai|mcb-test(openai)";

fn read(input: &mut impl BufRead) -> Result<Value> {
    let mut line = String::new();
    input.take(256 * 1024).read_line(&mut line)?;
    ensure!(line.ends_with('\n'), "missing or oversized ACP frame");
    let frame: Value = serde_json::from_str(&line)?;
    ensure!(frame["jsonrpc"] == "2.0");
    Ok(frame)
}

fn send(out: &mut impl Write, frame: Value) -> Result<()> {
    writeln!(out, "{frame}")?;
    Ok(out.flush()?)
}

fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn options(model: &str) -> Value {
    json!({"configOptions":[{
        "id":"model","name":"Model","type":"select","category":"model","currentValue":model,
        "options":[{"value":"echo","name":"Echo"},{"value":RUNTIME,"name":"Runtime example"}]
    }]})
}

fn open(home: &Path, request: &Value) -> Result<(String, bool)> {
    let restored = request["method"] == "session/resume";
    let key = if restored {
        let id = request["params"]["sessionId"]
            .as_str()
            .context("sessionId")?;
        id.strip_prefix("demo:")
            .context("unknown session")?
            .parse::<Id>()?
    } else {
        ensure!(request["method"] == "session/new");
        Id::new_v4()
    };
    let marker = home.join(format!(".acp-echo-{key}"));
    if restored {
        ensure!(marker.is_file(), "unknown session");
    } else {
        File::create_new(marker)?;
    }
    Ok((format!("demo:{key}"), restored))
}

fn update(session: &str, event: Value) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":event}})
}

fn text(session: &str, message: &str) -> Value {
    update(
        session,
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":message}}),
    )
}

// This example's only tool returns a constant. It never executes a command.
fn ask_tool(input: &mut impl BufRead, out: &mut impl Write, session: &str) -> Result<bool> {
    send(
        out,
        update(
            session,
            json!({
                "sessionUpdate":"tool_call","toolCallId":"t1","title":"Echo","name":"echo","kind":"other",
                "status":"pending","rawInput":{"text":"mcb-probe"}
            }),
        ),
    )?;
    send(
        out,
        json!({"jsonrpc":"2.0","id":"permission","method":"session/request_permission",
            "params":{"sessionId":session,"toolCall":{"toolCallId":"t1"},"options":[
                {"optionId":"yes","kind":"allow_once","name":"Allow once"},
                {"optionId":"no","kind":"reject_once","name":"Reject once"}
            ]}
        }),
    )?;
    let response = read(input)?;
    let answer = &response["result"]["outcome"];
    let allowed = response["id"] == "permission"
        && answer["outcome"] == "selected"
        && answer["optionId"] == "yes";
    send(
        out,
        update(
            session,
            json!({
                "sessionUpdate":"tool_call_update","toolCallId":"t1",
                "status":if allowed {"completed"} else {"failed"},
                "content":[{"type":"content","content":{"type":"text","text":if allowed {"mcb-probe"} else {"Denied"}}}]
            }),
        ),
    )?;
    // Keep the terminal status visible through one UI refresh before EOF.
    std::thread::sleep(Duration::from_millis(120));
    Ok(allowed)
}

fn draft(prompt: &str) -> Option<String> {
    let payload: Value = serde_json::from_str(prompt.lines().last()?).ok()?;
    if !payload["focus"].is_object()
        || !matches!(payload["prompt"].as_str()?, "明天截止" | "tomorrow")
    {
        return None;
    }
    let date = payload["date"]
        .as_str()?
        .parse::<NaiveDate>()
        .ok()?
        .succ_opt()?;
    Some(json!({"message":"建议明天截止","edits":[{"action":"due","date":date}]}).to_string())
}

fn run(home: &Path, mut input: impl BufRead, mut out: impl Write) -> Result<()> {
    let init = read(&mut input)?;
    ensure!(init["method"] == "initialize" && init["params"]["protocolVersion"] == 1);
    send(
        &mut out,
        reply(
            &init["id"],
            json!({
                "protocolVersion":1, "agentInfo":{"name":"demo-echo","version":"1"},
                "agentCapabilities":{"sessionCapabilities":{"resume":{}}}
            }),
        ),
    )?;
    let start = read(&mut input)?;
    let (session, resumed) = open(home, &start)?;
    let mut state = options("echo");
    if !resumed {
        state["sessionId"] = json!(session);
    }
    send(&mut out, reply(&start["id"], state))?;
    let mut request = read(&mut input)?;
    if request["method"] == "session/set_config_option" {
        let p = &request["params"];
        ensure!(p["sessionId"] == session && p["configId"] == "model" && p["value"] == RUNTIME);
        send(&mut out, reply(&request["id"], options(RUNTIME)))?;
        request = read(&mut input)?;
    }
    ensure!(request["method"] == "session/prompt" && request["params"]["sessionId"] == session);
    let prompt = request["params"]["prompt"][0]["text"]
        .as_str()
        .context("text")?;
    let mut stop = "end_turn";
    match prompt {
        "ask-tool" => {
            if ask_tool(&mut input, &mut out, &session)? {
                send(&mut out, text(&session, "本次工具执行成功。mcb-probe"))?;
            } else {
                stop = "cancelled";
            }
        }
        "slow" => {
            send(&mut out, text(&session, "正在核对"))?;
            let cancel = read(&mut input)?;
            ensure!(
                cancel["method"] == "session/cancel" && cancel["params"]["sessionId"] == session
            );
            stop = "cancelled";
        }
        _ => {
            if let Some(plan) = draft(prompt) {
                send(&mut out, text(&session, &plan))?;
            } else {
                let prefix = if resumed {
                    "已恢复历史 · "
                } else {
                    "新会话 · "
                };
                send(&mut out, text(&session, prefix))?;
                std::thread::sleep(Duration::from_millis(120));
                send(&mut out, text(&session, prompt))?;
            }
        }
    }
    send(&mut out, reply(&request["id"], json!({"stopReason":stop})))
}

fn main() -> Result<()> {
    let home = std::env::var_os("HOME").context("private HOME required")?;
    run(Path::new(&home), io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_requires_the_original_private_home() -> Result<()> {
        let home = tempfile::tempdir()?;
        let (id, restored) = open(home.path(), &json!({"method":"session/new"}))?;
        assert!(!restored);
        let resume = json!({"method":"session/resume","params":{"sessionId":id}});
        assert_eq!(open(home.path(), &resume)?, (id, true));
        assert!(open(tempfile::tempdir()?.path(), &resume).is_err());
        Ok(())
    }

    #[test]
    fn permissions_are_one_shot_and_correlated() -> Result<()> {
        for (id, choice, allowed) in [
            ("permission", "yes", true),
            ("stale", "yes", false),
            ("permission", "no", false),
        ] {
            let frame = format!(
                "{}\n",
                reply(
                    &json!(id),
                    json!({"outcome":{"outcome":"selected","optionId":choice}})
                )
            );
            let mut out = Vec::new();
            assert_eq!(ask_tool(&mut frame.as_bytes(), &mut out, "demo")?, allowed);
            let mut lines = out.as_slice();
            assert_eq!(read(&mut lines)?["params"]["update"]["status"], "pending");
            assert_eq!(read(&mut lines)?["method"], "session/request_permission");
            assert_eq!(
                read(&mut lines)?["params"]["update"]["status"] == "completed",
                allowed
            );
        }
        Ok(())
    }
}
