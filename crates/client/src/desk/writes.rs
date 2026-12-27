//! Direct edits and resource changes share a submission path across keyboard,
//! buttons, history and chat. Receipt recovery can only issue reads.
use super::*;
use crate::{
    ClientError, Pending, Receipt, RequestId, SubmitOutcome,
    workspace::{Phase, WorkspaceError},
};
use mcbtodo_domain::workspace::{Cursor, Request};
use std::collections::VecDeque;

#[cfg(all(test, target_os = "linux", feature = "host"))]
#[path = "write_tests.rs"]
mod write_tests;

#[derive(Clone, Debug)]
struct Intent {
    pending: Pending,
    direct: Option<(Action, Option<Direction>)>,
    history: Vec<HistoryEntry>,
    reason: Option<ClientError>,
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
    // Scoped like daily writes, but there is no daily receipt for a plan.
    pub(super) unconfirmed_plans: std::collections::BTreeSet<Id>,
    pending: VecDeque<Pending>,
    // Restart recovery has no original intent, so it cannot replay the action
    // or insert a synthetic step into a different window's undo history.
    intent: Option<Intent>,
    saved: Option<Saved>,
    last_ack: Option<RequestId>,
    notice: Option<String>,
    cleanup_failed: bool,
}

impl Writes {
    fn retire(&mut self, pending: Pending) -> Option<Intent> {
        self.pending.pop_front();
        self.intent.take_if(|intent| intent.pending == pending)
    }
}

impl Desk {
    /// Submit against the exact board on which the work was selected.
    /// Check pending_write and write_needs_refresh after success.
    pub fn complete(&mut self, id: Id, seen: &Cursor) -> Result<()> {
        self.check_selected(id, seen)?;
        self.write(Action::Done { items: vec![id] })
    }

    /// Replace all appointments on the selected task at its exact observed cursor.
    pub fn set_segments(
        &mut self,
        id: Id,
        seen: &Cursor,
        blocks: Vec<mcbtodo_domain::workspace::TimeBlock>,
    ) -> Result<()> {
        self.check_selected(id, seen)?;
        ensure!(self.can_write_work(), ClientError::PermissionDenied);
        ensure!(!self.drafting, "草拟期间请明确选择一个时段加入计划。");
        self.write(Action::Segments { id, blocks })
    }

    pub fn reopen(&mut self, id: Id, seen: &Cursor) -> Result<()> {
        self.check_selected(id, seen)?;
        self.write(Action::Reopen { items: vec![id] })
    }

    /// Update labels for one visible item. This never issues account grants.
    pub fn assign_work(&mut self, id: Id, assignment: Assignment) -> Result<()> {
        self.execution_write(vec![Action::Assign { id, assignment }])
    }

    /// Submit all updates at one board revision. Check write_status() before
    /// dispatching any corresponding external work or retrying a lost reply.
    pub fn update_runs(&mut self, updates: Vec<RunUpdate>) -> Result<()> {
        self.execution_write(
            updates
                .into_iter()
                .map(|update| Action::Run { update })
                .collect(),
        )
    }

    fn execution_write(&mut self, actions: Vec<Action>) -> Result<()> {
        ensure!(self.can_write_work(), ClientError::PermissionDenied);
        let base = self.view.cursor.clone();
        self.submit_scoped(&base, |request_id| {
            Command::Work(Request {
                request_id,
                base: base.clone(),
                actions,
            })
        })
    }

    pub(super) fn check_selected(&self, id: Id, seen: &Cursor) -> Result<()> {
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

    /// Only the submitting window knows why its response was uncertain.
    /// Neither a restart nor a rotation through other markers invents a reason.
    pub fn pending_reason(&self) -> Option<ClientError> {
        let pending = self.pending_write()?;
        self.writes
            .intent
            .as_ref()
            .filter(|i| i.pending == pending)?
            .reason
    }

    /// A stale local marker may need another lookup. This never changes the
    /// service's acknowledgement or turns a rejection into an uncertain write.
    pub fn write_cleanup_failed(&self) -> bool {
        self.writes.cleanup_failed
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

    /// Capture a pending thought in this scope. Add and mark-inbox are one
    /// daily request, so a failed capture cannot leave an ordinary work item.
    pub fn capture_inbox(&mut self, scope: Id, seen: &Cursor, title: &str) -> Result<()> {
        self.capture_inbox_checked(scope, seen, title, |_, _| Ok(()))
    }

    /// Reserve the exact item and receipt lookup in a separate personal ledger.
    /// A failed reservation aborts before dispatch. As with capture_inbox,
    /// success can leave an uncertain write: inspect pending_write and only
    /// reconcile the original token. The reservation cannot alter the request.
    pub fn capture_inbox_checked(
        &mut self,
        scope: Id,
        seen: &Cursor,
        title: &str,
        reserve: impl FnOnce(Id, Pending) -> Result<()>,
    ) -> Result<()> {
        let title = title.trim();
        crate::daily::validate_title(title)?;
        let id = Id::new_v4();
        self.change_inbox(scope, seen, id, Some(title), |token| reserve(id, token))
    }

    /// Read only. A missing or mismatched receipt must not be treated as a
    /// failed creation or as permission to retry it.
    pub fn reconcile_inbox(&self, token: &Pending, work: Id) -> Result<()> {
        let receipt = self.sdk_session()?.reconcile(token)?;
        ensure!(
            receipt.commit().is_some() && receipt.created() == [crate::ItemId(work)],
            ClientError::InvalidResponse
        );
        Ok(())
    }

    /// File the existing item in place without assigning a time.
    pub fn file_inbox(&mut self, scope: Id, seen: &Cursor, id: Id) -> Result<()> {
        self.change_inbox(scope, seen, id, None, |_| Ok(()))?;
        self.focus_filed_work(id);
        Ok(())
    }

    /// The two actions share one cursor, request ID and durable receipt.
    /// A scheduling collision leaves the entry in the inbox for another try.
    pub fn schedule_inbox(
        &mut self,
        scope: Id,
        seen: &Cursor,
        id: Id,
        block: mcbtodo_domain::workspace::TimeBlock,
    ) -> Result<()> {
        use crate::{DailyAction, ItemId};
        self.check_inbox(scope, seen)?;
        let session = self.sdk_session()?;
        let base = session.cursor(seen.clone(), Some(self.zone))?;
        let item = ItemId(id);
        let prepared = session.prepare_daily(
            &base,
            self.zone,
            [
                DailyAction::Inbox {
                    item,
                    present: false,
                },
                DailyAction::Schedule {
                    item,
                    start: block.start,
                    end: block.end,
                },
            ],
        )?;
        self.dispatch_write(prepared.pending(), None, || session.submit(&prepared))?;
        self.focus_filed_work(id);
        Ok(())
    }

    fn focus_filed_work(&mut self, id: Id) {
        if self.write_status() == WriteStatus::Ready
            && self
                .view
                .rows
                .iter()
                .any(|r| r.item.id == id && !r.item.inbox)
        {
            self.focus = Some(id);
        }
    }

    fn check_inbox(&self, scope: Id, seen: &Cursor) -> Result<()> {
        ensure!(
            scope == self.scope && seen == &self.view.cursor,
            "范围或收件箱已变化，请刷新后重试"
        );
        ensure!(self.can_write_work(), ClientError::PermissionDenied);
        Ok(())
    }

    fn change_inbox(
        &mut self,
        scope: Id,
        seen: &Cursor,
        id: Id,
        title: Option<&str>,
        reserve: impl FnOnce(Pending) -> Result<()>,
    ) -> Result<()> {
        self.check_inbox(scope, seen)?;
        let mut actions = Vec::with_capacity(2);
        if let Some(title) = title {
            actions.push(Action::Add {
                id,
                home: scope,
                title: title.into(),
                requires: vec![],
            });
        }
        actions.push(Action::Inbox {
            id,
            present: title.is_some(),
        });
        let timezone = self.zone.name().into();
        self.submit_scoped_checked(seen, reserve, |request_id| Command::Daily {
            request: Request {
                request_id,
                base: seen.clone(),
                actions,
            },
            timezone,
            preview: false,
            confirm: None,
        })
    }

    pub(super) fn manage_edit(&mut self, base: Cursor, edit: Management) -> Result<()> {
        ensure!(base == self.view.cursor, "工作区已更新，请重新核对改动");
        if let Management::Batch(actions) = &edit {
            ensure!(
                !actions.is_empty() && actions.iter().all(Action::is_structural_edit),
                ClientError::InvalidRequest
            );
        }
        self.submit_scoped(&base, |request_id| Command::Manage {
            request_id,
            base: base.clone(),
            edit,
        })
    }

    fn submit_scoped(&mut self, base: &Cursor, command: impl FnOnce(Id) -> Command) -> Result<()> {
        self.submit_scoped_checked(base, |_| Ok(()), command)
    }

    fn submit_scoped_checked(
        &mut self,
        base: &Cursor,
        reserve: impl FnOnce(Pending) -> Result<()>,
        command: impl FnOnce(Id) -> Command,
    ) -> Result<()> {
        self.check_write_ready()?;
        let session = self.sdk_session()?;
        let request_id = Id::new_v4();
        let pending = Pending {
            input: Pending::source(session.client.input())?,
            id: RequestId(request_id),
            context: session.context,
        };
        let command = command(request_id);
        reserve(pending)?;
        self.dispatch_write(pending, None, || {
            session.send_write(base, pending, command, None)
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
                .map_err(|_| {
                    WorkspaceError::submission(pending, Phase::NotSent, ClientError::Unavailable)
                        .report()
                })
                .context("无法记录待核对请求，尚未提交。请检查本机状态目录")?;
        }
        self.cancel();
        let result = send();
        let intent = Intent {
            pending,
            direct: original,
            history: vec![],
            reason: None,
        };
        self.writes.cleanup_failed = !matches!(result, SubmitOutcome::OutcomeUnknown { .. })
            && self.forget_write(&pending).is_err();
        match result {
            SubmitOutcome::Acknowledged(receipt) => {
                self.accept_write(receipt, Some(intent));
                // A failed read never downgrades an acknowledged write.
                let _ = self.refresh();
            }
            SubmitOutcome::OutcomeUnknown { reason, .. } => {
                self.writes.intent = Some(Intent {
                    reason: Some(reason),
                    history: self.history(),
                    ..intent
                });
                self.writes.pending.push_back(pending);
                self.writes.notice = Some(format!("正在核对请求 {}，请勿重复提交。", pending.id()));
            }
            SubmitOutcome::Review(_) => {
                // A previous service may still require a review. Never
                // turn a direct edit into a shared draft or retry it.
                if !original_is_daily {
                    bail!("当前服务要求复核，收件未转换。请核对服务版本。");
                }
                bail!("当前服务要求复核，本次未提交。请核对服务版本。");
            }
            SubmitOutcome::NotSent(cause) => {
                return Err(WorkspaceError::submission(pending, Phase::NotSent, cause).report());
            }
            SubmitOutcome::Rejected(cause) => {
                return Err(WorkspaceError::submission(pending, Phase::Rejected, cause).report());
            }
        }
        let notice = self.writes.notice.get_or_insert_default();
        if self.writes.cleanup_failed && self.frontend != Frontend::Desktop {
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
                    self.writes.retire(pending);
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
                self.writes.retire(pending);
                self.writes.notice = Some("已停止核对，原请求仍可能生效。未重新提交。".into());
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn accept_reconciled(&mut self, pending: Pending, receipt: Receipt) {
        let intent = self
            .writes
            .retire(pending)
            .filter(|intent| intent.history == self.history());
        self.accept_write(receipt, intent);
        // A stale lookup record can only cause a future read.
        self.writes.cleanup_failed = self.forget_write(&pending).is_err();
    }

    fn accept_write(&mut self, receipt: Receipt, intent: Option<Intent>) {
        self.writes.last_ack = Some(receipt.id());
        let r = *receipt.raw;
        // A fresh edit forks this window's history even without an inverse.
        // Recovering another window's marker is only a receipt lookup.
        if r.commit.is_some()
            && intent
                .as_ref()
                .is_some_and(|i| !matches!(i.direct, Some((_, Some(_)))))
        {
            self.history.discard_redo();
        }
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
        if let Some((action, direction)) = intent.and_then(|i| i.direct) {
            feedback = match (&action, direction) {
                (_, Some(d)) => d.message(),
                (Action::Edit { .. }, _) => "已更新标题。",
                (Action::Due { due: Some(_), .. }, _) => "已设置截止日期。",
                (Action::Due { due: None, .. }, _) => "已取消截止日期。",
                (Action::Segments { .. }, _) => "已更新分段排期。",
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
