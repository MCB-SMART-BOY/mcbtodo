//! Foreground Codex app-server stdio. One initialized connection can own several threads.
//!
//! Independently implemented against OpenAI Codex, Copyright 2025 OpenAI,
//! Apache-2.0, <https://github.com/openai/codex/tree/rust-v0.180.0/codex-rs>.
//! See app-server-client/src/lib.rs, tui/src/app_server_session.rs,
//! app-server-protocol/src/protocol/{v1,v2/{thread,turn,plugin,shared}}.rs
//! and app-server/src/request_processors/{initialize,thread,turn,catalog}_processor.rs.
//! The caller owns process lifetime, authority, and all UI decisions.

use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod approval;
pub use approval::ApprovalWatch;
mod replay;
mod routing;
pub use replay::Replay;
mod session;
pub use session::Session;

/// The host checks dispatch and enforces transport limits at the point of I/O.
pub trait Stdio {
    fn send(&mut self, frame: Value) -> Result<()>;
    fn recv(&mut self) -> Result<Value>;
    fn cancelled(&self) -> bool {
        false
    }
    fn recv_interrupt(&mut self, deadline: std::time::Instant) -> Result<Value>;
}

/// Only a matching interrupt response AND interrupted terminal event
/// confirm a stop. A cancelled local reader is insufficient evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptReceipt {
    Confirmed,
    Unconfirmed,
}

impl InterruptReceipt {
    pub fn from_exchange(result: Result<()>) -> Self {
        match result {
            Ok(()) => Self::Confirmed,
            Err(_) => Self::Unconfirmed,
        }
    }
}

impl std::fmt::Display for InterruptReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Confirmed => "Codex 已确认中断本轮",
            Self::Unconfirmed => "未确认 Codex 中断，请核对已执行的操作",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Auth,
    RateLimit,
    Quota,
    Context,
    Model,
    Service,
    Timeout,
    Cancelled,
    Incomplete,
    Protocol,
    Unknown,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Codex 请求未完成")
    }
}
impl std::error::Error for Failure {}

pub struct Started {
    pub id: String,
    pub pending: Vec<Value>,
}

fn started(result: Value, thread: &str, pending: Vec<Value>) -> Result<Started> {
    let turn = &result["turn"];
    let id = string(&turn["id"])?;
    if turn["status"] != "inProgress" || !turn["error"].is_null() {
        let notice = pending
            .iter()
            .rev()
            .find_map(|f| failure_notice(f, thread, id))
            .unwrap_or(Failure::Unknown);
        return Err(terminal_error(turn, notice).into());
    }
    Ok(Started {
        id: id.to_owned(),
        pending,
    })
}

fn thread_request(
    request_id: u64,
    mut params: Value,
    session: Option<&str>,
    ephemeral: bool,
    tool: Option<Value>,
) -> Result<Value> {
    ensure!(params.is_object(), "Codex 线程参数无效");
    let method = if let Some(id) = session {
        ensure!(!id.trim().is_empty(), "Codex 对话标识为空");
        ensure!(!ephemeral, "资料问答不能恢复已有 Codex 对话");
        params["threadId"] = json!(id);
        params["excludeTurns"] = json!(true);
        "thread/resume"
    } else {
        params["ephemeral"] = json!(ephemeral);
        if let Some(tool) = tool {
            params["dynamicTools"] = json!([tool]);
        }
        "thread/start"
    };
    Ok(json!({"id":request_id,"method":method,"params":params}))
}

pub fn matching_thread<'a>(
    result: &'a Value,
    cwd: &str,
    session: Option<&str>,
    ephemeral: bool,
) -> Result<&'a str> {
    let id = string(&result["thread"]["id"])?;
    ensure!(
        !(ephemeral && session.is_some())
            && session.is_none_or(|previous| id == previous)
            && result["thread"]["ephemeral"] == ephemeral
            && result["cwd"] == cwd,
        "Codex 未确认指定对话、临时状态或目录"
    );
    Ok(id)
}

pub fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Codex 返回了不完整的事件")
}

fn rpc_response(mut frame: Value, id: u64) -> Result<Value> {
    ensure!(
        frame.get("method").is_none() && frame["id"] == id,
        "Codex 应答与请求不匹配"
    );
    if frame.get("error").is_some() || !frame["result"].is_object() {
        let kind = match frame["error"]["code"].as_i64() {
            _ if frame.get("result").is_some() => Failure::Protocol,
            Some(-32001) => Failure::Service,
            Some(-32700 | -32602..=-32600) | None => Failure::Protocol,
            Some(_) => Failure::Unknown,
        };
        return Err(kind.into());
    }
    Ok(frame["result"].take())
}

#[derive(Default)]
pub struct Approvals {
    requests: BTreeSet<String>,
    reviewed: BTreeSet<String>,
}

impl Approvals {
    pub fn reviewed(&self, id: &str) -> bool {
        self.reviewed.contains(id)
    }
    pub fn bind<'a>(&mut self, frame: &'a Value, thread: &str, turn: &str) -> Result<&'a str> {
        let p = &frame["params"];
        let item_id = if frame["method"] == "item/tool/call" {
            string(&p["callId"])?
        } else {
            string(&p["itemId"])?
        };
        self.claim(frame, thread, turn, item_id)?;
        Ok(item_id)
    }

    pub fn claim(&mut self, frame: &Value, thread: &str, turn: &str, item_id: &str) -> Result<()> {
        let id = &frame["id"];
        let p = &frame["params"];
        ensure!(
            frame.get("result").is_none()
                && frame.get("error").is_none()
                && p["threadId"] == thread
                && p["turnId"] == turn
                && (id.is_i64() || id.as_str().is_some_and(|s| !s.is_empty()))
                && self.requests.insert(id.to_string())
                && self.reviewed.insert(item_id.to_owned()),
            "Codex 审批不属于本轮或重复"
        );
        Ok(())
    }
}

// Codex app-server v2 TurnError.codexErrorInfo is an open union.
// Ignore free-form message, additionalDetails and unknown variants.
fn error_kind(info: &Value) -> Failure {
    match info.as_str() {
        Some("unauthorized") => Failure::Auth,
        Some("contextWindowExceeded") => Failure::Context,
        Some("modelNotFound") => Failure::Model,
        Some("rateLimitExceeded") => Failure::RateLimit,
        Some(
            "usageLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded"
            | "gatewaySpendLimitExceeded",
        ) => Failure::Quota,
        Some(
            "serverOverloaded"
            | "internalServerError"
            | "flexUnavailable"
            | "policyCapacityUnavailable",
        ) => Failure::Service,
        _ => {
            let Some(object) = info.as_object().filter(|o| o.len() == 1) else {
                return Failure::Unknown;
            };
            let Some(data) = [
                "httpConnectionFailed",
                "responseStreamConnectionFailed",
                "responseStreamDisconnected",
                "responseTooManyFailedAttempts",
            ]
            .iter()
            .find_map(|key| object.get(*key)) else {
                return Failure::Unknown;
            };
            match data["httpStatusCode"].as_u64() {
                Some(401) => Failure::Auth,
                Some(429) => Failure::RateLimit,
                Some(408 | 504) => Failure::Timeout,
                Some(500..=599) => Failure::Service,
                _ if info["responseStreamDisconnected"].is_object() => Failure::Incomplete,
                _ => Failure::Unknown,
            }
        }
    }
}

fn failure_notice(frame: &Value, thread: &str, turn: &str) -> Option<Failure> {
    let p = &frame["params"];
    if frame.get("id").is_some()
        || frame["method"] != "error"
        || p["threadId"] != thread
        || p["turnId"] != turn
    {
        return None;
    }
    Some(if p["willRetry"].as_bool()? {
        Failure::Unknown
    } else {
        error_kind(&p["error"]["codexErrorInfo"])
    })
}

fn terminal_error(turn: &Value, notice: Failure) -> Failure {
    match turn["status"].as_str() {
        Some("interrupted") => Failure::Cancelled,
        Some("failed") => match error_kind(&turn["error"]["codexErrorInfo"]) {
            Failure::Unknown => notice,
            kind => kind,
        },
        _ => Failure::Protocol,
    }
}

pub fn elicitation_response(id: &Value, allow: bool) -> Value {
    if allow {
        json!({"id":id,"result":{"action":"accept","content":{}}})
    } else {
        json!({"id":id,"result":{"action":"decline"}})
    }
}

pub fn tool_response(id: &Value, success: bool, text: &str) -> Value {
    json!({"id":id,"result":{"success":success,"contentItems":[{"type":"inputText","text":text}]}})
}

pub fn approval_response(id: &Value, allow: bool) -> Value {
    let decision = if allow { "accept" } else { "decline" };
    json!({"id":id,"result":{"decision":decision}})
}

pub fn user_input_response(id: &Value, values: Vec<(String, String)>) -> Value {
    let answers: Map<_, _> = values
        .into_iter()
        .map(|(k, v)| (k, json!({"answers":[v]})))
        .collect();
    json!({"id":id,"result":{"answers":answers}})
}

fn tag(id: u64) -> String {
    format!("mcb-input-{id}")
}

pub fn steer(thread: &str, turn: &str, id: u64, text: &str, message_id: &str) -> Value {
    json!({"id":tag(id),"method":"turn/steer","params":{
        "threadId":thread, "expectedTurnId":turn,"clientUserMessageId":message_id,
        "input":[{"type":"text","text":text}]
    }})
}

pub fn accepted(frame: &Value, turn: &str, id: u64) -> Option<bool> {
    if frame["id"] != tag(id) || frame.get("method").is_some() {
        return None;
    }
    match (frame.get("result"), frame.get("error")) {
        (Some(result), None) if result["turnId"] == turn => Some(true),
        (None, Some(e)) if e["code"].is_i64() => Some(false),
        _ => None,
    }
}

pub const SKILLS_ID: &str = "mcb-skills-list";

pub fn skills_request(initialized: &Value, foreground: bool, cwd: &str) -> Option<Value> {
    let agent = initialized["userAgent"].as_str()?;
    if !foreground
        || agent.trim().is_empty()
        || agent.contains(char::is_control)
        || !Path::new(cwd).is_absolute()
    {
        return None;
    }
    // The thread already confirmed this exact cwd (the isolated /work for
    // restricted sessions). Never use server defaults or extra search roots.
    Some(json!({"id":SKILLS_ID,"method":"skills/list","params":{"cwds":[cwd],"forceReload":false}}))
}

pub fn skills_reply(frame: &Value) -> bool {
    frame.get("method").is_none()
        && frame["id"].as_str().is_some_and(|id| {
            id == SKILLS_ID
                || id
                    .strip_prefix("mcb-skills-list-")
                    .is_some_and(|suffix| suffix.parse::<u64>().is_ok())
        })
}
pub fn skill_metadata<'a>(frame: &'a Value, cwd: &str) -> Option<Vec<(&'a str, &'a str)>> {
    if !skills_reply(frame) {
        return None;
    }
    if frame.get("error").is_some() {
        return None;
    }
    let [group] = frame["result"]["data"].as_array()?.as_slice() else {
        return None;
    };
    if group["cwd"] != cwd {
        return None;
    }
    // A text mention cannot disambiguate two enabled skills by path.
    let mut unique = BTreeMap::new();
    let skills = group["skills"].as_array()?;
    // Failing closed avoids publishing a name whose duplicate may be later.
    if skills.len() > 2048 {
        return None;
    }
    for skill in skills {
        if skill["enabled"] != true {
            continue;
        }
        let Some(name) = skill["name"].as_str() else {
            continue;
        };
        if name.len() > 96 {
            continue;
        }
        unique
            .entry(name.to_lowercase())
            .and_modify(|entry| *entry = None)
            .or_insert_with(|| {
                Some((
                    name,
                    skill["description"]
                        .as_str()
                        .filter(|help| help.len() <= 4096)?,
                ))
            });
    }
    Some(unique.into_values().flatten().collect())
}

/// Only notifications for the acknowledged turn reach the host's tool handlers.
pub enum Notification<'a> {
    Ignore,
    Text(&'a str),
    Completed,
    Item(&'a str, &'a Value),
}

pub struct Turn<'a> {
    thread: &'a str,
    id: &'a str,
    notice: Failure,
    messages: BTreeMap<String, String>,
}

impl<'a> Turn<'a> {
    pub fn new(thread: &'a str, id: &'a str) -> Self {
        Self {
            thread,
            id,
            notice: Failure::Unknown,
            messages: BTreeMap::new(),
        }
    }
    pub fn observe<'f>(&mut self, frame: &'f Value) -> Result<Notification<'f>> {
        ensure!(
            frame.get("id").is_none()
                && frame.get("result").is_none()
                && frame.get("error").is_none(),
            "Codex 通知混入请求或应答"
        );
        let method = string(&frame["method"])?;
        let p = &frame["params"];
        if p["threadId"] != self.thread {
            return Ok(Notification::Ignore);
        }
        if method == "turn/completed" {
            let turn = &p["turn"];
            if turn["id"] != self.id {
                return Ok(Notification::Ignore);
            }
            if turn["status"] != "completed" || !turn["error"].is_null() {
                return Err(terminal_error(turn, self.notice).into());
            }
            ensure!(self.messages.is_empty(), "Codex 尚有未结束的输出");
            return Ok(Notification::Completed);
        }
        if p["turnId"] != self.id {
            return Ok(Notification::Ignore);
        }
        let item = &p["item"];
        match method {
            "error" => {
                self.notice =
                    failure_notice(frame, self.thread, self.id).unwrap_or(Failure::Unknown);
                Ok(Notification::Ignore)
            }
            "item/agentMessage/delta" => {
                let delta = p["delta"].as_str().context("Codex 增量输出无效")?;
                if delta.is_empty() {
                    return Ok(Notification::Ignore);
                }
                self.messages
                    .entry(string(&p["itemId"])?.into())
                    .or_default()
                    .push_str(delta);
                Ok(Notification::Text(delta))
            }
            "item/completed" if item["type"] == "agentMessage" => {
                let prefix = self
                    .messages
                    .remove(string(&item["id"])?)
                    .unwrap_or_default();
                let rest = item["text"]
                    .as_str()
                    .and_then(|s| s.strip_prefix(&prefix))
                    .context("Codex 最终回复与流式输出不一致")?;
                Ok(if rest.is_empty() {
                    Notification::Ignore
                } else {
                    Notification::Text(rest)
                })
            }
            "item/started" | "item/completed" | "item/fileChange/patchUpdated" => {
                Ok(Notification::Item(method, p))
            }
            _ => Ok(Notification::Ignore),
        }
    }
}

#[cfg(test)]
mod tests;
