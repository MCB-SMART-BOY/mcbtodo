//! Shared by a foreground window and its single in-flight background turn.
use super::Desk;
use anyhow::{Result, ensure};
use mcbtodo_domain::Id;
use std::sync::{Arc, Mutex};

mod dialogue;
pub use dialogue::{
    AgentOption, AgentQuestion, AgentQuestions, AgentTurnInfo, Quota, Supplement, TokenUsage,
    TurnMetrics,
};

#[cfg(all(test, target_os = "linux", feature = "native-agent"))]
mod proof;

// A cloned foreground view can only answer the turn from the same chat.
// Actual rights and the live workspace cursor are checked again before use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Origin {
    root: Id,
    epoch: Id,
    user: Id,
    session: Option<Id>,
    scope: Id,
    chat: Id,
    project: Option<Id>,
}

impl Origin {
    fn capture(desk: &Desk) -> Self {
        Self {
            root: desk.view.cursor.root,
            epoch: desk.view.cursor.epoch,
            user: desk.user_id(),
            session: desk.session_id(),
            scope: desk.scope,
            chat: desk.conversation_id(),
            project: desk.agent_project().map(|p| p.selection),
        }
    }
}

/// The verified return belongs to this worker and this conversation only.
pub(in crate::desk) struct QuestionReply {
    origin: Origin,
    message: super::Message,
}

impl std::fmt::Debug for QuestionReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionReply").finish_non_exhaustive()
    }
}

impl Desk {
    /// Clear only the transient evidence before any checks for a new turn.
    /// The conversation, active worker, pending writes and their keys are unchanged.
    pub fn reset_turn_progress(&mut self) {
        self.question = super::QuestionProgress::NotSent;
        self.question_reply = None;
    }

    /// An authenticated final reply from this attempt, even if a later draft
    /// failed. Never search a transcript by prompt to identify a reply.
    pub fn question_reply(&self) -> Option<&super::Message> {
        let reply = self.question_reply.as_ref()?;
        (reply.origin == Origin::capture(self)).then_some(&reply.message)
    }

    pub(super) fn remember_reply(&mut self, message: super::Message) {
        self.question_reply = Some(Arc::new(QuestionReply {
            origin: Origin::capture(self),
            message,
        }));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentApproval {
    pub id: u64,
    pub name: String,
    pub detail: String,
}

#[derive(Default, Debug)]
struct State {
    dialogue: dialogue::Dialogue,
    origin: Option<Origin>,
    stopped: bool,
    sent: bool,
    request: Option<AgentApproval>,
    answer: Option<bool>,
}

#[derive(Default, Clone, Debug)]
pub(in crate::desk) struct Control(Arc<Mutex<State>>);

pub(super) struct Turn(Control);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.0.0.lock().expect("turn");
        let mut dialogue = std::mem::take(&mut state.dialogue);
        dialogue.finish();
        *state = State {
            dialogue,
            ..State::default()
        };
    }
}

impl Control {
    fn start(&self, origin: Origin) -> Result<Turn> {
        let mut state = self.0.lock().expect("turn");
        ensure!(state.origin.is_none(), "当前对话正在回复");
        state.dialogue = dialogue::Dialogue::default();
        state.origin = Some(origin);
        Ok(Turn(self.clone()))
    }
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(super) fn mark_sent(&self) {
        self.0.lock().expect("turn").sent = true;
    }

    pub(super) fn sent(&self) -> bool {
        self.0.lock().expect("turn").sent
    }

    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            !self.0.lock().expect("turn").stopped,
            "已停止本轮。已运行的工具可能已产生结果，请先核对。"
        );
        Ok(())
    }
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(super) fn ask(&self, name: &str, detail: &str) -> Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut state = self.0.lock().expect("turn");
        ensure!(
            state.origin.is_some()
                && !state.stopped
                && state.request.is_none()
                && !state.dialogue.waiting()
                && state.answer.is_none(),
            "工具请求已失效"
        );
        state.request = Some(AgentApproval {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            name: name.into(),
            detail: detail.into(),
        });
        Ok(())
    }
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(super) fn decision(&self) -> Option<bool> {
        self.0.lock().expect("turn").answer.take()
    }
}

impl Desk {
    pub(super) fn start_turn(&self) -> Result<Turn> {
        self.turn.start(Origin::capture(self))
    }

    pub(in crate::desk) fn current_turn(&self) -> bool {
        let state = self.turn.0.lock().expect("turn");
        !state.stopped && state.origin == Some(Origin::capture(self))
    }
    pub fn agent_running(&self) -> bool {
        self.turn.0.lock().expect("turn").origin.is_some()
    }
    pub fn agent_approval(&self) -> Option<AgentApproval> {
        let state = self.turn.0.lock().expect("turn");
        if state.origin != Some(Origin::capture(self)) {
            return None;
        }
        state.request.clone()
    }
    pub fn answer_agent(&self, id: u64, allow: bool) -> bool {
        let mut state = self.turn.0.lock().expect("turn");
        if state.origin != Some(Origin::capture(self))
            || state.stopped
            || state.request.as_ref().is_none_or(|r| r.id != id)
        {
            return false;
        }
        state.request = None;
        state.answer = Some(allow);
        true
    }
    pub fn cancel_agent(&self) -> bool {
        let mut state = self.turn.0.lock().expect("turn");
        if state.origin != Some(Origin::capture(self)) || state.stopped {
            return false;
        }
        state.stopped = true;
        state.dialogue.finish();
        state.request = None;
        state.answer = None;
        true
    }
}

#[test]
#[cfg(all(target_os = "linux", feature = "native-agent"))]
fn replies_are_single_use_and_never_cross_turns() -> Result<()> {
    let control = Control::default();
    let origin = Origin {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        user: Id::new_v4(),
        session: None,
        scope: Id::new_v4(),
        chat: Id::new_v4(),
        project: None,
    };
    let turn = control.start(origin)?;
    assert!(control.start(origin).is_err());
    control.ask("read", "file")?;
    let id = control.0.lock().unwrap().request.as_ref().unwrap().id;
    drop(turn);
    let _turn = control.start(origin)?;
    assert!(control.decision().is_none());
    control.ask("read", "file")?;
    assert_ne!(id, control.0.lock().unwrap().request.as_ref().unwrap().id);
    Ok(())
}
