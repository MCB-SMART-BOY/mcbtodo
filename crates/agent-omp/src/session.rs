//! A single live OMP child, never a serialized transcript. See v19.9.0
//! rpc-session-events.ts, rpc-session-settle.ts and session/loop-end-wire.ts.
use super::{Answer, Failure, INVALID, OmpIo, Result, Value, ensure, run_turn};

const MISMATCH: Failure = Failure("session");

/// Move this alongside its original child and pipes. The host owns authorization,
/// isolation and shutdown. Drop both on any error, cancellation or identity change.
pub struct OmpSession {
    model: String,
    id: Option<String>,
    endpoint: Option<String>,
    requests: u64,
    messages: u64,
    last_wire_id: u64,
    usable: bool,
}

impl OmpSession {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_owned(),
            id: None,
            endpoint: None,
            requests: 0,
            messages: 0,
            last_wire_id: 0,
            usable: true,
        }
    }

    /// Only the new prompt is transmitted. History lives entirely in OMP.
    pub fn run(&mut self, io: &mut impl OmpIo, prompt: &str) -> Result<Answer> {
        ensure!(self.usable, MISMATCH);
        self.usable = false;
        self.requests = self.requests.checked_add(1).ok_or(MISMATCH)?;
        let answer = run_turn(io, &self.model.clone(), prompt, Some(self))?;
        self.usable = true;
        Ok(answer)
    }

    pub(super) fn sequence(&self) -> u64 {
        self.requests
    }
    pub(super) fn verify(&mut self, state: &Value) -> Result<()> {
        let id = state["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(MISMATCH)?;
        let endpoint = state["model"]["baseUrl"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(MISMATCH)?;
        super::loopback_base(endpoint)?;
        ensure!(
            state["sessionFile"].is_null()
                && state["messageCount"] == self.messages
                && state["isSettled"] == true
                && state["isStreaming"] == false
                && state["isCompacting"] == false
                && state["autoCompactionEnabled"] == false
                && state["hasPendingAsyncWork"] == false
                && state["queuedMessageCount"] == 0
                && empty_queue(&state["queuedMessages"])
                && state["dumpTools"].as_array().is_some_and(Vec::is_empty)
                && state["planModeEnabled"] == false
                && state["computerActive"] == false
                && state["advisorEnabled"] == false
                && state.get("goal") == Some(&Value::Null)
                && state.get("loop") == Some(&Value::Null),
            MISMATCH
        );
        ensure!(
            self.id.get_or_insert_with(|| id.to_owned()) == id
                && self.endpoint.get_or_insert_with(|| endpoint.to_owned()) == endpoint,
            MISMATCH
        );
        Ok(())
    }
}

pub(super) fn empty_queue(q: &Value) -> bool {
    q["liveSteered"] == 0
        && q["steering"].as_array().is_some_and(Vec::is_empty)
        && q["followUp"].as_array().is_some_and(Vec::is_empty)
}

#[derive(Default)]
pub(super) enum Turn {
    #[default]
    Waiting,
    Started,
    User,
    UserOpen,
    Assistant,
    Streaming,
    Finished,
    Closed,
    Ended,
}

fn matches_input(message: &Value, prompt: &str) -> bool {
    if message["role"] != "user"
        || message["steering"] == true
        || message["synthetic"] == true
        || message.get("attribution").is_some_and(|a| a != "user")
    {
        return false;
    }
    let content = &message["content"];
    content.as_str().is_some_and(|s| s.trim() == prompt.trim())
        || content.as_array().is_some_and(|blocks| {
            blocks.len() == 1
                && blocks[0]["type"] == "text"
                && blocks[0]["text"]
                    .as_str()
                    .is_some_and(|s| s.trim() == prompt.trim())
        })
}

fn plain_assistant(message: &Value, model: &str) -> bool {
    message["role"] == "assistant"
        && message["model"] == model
        && message["provider"] == "mcbtodo"
        && message["content"].as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .all(|b| matches!(b["type"].as_str(), Some("text" | "thinking")))
        })
}

// The RPC forwarder increments msg-N per message_start, uniquely per process.
// One foreground exchange contributes exactly one user and one assistant message.
impl Turn {
    pub(super) fn observe(
        &mut self,
        f: &Value,
        session: &mut OmpSession,
        prompt: &str,
        model: &str,
    ) -> Result<()> {
        let ty = f["type"].as_str().ok_or(INVALID)?;
        let m = &f["message"];
        if matches!(ty, "message_start" | "message_update" | "message_end") {
            if m["role"] == "user" {
                ensure!(matches_input(m, prompt), MISMATCH);
            } else {
                ensure!(m["role"] == "assistant", INVALID);
            }
            // RpcSessionEventForwarder stamps before filtering. Its msg-N
            // sequence belongs to the process, not the transcript.
            let wire_id = f["messageId"]
                .as_str()
                .and_then(|s| s.strip_prefix("msg-"))
                .filter(|s| !s.starts_with(['0', '+']))
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(INVALID)?;
            if ty == "message_start" {
                ensure!(wire_id > session.last_wire_id, INVALID);
                session.last_wire_id = wire_id;
            } else {
                ensure!(wire_id == session.last_wire_id, INVALID);
            }
        }
        *self = match (&*self, ty) {
            (_, "response" | "prompt_result" | "session_settled") => return Ok(()),
            (Self::Waiting, "agent_start") => Self::Started,
            (Self::Started, "turn_start") => Self::User,
            (Self::User, "message_start") if m["role"] == "user" => Self::UserOpen,
            (Self::UserOpen, "message_end") if m["role"] == "user" => Self::Assistant,
            (Self::Assistant, "message_start") if m["role"] == "assistant" => Self::Streaming,
            (Self::Streaming, "message_update") if m["role"] == "assistant" => Self::Streaming,
            (Self::Streaming, "message_end") if m["role"] == "assistant" => Self::Finished,
            (Self::Finished, "turn_end")
                if f["toolResults"].as_array().is_some_and(Vec::is_empty)
                    && plain_assistant(m, model) =>
            {
                Self::Closed
            }
            // agent-loop.ts builds newMessages from this prompt only.
            // Prior turns and date/cwd provider transforms are not part of
            // this delta. Do not add these messages to the count again.
            (Self::Closed, "agent_end")
                if f["isTerminal"] == true
                    && f["yielded"] == true
                    && f["awaitingAsyncWork"] != true
                    && f["messages"].as_array().is_some_and(|items| {
                        items.len() == 2
                            && matches_input(&items[0], prompt)
                            && plain_assistant(&items[1], model)
                    }) =>
            {
                Self::Ended
            }
            _ => return Err(INVALID.into()),
        };
        // agent.ts appends to state.messages on message_end. Compare the
        // resulting count with get_state before allowing another request.
        if ty == "message_end" {
            session.messages = session.messages.checked_add(1).ok_or(MISMATCH)?;
        }
        Ok(())
    }
}
