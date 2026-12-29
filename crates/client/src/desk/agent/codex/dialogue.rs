//! Text-only user input and provider telemetry. A question has a server
//! request ID; a supplemental message has a separate client request ID. Neither
//! can be mistaken for an approval or used to open another thread.
use super::{Approvals, Bridge};
use crate::desk::{Quota, TokenUsage};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};

pub(super) fn tokens(v: &Value) -> Option<TokenUsage> {
    let last = &v["last"];
    let last_input = last["inputTokens"].as_u64()?;
    let last_output = last["outputTokens"].as_u64()?;
    let last_cached = last["cachedInputTokens"].as_u64()?;
    let last_total = last["totalTokens"].as_u64()?;
    let total = v["total"]["totalTokens"].as_u64()?;
    (last_cached <= last_input && last_total >= last_input.max(last_output) && total >= last_total)
        .then(|| TokenUsage {
            last_input,
            last_output,
            last_cached,
            last_total,
            total,
            window: v["modelContextWindow"].as_u64().filter(|v| *v > 0),
        })
}

pub(super) fn quota(v: &Value) -> Option<Quota> {
    let used_percent = u8::try_from(v["usedPercent"].as_u64()?).ok()?;
    (used_percent <= 100).then(|| Quota {
        used_percent,
        minutes: v["windowDurationMins"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|n| *n > 0),
        resets_at: v["resetsAt"].as_i64().filter(|n| *n > 0),
    })
}

pub(super) fn response(id: &Value, values: Vec<(String, String)>) -> Value {
    let answers: Map<_, _> = values
        .into_iter()
        .map(|(k, v)| (k, json!({"answers":[v]})))
        .collect();
    json!({"id":id,"result":{"answers":answers}})
}

fn tag(id: u64) -> String {
    format!("mcb-input-{id}")
}

pub(super) fn steer(thread: &str, turn: &str, id: u64, text: &str) -> Value {
    json!({"id":tag(id),"method":"turn/steer","params":{
        "threadId":thread, "expectedTurnId":turn,
        "input":[{"type":"text","text":text}]
    }})
}

pub(super) fn accepted(frame: &Value, turn: &str, id: u64) -> Option<bool> {
    if frame["id"] != tag(id) || frame.get("method").is_some() {
        return None;
    }
    match (frame.get("result"), frame.get("error")) {
        (Some(result), None) if result["turnId"] == turn => Some(true),
        (None, Some(e)) if e["code"].is_i64() => Some(false),
        _ => None,
    }
}

pub(super) struct Channel<'a> {
    thread: &'a str,
    turn: &'a str,
    waiting: Option<Value>,
    steering: Option<u64>,
    questions: u8,
}

// Return whether the model confirmed at thread start no longer applies to
// this reply. Only the matching turn's notifications can invalidate it.
pub(super) fn observe_metrics(
    frame: &Value,
    thread: &str,
    turn: &str,
    control: &super::super::Control,
) -> bool {
    let Some(event) = super::metrics::event(frame, thread, turn) else {
        return false;
    };
    let rerouted = matches!(event, super::metrics::Event::Rerouted);
    control.report(|s| {
        if rerouted {
            // The last input and window describe the previous model. Keep
            // account limits, but wait for a new report for this context.
            s.tokens = None;
        }
        event.apply(&mut s.metrics);
    });
    rerouted
}

impl<'a> Channel<'a> {
    pub(super) fn open(io: &Bridge<'_>, thread: &'a str, turn: &'a str) -> Self {
        if io.foreground() {
            io.control().allow_steer();
        }
        Self {
            thread,
            turn,
            waiting: None,
            steering: None,
            questions: 0,
        }
    }

    pub(super) fn flush(&mut self, io: &mut Bridge<'_>) -> Result<()> {
        if let Some(id) = &self.waiting {
            if let Some(answer) = io.control().take_answers() {
                if let Some(values) = answer {
                    io.send_input(response(id, values))?;
                } else {
                    io.send(response(id, Vec::new()))?;
                }
                self.waiting = None;
            }
        } else if self.steering.is_none()
            && let Some((id, text)) = io.control().take_steer()
        {
            self.steering = Some(id);
            io.send_input(steer(self.thread, self.turn, id, &text))?;
        }
        Ok(())
    }

    pub(super) fn observe(
        &mut self,
        io: &mut Bridge<'_>,
        frame: &Value,
        claims: &mut Approvals,
    ) -> Result<bool> {
        if frame.get("method").is_none()
            && let Some(id) = self.steering
        {
            let ok = accepted(frame, self.turn, id).context("补充指令回执不匹配，请先核对")?;
            ensure!(io.control().resolve_steer(id, ok), "补充指令已过期");
            self.steering = None;
            return Ok(true);
        }
        let p = &frame["params"];
        if let Some(id) = frame.get("id") {
            if frame["method"] != "item/tool/requestUserInput" {
                return Ok(false);
            }
            // Codex may emit this callback without a tool-start notification.
            // Bind its unique item to this running turn, never to a local tool.
            claims.bind(frame, self.thread, self.turn)?;
            ensure!(
                self.waiting.is_none()
                    && self.questions < 16
                    && id.as_str().is_none_or(|v| v.len() <= 256)
                    && p.get("isBlocking").is_none_or(Value::is_boolean)
                    && p.get("environmentId")
                        .is_none_or(|v| v.is_null() || v == "local"),
                "追问来源或数量无效"
            );
            self.questions += 1;
            if io.foreground() && io.control().prompt_user(p["questions"].clone())? {
                self.waiting = Some(id.clone());
            } else {
                io.send(response(id, Vec::new()))?;
            }
            return Ok(true);
        }
        if frame["method"] == "account/rateLimits/updated" {
            let rate = &p["rateLimits"];
            if rate["limitId"].is_null() || rate["limitId"] == "codex" {
                io.control().report(|s| {
                    s.primary = quota(&rate["primary"]);
                    s.secondary = quota(&rate["secondary"]);
                });
            }
            return Ok(true);
        }
        if p["threadId"] != self.thread {
            return Ok(false);
        }
        // The regular decoder still validates completion and actual content.
        if observe_metrics(frame, self.thread, self.turn, io.control()) {
            io.model_rerouted();
        }
        if frame["method"] == "serverRequest/resolved"
            && self
                .waiting
                .as_ref()
                .is_some_and(|id| id == &p["requestId"])
        {
            io.control().expire_prompt();
            self.waiting = None;
            return Ok(true);
        }
        if p["turnId"] == self.turn && frame["method"] == "thread/tokenUsage/updated" {
            let amount = tokens(&p["tokenUsage"]);
            io.control().report(|s| s.tokens = amount);
            return Ok(true);
        }
        Ok(false)
    }
}
