//! Single stdio reader, independent running turns. Like Codex rust-v0.180.0
//! tui/src/app/thread_routing.rs, route before delivering to the visible chat.
//! In-flight request frames exist only in the live inbox, never in history.
use super::{Replay, Session, tag};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Running {
    pub(super) turn: Option<String>,
    pub(super) replay: Option<Replay>,
    inbox: VecDeque<(usize, Value)>,
    bytes: usize,
}

impl Session {
    /// Enqueue only for a known *other* turn. Caller retains responsibility
    /// for validating the current turn and rejecting unknown server requests.
    pub fn route_other(&mut self, current: &str, frame: &Value) -> Result<bool> {
        let thread = if frame.get("method").is_some() {
            frame["params"]["threadId"].as_str()
        } else if let Some(owner) = frame["id"].as_str().and_then(|id| self.probes.get(id)) {
            owner.as_deref()
        } else {
            self.steering
                .iter()
                .find_map(|(thread, wire)| (frame["id"] == tag(*wire)).then_some(thread.as_str()))
        };
        let Some(thread) = thread.filter(|id| *id != current) else {
            return Ok(false);
        };
        let Some(lane) = self.running.get_mut(thread) else {
            return Ok(false);
        };
        let Some(turn) = lane.turn.as_deref() else {
            return Ok(false);
        };
        if frame.get("method").is_some() {
            ensure!(
                frame.get("result").is_none() && frame.get("error").is_none(),
                "Codex 消息类型冲突"
            );
            let p = &frame["params"];
            let target = if matches!(
                frame["method"].as_str(),
                Some("turn/started" | "turn/completed")
            ) {
                p["turn"].get("id")
            } else {
                p.get("turnId")
            };
            if target.is_some_and(|id| id != turn) {
                ensure!(frame.get("id").is_none(), "Codex 过期请求");
                return Ok(true);
            }
            ensure!(
                frame.get("id").is_none() || target.is_some(),
                "Codex 请求缺少轮次"
            );
        }
        // An approval may expire while another thread owns the reader.
        // Its eventual replay must never resurrect the original request.
        let completed =
            frame["method"] == "turn/completed" && frame["params"]["turn"]["id"] == turn;
        if completed || frame["method"] == "serverRequest/resolved" {
            let resolved = &frame["params"]["requestId"];
            lane.inbox.retain(|(bytes, prior)| {
                if prior.get("method").is_some()
                    && prior.get("id").is_some()
                    && (completed || prior["id"] == *resolved)
                {
                    lane.bytes -= bytes;
                    false
                } else {
                    true
                }
            });
        }
        let bytes = serde_json::to_vec(frame)?.len();
        ensure!(
            lane.inbox.len() < 1024 && lane.bytes + bytes <= 2 * 1024 * 1024,
            "Codex 后台事件积压"
        );
        lane.bytes += bytes;
        lane.inbox.push_back((bytes, frame.clone()));
        Ok(true)
    }

    pub fn next_event(&mut self, thread: &str) -> Option<Value> {
        let lane = self.running.get_mut(thread)?;
        let (size, frame) = lane.inbox.pop_front()?;
        lane.bytes -= size;
        Some(frame)
    }

    pub fn release_thread(&mut self, thread: &str) -> Option<Replay> {
        for owner in self.probes.values_mut() {
            if owner.as_deref() == Some(thread) {
                *owner = None;
            }
        }
        self.steering.remove(thread);
        self.running.remove(thread)?.replay
    }
}
