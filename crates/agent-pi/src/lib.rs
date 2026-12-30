//! Text turns and read-only session queries against [Pi 1.12.0](https://github.com/earendil-works/pi/tree/v1.12.0/packages/coding-agent).
//! Independent Rust implementation based on upstream MIT-licensed
//! src/modes/rpc/{rpc-client,rpc-mode,rpc-types}.ts and docs/{rpc,rpc-commands,
//! json,message-types,cli}.md. Like RpcClient.promptAndWait, collect events
//! from the moment prompt is sent and wait for both acceptance and settlement.
//! The host owns the sandbox, bounded LF framing, deadlines and process teardown.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

mod live;
pub use live::PiSession;
mod session;
pub use session::{PiReadOnlyCommand, is_read_only_command, read_only_commands};
#[cfg(test)]
mod tests;
mod turn;

pub struct PiLaunch {
    endpoint: String,
    model: String,
}

pub struct PiCommand {
    pub name: String,
    pub source: String,
    pub description: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PiUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total_tokens: u64,
}

pub struct PiReply {
    pub text: String,
    pub model: String,
    pub usage: PiUsage,
}

/// Host errors must already be safe to display. Never log raw records.
pub trait PiRpc {
    /// True only for the selected action (prompt or get_session_stats).
    fn send(&mut self, command: &Value, is_action: bool) -> Result<()>;
    fn recv(&mut self) -> Result<Value>;
    fn model(&mut self, _id: &str) -> Result<()> {
        Ok(())
    }
    fn commands(&mut self, _commands: &[PiCommand]) -> Result<()> {
        Ok(())
    }
    /// Provisional display only. Replace with PiReply.text on success.
    fn delta(&mut self, _text: &str) -> Result<()> {
        Ok(())
    }
}

/// Send once on cancellation and abandon the turn regardless of the response.
pub fn abort() -> Value {
    json!({"type":"abort","id":"req_6"})
}

impl PiLaunch {
    pub fn new(endpoint: &str, model: &str) -> Result<Self> {
        let (host, port) = endpoint
            .strip_prefix("http://")
            .and_then(|s| s.strip_suffix("/v1"))
            .and_then(|s| s.rsplit_once(':'))
            .context("Pi 需要本机模型地址")?;
        ensure!(
            matches!(host, "127.0.0.1" | "[::1]")
                && !port.starts_with('0')
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok(),
            "Pi 需要本机模型地址"
        );
        ensure!(
            (1..=180).contains(&model.len())
                && !model.starts_with(['-', '@'])
                && !model.contains("://")
                && model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/:+".contains(&b)),
            "Pi 模型 ID 无效"
        );
        Ok(Self {
            endpoint: endpoint.into(),
            model: model.into(),
        })
    }

    /// Write only to .pi/agent/models.json under a fresh private HOME.
    pub fn models_json(&self) -> Value {
        json!({"providers":{"mcbtodo":{
            "baseUrl":self.endpoint,"api":"openai-completions","apiKey":"local",
            "models":[{"id":self.model,"reasoning":false,"input":["text"]}]
        }}})
    }

    /// Arguments following /usr/bin/pi. RpcSessionState has no tool list.
    pub fn args(&self) -> Vec<&str> {
        vec![
            "--mode",
            "rpc",
            "--offline",
            "--no-session",
            "--no-tools",
            "--no-mcp",
            "--no-extensions",
            "--no-skills",
            "--no-context-files",
            "--no-prompt-templates",
            "--no-themes",
            "--no-approve",
            "--system-prompt",
            "你是 mcbtodo 的问答助手。只提供文字建议，不调用工具，不代替用户执行操作。",
            "--provider",
            "mcbtodo",
            "--model",
            &self.model,
        ]
    }

    /// Use once per fresh child. Any failure ends the conversation.
    pub fn run(&self, io: &mut impl PiRpc, prompt: &str) -> Result<PiReply> {
        live::single(self, io, prompt)
    }

    /// Bind this object to one fresh child. Never reattach it to another process.
    pub fn session(&self) -> PiSession {
        PiSession::new(Self {
            endpoint: self.endpoint.clone(),
            model: self.model.clone(),
        })
    }
}

fn command_metadata(row: &Value) -> Result<PiCommand> {
    let source = match row["source"].as_str() {
        Some(s @ ("prompt" | "extension" | "skill")) => s,
        _ => bail!(Failure("protocol", "Pi 命令来源无效")),
    };
    Ok(PiCommand {
        name: row["name"]
            .as_str()
            .context(Failure("protocol", "Pi 命令名无效"))?
            .into(),
        source: source.into(),
        description: row["description"].as_str().map(String::from),
    })
}

fn request(io: &mut impl PiRpc, command: Value) -> Result<Value> {
    io.send(&command, false)?;
    let mut record = io.recv()?;
    check_response(&record, &command["id"], &command["type"])?;
    Ok(record["data"].take())
}

fn check_response(record: &Value, id: &Value, command: &Value) -> Result<()> {
    ensure!(
        record["type"] == "response" && record["id"] == *id && record["command"] == *command,
        Failure("protocol", "Pi RPC 回执不匹配")
    );
    match record["success"].as_bool() {
        Some(true) => (),
        Some(false) => bail!(Failure("unknown", "Pi RPC 请求未获接受")),
        None => bail!(Failure("protocol", "Pi RPC 回执缺少状态")),
    }
    Ok(())
}

#[derive(Debug)]
struct Failure(&'static str, &'static str);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

impl std::error::Error for Failure {}

/// Only adapter-detected outcomes. Transport and host errors retain their own type.
/// Pi reports free-form provider errors, so never guess a cause from their text.
pub fn failure_code(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Failure>().map(|failure| failure.0)
}
