//! One online, named member and one assignment. The resident rechecks
//! rights, assignment and the original transition on every operation.
use super::{
    AssignedRun, AssignedRunStatus, Command, Cursor, Id, Reply, RunOperation, RunReceipt,
    Workspace, WorkspaceError,
};
use crate::{ClientError, session::Context};
use anyhow::Result;

impl Workspace {
    fn member(&self, error: WorkspaceError) -> Result<Context> {
        let Some(session) = self.route.online().filter(|session| {
            self.scope == Some(session.context.scope.0)
                && session.context.session.is_some()
                && !session.client.capabilities().identity().is_owner()
        }) else {
            return Err(error.not_sent(ClientError::PermissionDenied).report());
        };
        Ok(session.context)
    }

    /// Fetch only the assigned member's current execution options.
    pub fn run_status(&mut self, item: Id) -> Result<AssignedRunStatus> {
        let command = Command::RunStatus { item };
        let failure = WorkspaceError::invalid(&command, self.scope);
        let member = self.member(failure)?;
        match self.call(command)? {
            Reply::RunStatus(status) if valid_status(&status, member, item) => Ok(*status),
            _ => Err(failure.report()),
        }
    }

    /// Make exactly one attempt. Save the complete request identity before
    /// calling. A lost or mismatched reply requires run_receipt, never replay.
    pub fn submit_run(
        mut self,
        item: Id,
        base: Cursor,
        request_id: Id,
        run: Id,
        action: AssignedRun,
    ) -> Result<RunReceipt> {
        let operation = action.operation();
        let status = action.status();
        let seq = base.seq;
        let command = Command::SubmitRun {
            item,
            base,
            request_id,
            run,
            action,
        };
        let failure = WorkspaceError::invalid(&command, self.scope);
        let member = self.member(failure)?;
        if let Command::SubmitRun { base, .. } = &command
            && !same_workspace(base, member)
        {
            return Err(failure.not_sent(ClientError::RootChanged).report());
        }
        if item.is_nil() || request_id.is_nil() || run.is_nil() {
            return Err(failure.not_sent(ClientError::InvalidRequest).report());
        }
        match self.call(command)? {
            Reply::RunReceipt(Some(receipt))
                if valid_receipt(&receipt, member, item, request_id, run, operation)
                    && receipt.status == status
                    && receipt.cursor.seq > seq =>
            {
                Ok(receipt)
            }
            _ => Err(failure.report()),
        }
    }

    /// Inspect the original transition even after later review or another
    /// process restart. None does not prove that the operation was not sent.
    pub fn run_receipt(
        &mut self,
        item: Id,
        request_id: Id,
        run: Id,
        operation: RunOperation,
    ) -> Result<Option<RunReceipt>> {
        let command = Command::RunReceipt {
            item,
            request_id,
            run,
            operation,
        };
        let failure = WorkspaceError::invalid(&command, self.scope);
        let member = self.member(failure)?;
        match self.call(command)? {
            Reply::RunReceipt(None) => Ok(None),
            Reply::RunReceipt(Some(receipt))
                if valid_receipt(&receipt, member, item, request_id, run, operation) =>
            {
                Ok(Some(receipt))
            }
            _ => Err(failure.report()),
        }
    }
}

fn same_workspace(cursor: &Cursor, member: Context) -> bool {
    cursor.root == member.root.0 && cursor.epoch == member.epoch.0
}

fn valid_status(status: &AssignedRunStatus, member: Context, item: Id) -> bool {
    status.item == item
        && !item.is_nil()
        && status.user == member.user.0
        && Some(status.session) == member.session.map(|id| id.0)
        && status.scope == member.scope.0
        && same_workspace(&status.base, member)
        && status.run.is_none_or(|id| !id.is_nil())
        && status.can_finish == status.run.is_some()
        && (!status.can_start || (status.ready && !status.can_finish))
}

fn valid_receipt(
    receipt: &RunReceipt,
    member: Context,
    item: Id,
    request_id: Id,
    run: Id,
    operation: RunOperation,
) -> bool {
    same_workspace(&receipt.cursor, member)
        && !receipt.commit.is_nil()
        && receipt.item == item
        && !item.is_nil()
        && receipt.request_id == request_id
        && !request_id.is_nil()
        && receipt.run == run
        && !run.is_nil()
        && receipt.operation == operation
        && operation.accepts(receipt.status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::RunStatus;

    #[test]
    fn status_and_receipt_cannot_cross_members_or_transitions() {
        let id = Id::new_v4;
        let member = Context {
            root: crate::RootId(id()),
            epoch: crate::EpochId(id()),
            user: crate::UserId(id()),
            session: Some(crate::SessionId(id())),
            scope: crate::ScopeId(id()),
        };
        let base = Cursor {
            root: member.root.0,
            epoch: member.epoch.0,
            seq: 8,
            digest: "a".into(),
        };
        let (item, request_id, run) = (id(), id(), id());
        let status = AssignedRunStatus {
            item,
            user: member.user.0,
            session: member.session.unwrap().0,
            scope: member.scope.0,
            base: base.clone(),
            ready: true,
            can_start: false,
            can_finish: true,
            run: Some(run),
        };
        assert!(valid_status(&status, member, item));
        for unrelated in [
            AssignedRunStatus {
                user: id(),
                ..status.clone()
            },
            AssignedRunStatus {
                session: id(),
                ..status.clone()
            },
            AssignedRunStatus {
                scope: id(),
                ..status.clone()
            },
            AssignedRunStatus {
                can_start: true,
                ..status.clone()
            },
            AssignedRunStatus {
                run: None,
                ..status.clone()
            },
        ] {
            assert!(!valid_status(&unrelated, member, item));
        }
        let operation = RunOperation::Finish;
        let receipt = RunReceipt {
            item,
            run,
            operation,
            request_id,
            commit: id(),
            cursor: base.clone(),
            status: RunStatus::PendingReview,
        };
        let accepts = |r: &RunReceipt| valid_receipt(r, member, item, request_id, run, operation);
        assert!(accepts(&receipt));
        for unrelated in [
            RunReceipt {
                cursor: Cursor {
                    epoch: id(),
                    ..base.clone()
                },
                ..receipt.clone()
            },
            RunReceipt {
                cursor: Cursor { root: id(), ..base },
                ..receipt.clone()
            },
            RunReceipt {
                item: id(),
                ..receipt.clone()
            },
            RunReceipt {
                request_id: id(),
                ..receipt.clone()
            },
            RunReceipt {
                run: id(),
                ..receipt.clone()
            },
            RunReceipt {
                operation: RunOperation::Start,
                ..receipt.clone()
            },
            RunReceipt {
                status: RunStatus::Approved,
                ..receipt.clone()
            },
            RunReceipt {
                commit: Id::nil(),
                ..receipt.clone()
            },
        ] {
            assert!(!accepts(&unrelated));
        }
    }
}
