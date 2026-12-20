//! Shared by a foreground window and its single in-flight background turn.
use super::Desk;
use anyhow::{Result, ensure};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentApproval {
    pub id: u64,
    pub name: String,
    pub detail: String,
}

#[derive(Default, Debug)]
struct State {
    active: bool,
    stopped: bool,
    request: Option<AgentApproval>,
    answer: Option<bool>,
}

#[derive(Default, Clone, Debug)]
pub(in crate::desk) struct Control(Arc<Mutex<State>>);

pub(super) struct Turn(Control);

impl Drop for Turn {
    fn drop(&mut self) {
        *self.0.0.lock().expect("turn") = State::default();
    }
}

impl Control {
    pub(super) fn start(&self) -> Result<Turn> {
        let mut state = self.0.lock().expect("turn");
        ensure!(!state.active, "当前对话正在回复");
        state.active = true;
        Ok(Turn(self.clone()))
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
            state.active && !state.stopped && state.request.is_none() && state.answer.is_none(),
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
    pub fn agent_running(&self) -> bool {
        self.turn.0.lock().expect("turn").active
    }
    pub fn agent_approval(&self) -> Option<AgentApproval> {
        self.turn.0.lock().expect("turn").request.clone()
    }
    pub fn answer_agent(&self, id: u64, allow: bool) -> bool {
        let mut state = self.turn.0.lock().expect("turn");
        if state.stopped || state.request.as_ref().is_none_or(|r| r.id != id) {
            return false;
        }
        state.request = None;
        state.answer = Some(allow);
        true
    }
    pub fn cancel_agent(&self) -> bool {
        let mut state = self.turn.0.lock().expect("turn");
        if !state.active || state.stopped {
            return false;
        }
        state.stopped = true;
        state.request = None;
        state.answer = None;
        true
    }
    pub fn retry_prompt(&self) -> Option<String> {
        let mut messages = self.messages.iter().rev();
        while let Some(reply) = messages.next() {
            if reply.user {
                continue;
            }
            let Some(question) = messages.find(|m| m.user) else {
                break;
            };
            match super::split(question.text.trim()).0 {
                "/agent" => continue,
                "/ask" if reply.actor.is_some() && reply.text.starts_with("本轮未完成 · ") => {
                    return Some(question.text.clone());
                }
                _ => break,
            }
        }
        None
    }
}

#[test]
#[cfg(all(target_os = "linux", feature = "native-agent"))]
fn replies_are_single_use_and_never_cross_turns() -> Result<()> {
    let control = Control::default();
    let turn = control.start()?;
    assert!(control.start().is_err());
    control.ask("read", "file")?;
    let id = control.0.lock().unwrap().request.as_ref().unwrap().id;
    drop(turn);
    let _turn = control.start()?;
    assert!(control.decision().is_none());
    control.ask("read", "file")?;
    assert_ne!(id, control.0.lock().unwrap().request.as_ref().unwrap().id);
    Ok(())
}
