//! Fixed-item execution, checked on the same resident queue as the commit.
//! A named writer's other powers are deliberately absent from these commands.
use super::*;
use mcbtodo_domain::workspace::{Performer, RunStatus, RunUpdate};

impl Resident {
    pub(super) fn assigned_status(&self, item: Id) -> Result<AssignedRunStatus> {
        let actor = self.actor().context(FailureCode::Authentication)?;
        let session = actor.session.context(FailureCode::PermissionDenied)?;
        let state = self.workspace.current()?;
        let executor = Performer::Member(actor.user);
        let work = state
            .item(item)
            .filter(|w| {
                w.home == actor.scope && w.execution.assignment.executor.as_ref() == Some(&executor)
            })
            .context(FailureCode::PermissionDenied)?;
        let last = work.execution.runs.last();
        let ready = state.ready(item);
        let run = last
            .filter(|r| {
                r.status == RunStatus::Running
                    && r.executor == executor
                    && r.started_by == actor.user
            })
            .map(|r| r.id);
        Ok(AssignedRunStatus {
            item,
            session,
            user: actor.user,
            scope: actor.scope,
            base: self.workspace.head().clone(),
            ready,
            can_start: ready
                && last.is_none_or(|r| {
                    !matches!(r.status, RunStatus::Running | RunStatus::PendingReview)
                }),
            can_finish: run.is_some(),
            run,
        })
    }

    pub(super) fn assigned_receipt(
        &self,
        item: Id,
        request_id: Id,
        run: Id,
        operation: RunOperation,
    ) -> Result<Option<RunReceipt>> {
        let current = self.assigned_status(item)?;
        Ok(self
            .workspace
            .receipt(request_id)?
            .filter(|r| {
                self.owns_receipt(r)
                    && r.request_id == request_id
                    && r.cursor.root == current.base.root
                    && r.cursor.epoch == current.base.epoch
            })
            .and_then(project)
            .filter(|r| (r.item, r.run, r.operation) == (item, run, operation)))
    }

    pub(super) fn submit_run(
        &mut self,
        item: Id,
        base: Cursor,
        request_id: Id,
        run: Id,
        action: AssignedRun,
    ) -> Result<Reply> {
        let current = self.assigned_status(item)?;
        if (current.base.root, current.base.epoch) != (base.root, base.epoch) {
            return Err(FailureCode::RootChanged.into());
        }
        if current.base != base {
            return Err(FailureCode::Conflict).context(FailureReason::StaleVersion);
        }
        // The server supplies the instant. Resolve lost responses through
        // RunReceipt, never by rebuilding the command with a different time.
        let at = chrono::Utc::now();
        let update = match action {
            AssignedRun::Start if current.can_start => RunUpdate::Start {
                item,
                run,
                executor: Performer::Member(current.user),
                at,
            },
            AssignedRun::Finish { success, result } if current.run == Some(run) => {
                RunUpdate::Finish {
                    item,
                    run,
                    at,
                    success,
                    result,
                }
            }
            AssignedRun::Stop { reason } if current.run == Some(run) => RunUpdate::Stop {
                item,
                run,
                at,
                reason,
            },
            _ => return Err(FailureCode::Conflict.into()),
        };
        let request = Request {
            base,
            request_id,
            actions: vec![Action::Run { update }],
        };
        self.check_work(Some(current.scope), &request)?;
        // Do not turn a missing projection after COMMIT into a rejection.
        Ok(Reply::RunReceipt(project(self.submit(&request)?)))
    }
}

fn project(receipt: Receipt) -> Option<RunReceipt> {
    let Effect::Run {
        item,
        run,
        operation,
        status,
    } = receipt.effect?
    else {
        return None;
    };
    Some(RunReceipt {
        item,
        run,
        operation,
        status,
        request_id: receipt.request_id,
        commit: receipt.commit?,
        cursor: receipt.cursor,
    })
}
