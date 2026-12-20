//! Direct completion and reopening share one request path across the keyboard,
//! buttons, history and chat. Receipt recovery can only issue reads.
use super::*;
use crate::{ClientError, DailyAction, ItemId, Pending, Receipt, SubmitOutcome};
use mcbtodo_domain::workspace::Cursor;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
struct Intent {
    action: Action,
    direction: Option<Direction>,
    history: Vec<HistoryEntry>,
}

#[derive(Default, Clone, Debug)]
pub(super) struct Completion {
    pending: VecDeque<Pending>,
    // Restart recovery has no original intent, so it cannot replay the action
    // or insert a synthetic step into a different window's undo history.
    intent: Option<Intent>,
    saved: Option<(Receipt, Option<Direction>)>,
    notice: Option<String>,
}

impl Desk {
    /// Submit against the exact board on which the work was selected.
    /// Check pending_completion and completion_needs_refresh after success.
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

    /// The only safe next step for an uncertain delivery is a receipt lookup.
    pub fn pending_completion(&self) -> Option<Pending> {
        self.completion.pending.front().copied()
    }

    /// The service has acknowledged the edit. Only the view needs to be read.
    pub fn completion_needs_refresh(&self) -> bool {
        self.completion.saved.is_some()
    }

    /// Includes background reconciliation without adding messages to a chat.
    pub fn completion_notice(&self) -> Option<&str> {
        self.completion.notice.as_deref()
    }

    pub(super) fn restore_completions(&mut self) {
        #[cfg(feature = "host")]
        if self.frontend == Frontend::Desktop
            && let Some(paths) = &self.paths
        {
            match self
                .sdk_session()
                .and_then(|s| recovery::load(paths, s.context))
            {
                Ok(pending) if !pending.is_empty() => {
                    self.completion.pending = pending.into();
                    self.completion.notice = Some("正在核对上次操作的回执，请勿重复提交。".into());
                }
                Ok(_) => {}
                Err(_) => {
                    self.completion.notice =
                        Some("无法读取本机待核对记录，请先检查设备状态。".into())
                }
            }
        }
    }

    fn forget_completion(&self, _pending: &Pending) -> Result<()> {
        #[cfg(feature = "host")]
        if self.frontend == Frontend::Desktop
            && let Some(paths) = &self.paths
        {
            recovery::forget(paths, _pending)?;
        }
        Ok(())
    }

    pub(super) fn submit_completion(
        &mut self,
        action: Action,
        direction: Option<Direction>,
    ) -> Result<()> {
        ensure!(
            self.pending_completion().is_none(),
            "正在核对上次操作，请勿重复提交"
        );
        ensure!(!self.completion_needs_refresh(), "已保存，请先刷新工作台");
        let edit = match &action {
            Action::Done { items } if items.len() == 1 => DailyAction::Complete(ItemId(items[0])),
            Action::Reopen { items } if items.len() == 1 => DailyAction::Reopen(ItemId(items[0])),
            _ => bail!(ClientError::InvalidRequest),
        };
        let session = self.sdk_session()?;
        let base = session.cursor(self.view.cursor.clone(), Some(self.zone))?;
        let prepared = session.prepare_daily(&base, self.zone, [edit])?;
        let pending = prepared.pending();
        #[cfg(feature = "host")]
        if self.frontend == Frontend::Desktop
            && let Some(paths) = &self.paths
        {
            recovery::remember(paths, &pending)
                .context("无法记录待核对请求，尚未提交。请检查本机状态目录")?;
        }
        self.cancel();
        let result = session.submit(&prepared);
        let cleanup = matches!(result, SubmitOutcome::OutcomeUnknown { .. })
            || self.forget_completion(&pending).is_ok();
        match result {
            SubmitOutcome::Acknowledged(receipt) => {
                self.accept_completion(receipt, Some((action, direction)));
                // A failed read never downgrades an acknowledged write.
                let _ = self.refresh();
            }
            SubmitOutcome::OutcomeUnknown { .. } => {
                self.completion.intent = Some(Intent {
                    action,
                    direction,
                    history: self.history(),
                });
                self.completion.pending.push_back(pending);
                self.completion.notice =
                    Some(format!("正在核对请求 {}，请勿重复提交。", pending.id()));
            }
            SubmitOutcome::Review(_) => bail!("请通过计划复核多项变更"),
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
        let notice = self.completion.notice.get_or_insert_default();
        if !cleanup {
            notice.push_str(" 本机待核对记录清理失败，下次打开时将再次核对回执。");
        }
        let feedback = notice.clone();
        self.say(feedback);
        Ok(())
    }

    // Bound the work per poll. Other windows may be submitting at the same
    // time, so a missing receipt never proves that a request failed.
    pub(super) fn reconcile_completion(&mut self) -> Result<bool> {
        if self.completion_needs_refresh() {
            return Ok(false);
        }
        let Some(pending) = self.pending_completion() else {
            return Ok(false);
        };
        let receipt = match self.sdk_session()?.reconcile(&pending) {
            Ok(receipt) => receipt,
            Err(ClientError::ReceiptUnavailable) => {
                // A second window may have observed a pre-send marker that
                // the issuing window has since retired following a rejection.
                #[cfg(feature = "host")]
                if self.frontend == Frontend::Desktop
                    && let Some(paths) = &self.paths
                    && !recovery::load(paths, pending.context)?.contains(&pending)
                {
                    self.completion.pending.pop_front();
                    self.completion.intent = None;
                    self.completion.notice = Some("其他窗口已结束核对，请查看最新工作台。".into());
                    return Ok(true);
                }
                self.completion.pending.rotate_left(1);
                return Ok(false);
            }
            Err(reason) => return Err(reason.into()),
        };
        self.accept_reconciled(pending, receipt);
        Ok(true)
    }

    /// Only after explicit manual review. Recheck the live board and the exact
    /// marker, never treating a missing receipt as a failed write or retrying it.
    pub fn dismiss_completion(&mut self, pending: Pending) -> Result<()> {
        ensure!(
            self.pending_completion() == Some(pending) && !self.completion_needs_refresh(),
            "待核对请求已变化，请重新查看"
        );
        self.refresh()?;
        match self.sdk_session()?.reconcile(&pending) {
            Ok(receipt) => {
                self.accept_reconciled(pending, receipt);
                let _ = self.refresh();
            }
            Err(ClientError::ReceiptUnavailable) => {
                self.forget_completion(&pending)?;
                self.completion.pending.pop_front();
                self.completion.intent = None;
                self.completion.notice = Some("已停止核对，原请求仍可能生效。未重新提交。".into());
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn accept_reconciled(&mut self, pending: Pending, receipt: Receipt) {
        self.completion.pending.pop_front();
        let original = self
            .completion
            .intent
            .take()
            .filter(|intent| intent.history == self.history())
            .map(|intent| (intent.action, intent.direction));
        self.accept_completion(receipt, original);
        // A stale lookup record can only cause a future read.
        let _ = self.forget_completion(&pending);
    }

    fn accept_completion(
        &mut self,
        receipt: Receipt,
        original: Option<(Action, Option<Direction>)>,
    ) {
        let direction = original.as_ref().and_then(|(_, d)| *d);
        if let Some((action, _)) = original {
            if let (Some(commit), Some((item, rev))) = (receipt.commit(), receipt.event) {
                self.record_step(action, commit.0, (item.0, rev), None, direction);
            }
            self.focus = receipt
                .reopened()
                .first()
                .or(receipt.unlocked().first())
                .map(|id| id.0)
                .or(self.focus);
        }
        self.completion.notice = Some(
            if receipt.commit().is_some() {
                "已保存，视图待更新。"
            } else {
                "未发生变化，视图待更新。"
            }
            .into(),
        );
        self.completion.saved = Some((receipt, direction));
    }

    pub(super) fn finish_completion_refresh(&mut self) -> bool {
        let Some((r, _)) = &self.completion.saved else {
            return false;
        };
        if self.view.cursor.seq < r.cursor().sequence() {
            return false;
        }
        let (receipt, direction) = self.completion.saved.take().unwrap();
        let feedback = if receipt.commit().is_none() {
            "未发生变化。".into()
        } else if let Some(d) = direction {
            d.message().into()
        } else if !receipt.reopened().is_empty() {
            "已重新打开。".into()
        } else {
            self.completion_feedback(receipt.unlocked().iter().map(|item| item.0), "已完成。")
        };
        self.completion.notice = Some(feedback);
        true
    }
}
