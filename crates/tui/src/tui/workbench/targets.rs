//! New and appended plan rows bind the resolved work UUID and revision.
//! Refreshing summaries never replaces a draft, proof or open form.
use super::*;
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Summaries {
    pending: Option<Receiver<Result<Vec<PlanSummary>>>>,
    checked: Option<Instant>,
}
impl Panel {
    pub(in crate::tui) fn poll_plans(&mut self, paths: &WorkspacePaths) -> bool {
        if !self.on_board() {
            return false;
        }
        let state = &mut self.refresh;
        if let Some(receiver) = &state.pending {
            let result = match receiver.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("计划读取已中断")),
            };
            state.checked = Some(Instant::now());
            state.pending = None;
            match result {
                Ok(plans) => {
                    if self.plans == plans {
                        return false;
                    }
                    self.plans = plans;
                }
                Err(_) => self.changed = true,
            }
            return true;
        }
        if state.checked.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(3) {
            return false;
        }
        let paths = paths.clone();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("markdown-plans".into())
            .spawn(move || {
                let _ = tx.send(daemon_client::plans(&paths));
            })
            .is_ok()
        {
            state.pending = Some(rx);
        } else {
            state.checked = Some(Instant::now());
            self.changed = true;
            return true;
        }
        false
    }
    pub(in crate::tui) fn input_open(&self) -> bool {
        self.target.is_some() || self.input.is_some()
    }
    pub(in crate::tui) fn paste(&mut self, text: &str) {
        if text.chars().any(char::is_control) {
            return;
        }
        if let Some(value) = self
            .target
            .as_mut()
            .or_else(|| self.input.as_mut().map(|i| &mut i.value))
            && value.len() + text.len() <= 8192
        {
            value.push_str(text);
        }
    }
    pub(super) fn target(
        &mut self,
        paths: &WorkspacePaths,
        id: Id,
        revision: Option<&str>,
    ) -> Result<()> {
        let (item, rev, _) = daemon_client::edit_target(paths, id)?;
        ensure!(
            item.id == id && revision.is_none_or(|r| r == rev),
            "工作已更新，请重新选择"
        );
        self.target = None;
        self.page = Page::Board;
        self.input = Some(Input {
            title: format!("{} · {}", item.title, id),
            value: String::new(),
            edit: Edit::Schedule {
                target: id.to_string(),
                revision: Some(rev),
                start: String::new(),
                end: String::new(),
                replace: None,
                preview: false,
            },
        });
        self.viewport = Default::default();
        Ok(())
    }
    pub(super) fn adjacent(&self, older: bool) -> Option<Id> {
        let active = self.plan.as_ref().map(|p| p.id)?;
        let i = self.plans.iter().position(|p| p.id == active)?;
        let next = if older { i + 1 } else { i.checked_sub(1)? };
        self.plans.get(next).map(|plan| plan.id)
    }
}
