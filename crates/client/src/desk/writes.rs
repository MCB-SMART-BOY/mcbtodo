//! Direct edits and resource changes share a submission path across keyboard,
//! buttons, history and chat. Receipt recovery can only issue reads.
use super::*;
use crate::{ClientError, Pending, Receipt, RequestId, SubmitOutcome};
use mcbtodo_domain::workspace::Cursor;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
struct Intent {
    action: Action,
    direction: Option<Direction>,
    history: Vec<HistoryEntry>,
}

/// A successful control dispatch may leave an outstanding read. No state
/// requires automatic resubmission of a business operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStatus {
    Ready,
    Pending(Pending),
    SavedAwaitingRefresh,
}

#[derive(Clone, Debug)]
struct Saved {
    sequence: Option<u64>,
    feedback: String,
    unlocked: Vec<Id>,
}

#[derive(Default, Clone, Debug)]
pub(super) struct Writes {
    pending: VecDeque<Pending>,
    // Restart recovery has no original intent, so it cannot replay the action
    // or insert a synthetic step into a different window's undo history.
    intent: Option<Intent>,
    saved: Option<Saved>,
    last_ack: Option<RequestId>,
    notice: Option<String>,
}

impl Desk {
    /// Submit against the exact board on which the work was selected.
    /// Check pending_write and write_needs_refresh after success.
    pub fn complete(&mut self, id: Id, seen: &Cursor) -> Result<()> {
        self.check_selected(id, seen)?;
        self.write(Action::Done { items: vec![id] })
    }

    pub fn reopen(&mut self, id: Id, seen: &Cursor) -> Result<()> {
        self.check_selected(id, seen)?;
        self.write(Action::Reopen { items: vec![id] })
    }

    fn check_selected(&self, id: Id, seen: &Cursor) -> Result<()> {
        ensure!(
            seen == &self.view.cursor && self.chosen()?.item.id == id,
            "工作或选择已变化，请核对后重试"
        );
        Ok(())
    }

    pub fn write_status(&self) -> WriteStatus {
        if self.write_needs_refresh() {
            WriteStatus::SavedAwaitingRefresh
        } else if let Some(pending) = self.pending_write() {
            WriteStatus::Pending(pending)
        } else {
            WriteStatus::Ready
        }
    }

    pub(super) fn check_write_ready(&self) -> Result<()> {
        match self.write_status() {
            WriteStatus::Ready => Ok(()),
            WriteStatus::Pending(p) => bail!("正在核对请求 {}，请勿重复提交", p.id()),
            WriteStatus::SavedAwaitingRefresh => bail!("已保存，请先刷新工作台"),
        }
    }

    /// The only safe next step for an uncertain delivery is a receipt lookup.
    pub fn pending_write(&self) -> Option<Pending> {
        self.writes.pending.front().copied()
    }

    /// The service has acknowledged the edit. Only the view needs to be read.
    pub fn write_needs_refresh(&self) -> bool {
        self.writes.saved.is_some()
    }

    /// Last confirmed receipt in this window and scope. A manual dismissal
    /// never fabricates an acknowledgement for an uncertain delivery.
    pub fn last_acknowledged_write(&self) -> Option<RequestId> {
        self.writes.last_ack
    }

    /// Includes background reconciliation without adding messages to a chat.
    pub fn write_notice(&self) -> Option<&str> {
        self.writes.notice.as_deref()
    }

    pub(super) fn restore_writes(&mut self) {
        #[cfg(feature = "host")]
        if let Some(paths) = &self.paths {
            match self
                .sdk_session()
                .and_then(|s| self.frontend.load(paths, s.context))
            {
                Ok(pending) if !pending.is_empty() => {
                    self.writes.pending = pending.into();
                    self.writes.notice = Some("正在核对上次操作的回执，请勿重复提交。".into());
                }
                Ok(_) => {}
                Err(_) => {
                    self.writes.notice = Some("无法读取本机待核对记录，请先检查设备状态。".into())
                }
            }
        }
    }

    fn forget_write(&self, _pending: &Pending) -> Result<()> {
        #[cfg(feature = "host")]
        if let Some(paths) = &self.paths {
            self.frontend.forget(paths, _pending)?;
        }
        Ok(())
    }

    pub(super) fn perform(&mut self, action: Action, direction: Option<Direction>) -> Result<()> {
        let session = self.sdk_session()?;
        let base = session.cursor(self.view.cursor.clone(), Some(self.zone))?;
        let prepared = session.prepare_action(&base, self.zone, action.clone())?;
        self.dispatch_write(prepared.pending(), Some((action, direction)), || {
            session.submit(&prepared)
        })
    }

    pub(super) fn manage_edit(&mut self, base: Cursor, edit: Management) -> Result<()> {
        ensure!(base == self.view.cursor, "工作区已更新，请重新核对改动");
        if let Management::Batch(actions) = &edit {
            ensure!(
                !actions.is_empty()
                    && actions.iter().all(|a| matches!(
                        a,
                        Action::Scope { .. }
                            | Action::Project { .. }
                            | Action::Collect { .. }
                            | Action::Remove { .. }
                            | Action::Move { .. }
                            | Action::Put { .. }
                            | Action::Link { .. }
                    )),
                ClientError::InvalidRequest
            );
        }
        let session = self.sdk_session()?;
        let request_id = Id::new_v4();
        let pending = Pending {
            input: Pending::source(session.client.input())?,
            id: RequestId(request_id),
            context: session.context,
        };
        let command = Command::Manage {
            request_id,
            base: base.clone(),
            edit,
        };
        self.dispatch_write(pending, None, || {
            session.send_write(&base, pending, command, None)
        })
    }

    fn dispatch_write(
        &mut self,
        pending: Pending,
        original: Option<(Action, Option<Direction>)>,
        send: impl FnOnce() -> SubmitOutcome,
    ) -> Result<()> {
        self.check_write_ready()?;
        let original_is_daily = original.is_some();
        #[cfg(feature = "host")]
        if let Some(paths) = &self.paths {
            self.frontend
                .remember(paths, &pending)
                .context("无法记录待核对请求，尚未提交。请检查本机状态目录")?;
        }
        self.cancel();
        let result = send();
        let cleanup = matches!(result, SubmitOutcome::OutcomeUnknown { .. })
            || self.forget_write(&pending).is_ok();
        match result {
            SubmitOutcome::Acknowledged(receipt) => {
                self.accept_write(receipt, original);
                // A failed read never downgrades an acknowledged write.
                let _ = self.refresh();
            }
            SubmitOutcome::OutcomeUnknown { .. } => {
                self.writes.intent = original.map(|(action, direction)| Intent {
                    action,
                    direction,
                    history: self.history(),
                });
                self.writes.pending.push_back(pending);
                self.writes.notice = Some(format!("正在核对请求 {}，请勿重复提交。", pending.id()));
            }
            SubmitOutcome::Review(review) => {
                if self.user.as_ref().is_some_and(|u| !u.owner) {
                    let identity = self.identity()?;
                    ensure!(
                        identity.rights.contains(&Right::Draft),
                        "时段已被占用，未提交。请调整时间或由有 draft 权限的 User 创建计划。"
                    );
                }
                let edit = review.raw.schedule.context("请通过计划复核多项变更")?;
                if let Some((_, Some(direction))) = original {
                    return self.review_replay("时间冲突", vec![edit], direction);
                }
                self.change(PlanRequest::Draft {
                    source: "时间冲突".into(),
                    edits: vec![edit],
                })?;
                self.drafting = false;
                if self.write_needs_refresh() {
                    return Ok(());
                }
                return self.execute(DeskAction::Review);
            }
            SubmitOutcome::Rejected(ClientError::PermissionDenied)
                if self.frontend == Frontend::Shell =>
            {
                return Err(anyhow::Error::new(ClientError::PermissionDenied)
                    .context("permission denied · 当前范围没有写入权限"));
            }
            SubmitOutcome::NotSent(reason) | SubmitOutcome::Rejected(reason) => {
                return Err(reason.into());
            }
        }
        let notice = self.writes.notice.get_or_insert_default();
        if !cleanup {
            notice.push_str(" 本机待核对记录清理失败，下次打开时将再次核对回执。");
        }
        if original_is_daily {
            let feedback = notice.clone();
            self.say(feedback);
        }
        Ok(())
    }

    // Bound the work per poll. Other windows may be submitting at the same
    // time, so a missing receipt never proves that a request failed.
    pub(super) fn reconcile_write(&mut self) -> Result<bool> {
        if self.write_needs_refresh() {
            return Ok(false);
        }
        let Some(pending) = self.pending_write() else {
            return Ok(false);
        };
        let receipt = match self.sdk_session()?.reconcile(&pending) {
            Ok(receipt) => receipt,
            Err(ClientError::ReceiptUnavailable) => {
                // A second window may have observed a pre-send marker that
                // the issuing window has since retired following a rejection.
                #[cfg(feature = "host")]
                if let Some(paths) = &self.paths
                    && !self
                        .frontend
                        .load(paths, pending.context)?
                        .contains(&pending)
                {
                    self.writes.pending.pop_front();
                    self.writes.intent = None;
                    self.writes.notice = Some("其他窗口已结束核对，请查看最新工作台。".into());
                    return Ok(true);
                }
                self.writes.pending.rotate_left(1);
                return Ok(false);
            }
            Err(reason) => return Err(reason.into()),
        };
        self.accept_reconciled(pending, receipt);
        Ok(true)
    }

    /// Only after explicit manual review. Recheck the live board and the exact
    /// marker, never treating a missing receipt as a failed write or retrying it.
    pub fn dismiss_write(&mut self, pending: Pending) -> Result<()> {
        ensure!(
            self.pending_write() == Some(pending) && !self.write_needs_refresh(),
            "待核对请求已变化，请重新查看"
        );
        self.refresh()?;
        match self.sdk_session()?.reconcile(&pending) {
            Ok(receipt) => {
                self.accept_reconciled(pending, receipt);
                let _ = self.refresh();
            }
            Err(ClientError::ReceiptUnavailable) => {
                self.forget_write(&pending)?;
                self.writes.pending.pop_front();
                self.writes.intent = None;
                self.writes.notice = Some("已停止核对，原请求仍可能生效。未重新提交。".into());
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn accept_reconciled(&mut self, pending: Pending, receipt: Receipt) {
        self.writes.pending.pop_front();
        let original = self
            .writes
            .intent
            .take()
            .filter(|intent| intent.history == self.history())
            .map(|intent| (intent.action, intent.direction));
        self.accept_write(receipt, original);
        // A stale lookup record can only cause a future read.
        let _ = self.forget_write(&pending);
    }

    fn accept_write(&mut self, receipt: Receipt, original: Option<(Action, Option<Direction>)>) {
        self.writes.last_ack = Some(receipt.id());
        let r = *receipt.raw;
        let mut feedback = if !r.created.is_empty()
            && matches!(
                r.effect,
                Some(mcbtodo_domain::workspace::access::Effect::Direct { .. })
            ) {
            "已添加工作。"
        } else if !r.reopened.is_empty() {
            "已重新打开。"
        } else if !r.completed.is_empty() {
            "已完成。"
        } else {
            "已保存。"
        };
        let mut show_unlocked = true;
        if let Some((action, direction)) = original {
            feedback = match (&action, direction) {
                (_, Some(d)) => d.message(),
                (Action::Edit { .. }, _) => "已更新标题。",
                (Action::Due { due: Some(_), .. }, _) => "已设置截止日期。",
                (Action::Due { due: None, .. }, _) => "已取消截止日期。",
                (Action::Schedule { block: Some(_), .. }, _) => "已更新安排。",
                (Action::Schedule { block: None, .. }, _) => "已取消排期。",
                (Action::Undo { .. }, _) => "已撤回。",
                _ => feedback,
            };
            if let Some(commit) = r.commit {
                self.record_direct(action, commit, &r, direction);
            }
            self.focus = r
                .created
                .first()
                .or(r.reopened.first())
                .or(r.unlocked.first())
                .copied()
                .or(self.focus);
            show_unlocked = direction.is_none();
        }
        let feedback = if r.commit.is_none() {
            "未发生变化。"
        } else {
            feedback
        };
        self.await_refresh(
            Some(r.cursor.seq),
            feedback,
            if show_unlocked { r.unlocked } else { vec![] },
        );
    }

    fn await_refresh(&mut self, sequence: Option<u64>, feedback: &str, unlocked: Vec<Id>) {
        self.writes.notice = Some(format!("{feedback}视图待更新。"));
        self.writes.saved = Some(Saved {
            sequence,
            feedback: feedback.into(),
            unlocked,
        });
    }

    pub(super) fn refresh_after_plan(&mut self, feedback: &str) {
        self.await_refresh(None, feedback, vec![]);
        // A valid plan response is itself an acknowledgement. Board refresh
        // failures leave the confirmed plan in place and only defer the read.
        let _ = self.refresh();
    }

    pub(super) fn finish_write_refresh(&mut self) -> bool {
        let Some(saved) = &self.writes.saved else {
            return false;
        };
        if saved.sequence.is_some_and(|seq| self.view.cursor.seq < seq) {
            return false;
        }
        let Saved {
            feedback, unlocked, ..
        } = self.writes.saved.take().unwrap();
        self.writes.notice = Some(self.completion_feedback(unlocked.into_iter(), &feedback));
        true
    }
}
