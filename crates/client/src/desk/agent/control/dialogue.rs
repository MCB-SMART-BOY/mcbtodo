//! One foreground turn. No question, answer or supplementary instruction is
//! stored in the control after its transport takes it. Numeric receipts and inert command metadata
//! survive until the next turn. The provider owns its own transcript.
// The native question shape and bounds below adapt e-agent, revision
// b5b6c93f9e875ae1fcac82ddbde653b226368c60, crates/adapters/
// e-adapter-codex/src/interaction.rs, under the following license.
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

mod completions;
use super::{Control, Desk, Id, Origin, State};
use serde::Deserialize;
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A suggested response. A label is a literal answer, never a command.
#[derive(Deserialize, Clone, Eq, PartialEq)]
pub struct AgentOption {
    pub label: String,
    pub description: String,
}

#[derive(Deserialize, Clone, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Option<Vec<AgentOption>>,
    #[serde(default)]
    pub is_other: bool,
    #[serde(default)]
    is_secret: bool,
}

pub struct AgentQuestions {
    pub id: u64,
    pub questions: Vec<AgentQuestion>,
}

fn readable(s: &str) -> bool {
    !s.chars().any(|c| (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
}

fn bounded(s: &str, max: usize) -> bool {
    s.len() <= max && !s.trim().is_empty() && readable(s)
}

impl AgentQuestion {
    pub fn allow_text(&self) -> bool {
        self.options.is_none() || self.is_other
    }
    fn accepts(&self, value: &str) -> bool {
        bounded(value, 4096)
            && (self.allow_text()
                || self
                    .options
                    .iter()
                    .flatten()
                    .any(|choice| choice.label == value))
    }
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    fn valid(&self) -> bool {
        let mut labels = std::collections::BTreeSet::new();
        !self.is_secret
            && bounded(&self.id, 128)
            && !self.id.chars().any(char::is_control)
            && self.header.len() <= 1024
            && readable(&self.header)
            && bounded(&self.question, 4096)
            && self.options.as_ref().is_none_or(|values| {
                (1..=16).contains(&values.len())
                    && values.iter().all(|o| {
                        bounded(&o.label, 512)
                            && !o.label.chars().any(char::is_control)
                            && o.description.len() <= 2048
                            && readable(&o.description)
                            && labels.insert(o.label.trim())
                    })
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Supplement {
    Queued,
    Sending,
    Accepted,
    Rejected,
    NotSent,
    Unconfirmed,
}

/// Provider-reported numbers, never estimates or an account balance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenUsage {
    pub last_input: u64,
    pub last_cached: u64,
    pub last_output: u64,
    pub last_total: u64,
    pub total: u64,
    pub window: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    pub used_percent: u8,
    pub minutes: Option<u32>,
    pub resets_at: Option<i64>,
}

/// Numeric evidence for the current or last foreground turn. The provider can
/// omit timings, and concurrent tools can overlap. These are not billable time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TurnMetrics {
    pub duration_ms: Option<u64>,
    pub tools: u32,
    pub timed_tools: u32,
    pub tool_ms: u64,
    pub retries: u32,
    pub retrying: bool,
    pub compacted: bool,
    pub rerouted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AgentTurnInfo {
    pub id: u64,
    pub can_steer: bool,
    pub supplement: Option<(u64, Supplement)>,
    pub tokens: Option<TokenUsage>,
    pub primary: Option<Quota>,
    pub secondary: Option<Quota>,
    pub metrics: TurnMetrics,
}

#[derive(PartialEq, Eq)]
struct Recipient {
    origin: Origin,
    program: String,
    model: Option<(String, bool)>,
    service: Option<Id>,
    // One-off connections have no service ID. Keep their binding private to
    // the in-memory recipient, outside turn reports and debug output.
    endpoint: Option<String>,
}

impl Recipient {
    fn of(d: &Desk) -> Self {
        Self {
            origin: Origin::capture(d),
            program: d.agent_name().into(),
            model: d.active_model().map(|(v, p)| (v.into(), p)),
            service: d.active_service_id(),
            endpoint: d.active_endpoint().map(str::to_owned),
        }
    }
}

type Answers = Vec<(String, String)>;

#[derive(Default)]
pub(super) struct Dialogue {
    recipient: Option<Recipient>,
    catalog: completions::Catalog,
    info: AgentTurnInfo,
    prompt: Option<Arc<AgentQuestions>>,
    answers: Option<Option<Answers>>,
    outgoing: Option<String>,
}

impl fmt::Debug for Dialogue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dialogue").finish_non_exhaustive()
    }
}

impl Dialogue {
    fn matches(&self, d: &Desk) -> bool {
        self.recipient
            .as_ref()
            .is_some_and(|v| *v == Recipient::of(d))
    }

    pub(super) fn waiting(&self) -> bool {
        self.prompt.is_some() || self.answers.is_some()
    }

    pub(super) fn cancel(&mut self) {
        // Turn::drop clears the stopped flag but keeps numeric receipts.
        self.catalog = Default::default();
        self.finish();
    }

    pub(super) fn finish(&mut self) {
        self.prompt = None;
        self.answers = None;
        self.outgoing = None;
        self.info.can_steer = false;
        self.info.metrics.retrying = false;
        if let Some((_, status)) = &mut self.info.supplement {
            *status = match *status {
                Supplement::Queued => Supplement::NotSent,
                Supplement::Sending => Supplement::Unconfirmed,
                other => other,
            };
        }
    }
}

impl State {
    fn steerable(&self) -> bool {
        self.dialogue.info.can_steer
            && !self.stopped
            && self.origin.is_some()
            && !self.dialogue.waiting()
            && self.request.is_none()
            && self.answer.is_none()
            && !matches!(
                self.dialogue.info.supplement,
                Some((
                    _,
                    Supplement::Queued | Supplement::Sending | Supplement::Unconfirmed
                ))
            )
    }
}

impl Desk {
    pub fn agent_turn_info(&self) -> Option<AgentTurnInfo> {
        let s = self.turn.0.lock().expect("turn");
        s.dialogue.matches(self).then(|| AgentTurnInfo {
            can_steer: s.steerable(),
            ..s.dialogue.info
        })
    }

    pub fn agent_questions(&self) -> Option<Arc<AgentQuestions>> {
        let s = self.turn.0.lock().expect("turn");
        let prompt = s.dialogue.prompt.as_ref()?;
        s.dialogue.matches(self).then(|| prompt.clone())
    }

    /// All responses are validated together in display order. None explicitly
    /// declines the entire request. Neither case grants permission for a tool.
    pub fn answer_questions(&self, id: u64, answers: Option<Vec<String>>) -> bool {
        let mut s = self.turn.0.lock().expect("turn");
        let Some(prompt) = &s.dialogue.prompt else {
            return false;
        };
        if s.stopped || !s.dialogue.matches(self) || prompt.id != id {
            return false;
        }
        let validated = if let Some(values) = answers {
            if values.len() != prompt.questions.len()
                || !prompt
                    .questions
                    .iter()
                    .zip(&values)
                    .all(|(q, v)| q.accepts(v))
                || values.iter().map(String::len).sum::<usize>() > 16384
            {
                return false;
            }
            Some(
                prompt
                    .questions
                    .iter()
                    .zip(values)
                    .map(|(q, v)| (q.id.clone(), v))
                    .collect(),
            )
        } else {
            None
        };
        s.dialogue.prompt = None;
        s.dialogue.answers = Some(validated);
        true
    }

    /// Returns a local receipt key, *not* a delivery confirmation. Reconcile
    /// against agent_turn_info. No fallback creates a new question or turn.
    pub fn steer_agent(&self, turn: u64, text: &str) -> Option<u64> {
        if !bounded(text, 4096) || text.trim_start().starts_with('/') {
            return None;
        }
        let mut s = self.turn.0.lock().expect("turn");
        if !s.steerable() || s.dialogue.info.id != turn || !s.dialogue.matches(self) {
            return None;
        }
        let key = next_id();
        s.dialogue.outgoing = Some(text.to_owned());
        s.dialogue.info.supplement = Some((key, Supplement::Queued));
        Some(key)
    }
}

impl Control {
    pub(in crate::desk::agent) fn enable_input(&self, desk: &Desk) {
        let mut s = self.0.lock().expect("turn");
        if !s.stopped && s.origin == Some(Origin::capture(desk)) {
            s.dialogue.catalog = completions::Catalog::new(desk);
            s.dialogue.recipient = Some(Recipient::of(desk));
            s.dialogue.info.id = next_id();
        }
    }
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
impl Control {
    pub(in crate::desk::agent) fn prompt_user(
        &self,
        value: serde_json::Value,
    ) -> anyhow::Result<bool> {
        use anyhow::{Context, ensure};
        let mut s = self.0.lock().expect("turn");
        if s.dialogue.recipient.is_none() {
            return Ok(false);
        }
        ensure!(
            !s.stopped
                && s.origin.is_some()
                && !s.dialogue.waiting()
                && s.request.is_none()
                && s.answer.is_none(),
            "追问已经失效"
        );
        ensure!(
            value
                .as_array()
                .is_some_and(|v| (1..=16).contains(&v.len()))
                && serde_json::to_vec(&value)?.len() <= 65536,
            "追问过多或过长，未作答"
        );
        let questions: Vec<AgentQuestion> = serde_json::from_value(value)
            .ok()
            .context("无法识别追问，未作答")?;
        let mut ids = std::collections::BTreeSet::new();
        ensure!(
            questions.iter().all(|q| q.valid() && ids.insert(&q.id)),
            "追问要求秘密信息、含重复选项或格式无效，未作答"
        );
        s.dialogue.prompt = Some(Arc::new(AgentQuestions {
            id: next_id(),
            questions,
        }));
        Ok(true)
    }

    pub(in crate::desk::agent) fn take_answers(&self) -> Option<Option<Answers>> {
        self.0.lock().expect("turn").dialogue.answers.take()
    }

    pub(in crate::desk::agent) fn expire_prompt(&self) {
        let mut s = self.0.lock().expect("turn");
        s.dialogue.prompt = None;
        s.dialogue.answers = None;
    }

    pub(in crate::desk::agent) fn allow_steer(&self) {
        let mut s = self.0.lock().expect("turn");
        s.dialogue.info.can_steer = s.dialogue.recipient.is_some() && !s.stopped;
    }

    pub(in crate::desk::agent) fn take_steer(&self) -> Option<(u64, String)> {
        let mut s = self.0.lock().expect("turn");
        if s.stopped || s.dialogue.waiting() || s.request.is_some() || s.answer.is_some() {
            return None;
        }
        let (id, Supplement::Queued) = s.dialogue.info.supplement? else {
            return None;
        };
        let text = s.dialogue.outgoing.take()?;
        s.dialogue.info.supplement = Some((id, Supplement::Sending));
        Some((id, text))
    }

    pub(in crate::desk::agent) fn resolve_steer(&self, id: u64, accepted: bool) -> bool {
        let mut s = self.0.lock().expect("turn");
        if s.stopped || s.dialogue.info.supplement != Some((id, Supplement::Sending)) {
            return false;
        }
        s.dialogue.info.supplement = Some((
            id,
            if accepted {
                Supplement::Accepted
            } else {
                Supplement::Rejected
            },
        ));
        true
    }

    pub(in crate::desk::agent) fn report(&self, update: impl FnOnce(&mut AgentTurnInfo)) {
        let mut s = self.0.lock().expect("turn");
        if !s.stopped && s.dialogue.recipient.is_some() {
            update(&mut s.dialogue.info);
        }
    }
}
