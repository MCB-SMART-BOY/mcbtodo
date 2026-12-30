//! Display-only replay for Codex rust-v0.180.0. See tui/src/app/{thread_event_buffer,
//! thread_routing,reconnect}.rs, protocol/v2/{item,thread,thread_data}.rs and
//! app-server/src/request_processors/thread_processor.rs::thread_read.
//! Never retain user content, tool arguments, approval IDs or unfiltered frames.
use super::{Session, Stdio, string};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const COALESCE: usize = 4096;
const MAX_BYTES: usize = 256 * 1024;

struct Delta {
    item: String,
    text: String,
}

/// Belongs to one dispatch. Discard after settlement, including failed recovery.
pub struct Replay {
    thread: String,
    message: String,
    turn: Option<String>,
    buffer: Vec<Delta>,
    bytes: usize,
    truncated: bool,
}

impl Replay {
    pub(super) fn new(thread: &str, message: &str) -> Self {
        Self {
            thread: thread.into(),
            message: message.into(),
            turn: None,
            buffer: vec![],
            bytes: 0,
            truncated: false,
        }
    }
    pub(super) fn bind(&mut self, turn: &str) {
        self.turn = Some(turn.into());
    }
    pub fn thread(&self) -> &str {
        &self.thread
    }

    /// Called only after Turn::observe validated and deduplicated a text event.
    pub(super) fn push(&mut self, frame: &Value, text: &str) -> Result<()> {
        let p = &frame["params"];
        ensure!(
            p["threadId"] == self.thread
                && self.turn.as_deref().is_some_and(|id| p["turnId"] == id),
            "Codex 缓存轮次不符"
        );
        let item = match frame["method"].as_str() {
            Some("item/agentMessage/delta") => string(&p["itemId"])?,
            Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                string(&p["item"]["id"])?
            }
            _ => anyhow::bail!("Codex 缓存事件无效"),
        };
        if self.truncated {
            return Ok(());
        }
        if self.bytes + text.len() > MAX_BYTES || self.buffer.len() >= 1024 || item.len() > 256 {
            self.buffer.clear();
            self.truncated = true;
            return Ok(());
        }
        self.bytes += text.len();
        if let Some(last) = self.buffer.last_mut()
            && last.item == item
            && last.text.len() + text.len() <= COALESCE
        {
            last.text.push_str(text);
        } else {
            self.buffer.push(Delta {
                item: item.into(),
                text: text.into(),
            });
        }
        Ok(())
    }

    // Only the original message can identify a turn if turn/start's receipt was
    // lost. Require a full snapshot and reject ambiguity even for matching text.
    fn snapshot(&self, result: &Value, cwd: &str) -> Result<(String, Option<String>)> {
        let thread = &result["thread"];
        ensure!(
            thread["id"] == self.thread && thread["cwd"] == cwd && thread["ephemeral"] == false,
            "Codex 历史来源不符"
        );
        let turns = thread["turns"].as_array().context("Codex 缺少历史轮次")?;
        let mut matches = turns.iter().filter(|t| {
            self.turn.as_deref().is_some_and(|id| t["id"] == id)
                || t["items"].as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|i| i["type"] == "userMessage" && i["clientId"] == self.message)
                })
        });
        let target = matches.next().context("未找到本轮消息，未重发")?;
        let id = string(&target["id"])?;
        ensure!(
            matches.next().is_none()
                && self.turn.as_deref().is_none_or(|known| known == id)
                && target.get("itemsView").is_none_or(|v| v == "full")
                && target["error"].is_null(),
            "Codex 轮次历史不完整或不唯一"
        );
        let items = target["items"].as_array().context("Codex 缺少消息列表")?;
        let mut user = false;
        let mut seen = BTreeSet::new();
        let mut output = String::new();
        let mut events = self.buffer.iter().peekable();
        for item in items {
            match item["type"].as_str() {
                Some("userMessage") => {
                    ensure!(
                        !user
                            && (item["clientId"] == self.message
                                || (self.turn.is_some() && item["clientId"].is_null())),
                        "Codex 不是原始提问"
                    );
                    user = true;
                }
                Some("agentMessage") => {
                    let key = string(&item["id"])?;
                    ensure!(
                        user && seen.insert(key)
                            && item["moderation"].is_null()
                            && item["questions"].is_null(),
                        "Codex 历史消息不能直接恢复"
                    );
                    let text = item["text"].as_str().context("Codex 历史文本缺失")?;
                    ensure!(output.len() + text.len() <= 64 * 1024, "Codex 历史回复过长");
                    let mut suffix = text;
                    while let Some(event) = events.next_if(|v| v.item == key) {
                        suffix = suffix
                            .strip_prefix(&event.text)
                            .context("Codex 历史与已接收文本不一致")?;
                    }
                    output.push_str(text);
                }
                Some("reasoning") => {}
                _ => anyhow::bail!("历史含工具或未知操作，请核对结果，未重发"),
            }
        }
        ensure!(user, "历史缺少原始提问");
        match target["status"].as_str() {
            Some("completed") => {
                ensure!(
                    !self.truncated && events.next().is_none() && !output.is_empty(),
                    "Codex 历史未覆盖已显示内容"
                );
                Ok((id.into(), Some(output)))
            }
            Some("inProgress") => Ok((id.into(), None)),
            _ => anyhow::bail!("Codex 未确认本轮成功，未重发"),
        }
    }

    /// After a freshly verified thread/resume, read once and, only for a live
    /// turn, wait for its completion and read the authoritative snapshot again.
    pub fn recover(&self, session: &mut Session, io: &mut impl Stdio, cwd: &str) -> Result<String> {
        let mut expected = None;
        for _ in 0..2 {
            let id = session.next_id();
            let mut early = vec![];
            let request = json!({"id":id,"method":"thread/read","params":{
                "threadId":self.thread,"includeTurns":true
            }});
            let result = session.exchange(io, request, Some(&mut early))?;
            let (turn, answer) = self.snapshot(&result, cwd)?;
            ensure!(
                expected.as_ref().is_none_or(|t| t == &turn),
                "Codex 恢复轮次已变化"
            );
            if let Some(answer) = answer {
                return Ok(answer);
            }
            ensure!(expected.is_none(), "Codex 未确认完成，未重发");
            let mut events = early.into_iter();
            loop {
                let frame = events.next().map_or_else(|| io.recv(), Ok)?;
                if session.route_other(&self.thread, &frame)? || session.discard_late_probe(&frame)
                {
                    continue;
                }
                session.observe_notification(&frame)?;
                let p = &frame["params"];
                if frame["method"] == "turn/completed"
                    && p["threadId"] == self.thread
                    && p["turn"]["id"] == turn
                {
                    ensure!(
                        p["turn"]["status"] == "completed" && p["turn"]["error"].is_null(),
                        "Codex 恢复轮次失败"
                    );
                    break;
                }
            }
            expected = Some(turn);
        }
        anyhow::bail!("未确认 Codex 回复")
    }
}
