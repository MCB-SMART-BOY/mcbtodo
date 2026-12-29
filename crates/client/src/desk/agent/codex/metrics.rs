//! Retry projection adapted from e-agent b5b6c93, e-adapter-codex,
//! worker/dispatch/turn.rs (retry_notice, pause_retry and recover_retry).
// MIT License
//
// Copyright (c) 2026 Koiro(gloridifice)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use crate::desk::TurnMetrics;
use serde_json::Value;

pub(super) enum Event {
    Retrying(bool),
    Activity,
    Done(Option<u64>),
    Rerouted,
    Compacted,
}

impl Event {
    pub(super) fn apply(self, m: &mut TurnMetrics) {
        match self {
            Self::Retrying(active) => {
                if active {
                    m.retries = m.retries.saturating_add(1);
                }
                m.retrying = active;
            }
            Self::Activity => m.retrying = false,
            Self::Done(duration) => {
                m.retrying = false;
                m.duration_ms = duration;
            }
            Self::Rerouted => m.rerouted = true,
            Self::Compacted => m.compacted = true,
        }
    }
}

fn duration(item: &Value) -> Option<u64> {
    // Milliseconds as documented on the wire. Reject impossible values
    // (including Unix timestamps); don't repair them by changing units.
    item["durationMs"].as_u64().filter(|n| *n <= 7 * 86_400_000)
}

pub(super) fn finished_tool(m: &mut TurnMetrics, item: &Value) {
    m.tools = m.tools.saturating_add(1);
    if let Some(n) = duration(item) {
        m.timed_tools = m.timed_tools.saturating_add(1);
        m.tool_ms = m.tool_ms.saturating_add(n);
    }
}

pub(super) fn event(frame: &Value, thread: &str, turn: &str) -> Option<Event> {
    let p = &frame["params"];
    if frame.get("id").is_some() || p["threadId"] != thread {
        return None;
    }
    let method = frame["method"].as_str()?;
    if method == "turn/completed" {
        return (p["turn"]["id"] == turn).then(|| Event::Done(duration(&p["turn"])));
    }
    if p["turnId"] != turn {
        return None;
    }
    match method {
        "error" => Some(Event::Retrying(p["willRetry"].as_bool()?)),
        "model/rerouted" => Some(Event::Rerouted),
        "thread/compacted" => Some(Event::Compacted),
        "item/completed" if p["item"]["type"] == "contextCompaction" => Some(Event::Compacted),
        "item/agentMessage/delta" if !p["delta"].as_str()?.is_empty() => Some(Event::Activity),
        "item/started" | "item/completed" => Some(Event::Activity),
        _ => None,
    }
}
