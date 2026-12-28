//! Native protocol peers for machines without Codex or OpenCode. These run
//! inside the launched process, not inside the SDK, with real stdio pipes.
use super::fixture::{self, ANSWER, MARKER, WORK};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
};

fn receive() -> Result<Value> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

fn send(frame: Value) -> Result<()> {
    // The launcher connects this descriptor to the SDK's stdout pipe.
    writeln!(io::stderr(), "{frame}")?;
    Ok(())
}

fn answer(prompt: &Value) -> Result<&'static str> {
    let text = prompt.as_str().unwrap();
    ensure!(fs::read_to_string("AGENTS.md")?.contains(MARKER));
    ensure!(!text.contains(MARKER));
    Ok(if text.contains(WORK) {
        "received-work"
    } else {
        ANSWER
    })
}

fn codex() -> Result<()> {
    let hello = receive()?;
    ensure!(hello["method"] == "initialize");
    send(json!({"id":hello["id"],"result":{}}))?;
    ensure!(receive()?["method"] == "initialized");
    let open = receive()?;
    let cwd = env::current_dir()?;
    let session = "codex-project";
    // Project mode must not silently add approval, model or sandbox overrides.
    match open["method"].as_str() {
        Some("thread/start") => ensure!(open["params"] == json!({"cwd":cwd,"ephemeral":false})),
        Some("thread/resume") => {
            ensure!(open["params"] == json!({"cwd":cwd,"threadId":session,"excludeTurns":true}))
        }
        _ => anyhow::bail!("expected a project thread"),
    }
    send(json!({"id":open["id"],"result":{"cwd":cwd,"thread":{"id":session,"ephemeral":false}}}))?;
    let ask = receive()?;
    ensure!(ask["method"] == "turn/start" && ask["params"]["threadId"] == session);
    let text = answer(&ask["params"]["input"][0]["text"])?;
    send(json!({"id":ask["id"],"result":{"turn":{"id":"turn","status":"inProgress"}}}))?;
    send(
        json!({"method":"item/completed","params":{"threadId":session,"turnId":"turn",
        "item":{"id":"message","type":"agentMessage","text":text}}}),
    )?;
    send(
        json!({"method":"turn/completed","params":{"threadId":session,
        "turn":{"id":"turn","status":"completed"}}}),
    )
}

fn acp() -> Result<()> {
    let hello = receive()?;
    ensure!(hello["method"] == "initialize" && hello["params"]["protocolVersion"] == 1);
    send(json!({"jsonrpc":"2.0","id":hello["id"],"result":{
        "protocolVersion":1,"agentCapabilities":{"loadSession":true}}}))?;
    let open = receive()?;
    let cwd = env::current_dir()?;
    let session = "acp-project";
    match open["method"].as_str() {
        Some("session/new") => ensure!(open["params"] == json!({"cwd":cwd,"mcpServers":[]})),
        Some("session/load") => {
            ensure!(open["params"] == json!({"cwd":cwd,"mcpServers":[],"sessionId":session}))
        }
        _ => anyhow::bail!("expected a project session"),
    }
    send(json!({"jsonrpc":"2.0","id":open["id"],"result":{"sessionId":session}}))?;
    let ask = receive()?;
    ensure!(ask["method"] == "session/prompt" && ask["params"]["sessionId"] == session);
    let text = answer(&ask["params"]["prompt"][0]["text"])?;
    send(
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,
        "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}}),
    )?;
    send(json!({"jsonrpc":"2.0","id":ask["id"],"result":{"stopReason":"end_turn"}}))
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at the paired core"]
fn desktop_project_env() -> Result<()> {
    if let Ok(rpc) = env::var("PROJECT_RPC") {
        return match (env::var("PROJECT_AGENT")?.as_str(), rpc.as_str()) {
            ("codex", "app-server") => codex(),
            ("opencode", "acp") => acp(),
            _ => anyhow::bail!("unexpected native protocol"),
        };
    }
    if let Ok(name) = env::var("PROJECT_AGENT") {
        return fixture::launch(&name, "project::desktop_project_env", None);
    }
    for name in ["codex", "opencode"] {
        fixture::launch(name, "project::desktop_project_env", None)?;
    }
    Ok(())
}
