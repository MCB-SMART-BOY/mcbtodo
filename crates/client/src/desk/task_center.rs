//! One authenticated board read across the local owner's workspace, or
//! strictly within the named caller's scope. No per-project polling.
use super::{Command, Desk, Id, Performer, Reply, Row};
use crate::ClientError;
use anyhow::{Result, ensure};
use std::collections::HashSet;

impl Desk {
    /// All visible work with an Agent execution in its history, including
    /// finished work and work subsequently reassigned to a human.
    pub fn background_rows(&self) -> Result<Vec<Row>> {
        let session = self.sdk_session()?;
        let date = Some(self.view.date);
        let owner = self.is_owner() && self.session_id().is_none();
        let update = if owner {
            // Only an authenticated local owner can use the unscoped Board
            // projection. Even an explicit root scope omits project-only work.
            let reply = session
                .client
                .request(&Command::Board {
                    calendar: true,
                    timezone: self.zone.name().into(),
                    date,
                    since: None,
                })
                .map_err(ClientError::exchange)?;
            let Reply::Board(update) = reply else {
                return Err(ClientError::InvalidResponse.into());
            };
            session.check_board(&update, date, self.zone, None)?;
            *update
        } else {
            ensure!(self.session_id().is_some(), ClientError::Authentication);
            session.workbench_board(self.zone, date, true, None)?
        };
        let observed = &self.view.cursor;
        let cursor = &update.view.cursor;
        ensure!(
            update.reset && (cursor.seq > observed.seq || cursor == observed),
            ClientError::InvalidResponse
        );
        agent_history(update.view.rows, (!owner).then_some(self.scope))
    }
}

fn agent_history(mut rows: Vec<Row>, restricted: Option<Id>) -> Result<Vec<Row>> {
    ensure!(
        restricted.is_none_or(|scope| rows.iter().all(|r| r.item.home == scope)),
        ClientError::InvalidResponse
    );
    let mut seen = HashSet::new();
    rows.retain(|row| {
        !row.item.inbox
            && row
                .item
                .execution
                .runs
                .iter()
                .any(|run| matches!(run.executor, Performer::Agent(_)))
            && seen.insert(row.item.id)
    });
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Assignment, Execution, Run, RunStatus};
    use mcbtodo_domain::{WorkItemStatus, workspace::WorkItem};

    fn row(id: u128, scope: Id, executor: Performer) -> Row {
        let user = Id::from_u128(55);
        let now = chrono::Utc::now();
        let run = Run {
            id: Id::from_u128(id + 100),
            assignment: Assignment {
                executor: Some(executor.clone()),
                ..Default::default()
            },
            executor,
            assigned_by: user,
            planned: None,
            started: now,
            started_by: user,
            ended: Some(now),
            ended_by: Some(user),
            status: RunStatus::Failed,
            result: "failed".into(),
            feedback: String::new(),
            reviewed_by: None,
            reviewed_with: None,
            agent_delivery: None,
            review_assigned_by: None,
        };
        Row {
            item: WorkItem {
                id: Id::from_u128(id),
                home: scope,
                rev: 2,
                title: "private name".into(),
                status: WorkItemStatus::Completed,
                inbox: false,
                due: None,
                block: None,
                extra_blocks: vec![],
                execution: Execution {
                    assignment: Assignment {
                        executor: Some(Performer::Me),
                        ..Default::default()
                    },
                    assigned_by: Some(user),
                    runs: vec![run],
                },
            },
            requires: vec![],
            dependents: vec![],
            blocked_by: vec![],
            outside_blockers: None,
            ready: false,
            today: false,
            overdue: false,
            yesterday: false,
            unscheduled: true,
        }
    }

    #[test]
    fn task_center_keeps_historical_agents_once_and_fails_closed_on_wrong_scope() {
        let scope = Id::from_u128(1);
        let mut agent = row(5, scope, Performer::Agent("codex".into()));
        let human = row(6, scope, Performer::Me);
        agent
            .item
            .execution
            .runs
            .extend(human.item.execution.runs.clone());
        let other = row(7, Id::from_u128(2), Performer::Agent("opencode".into()));
        let mut rows = vec![agent.clone(), human, agent.clone()];
        assert_eq!(
            agent_history(rows.clone(), Some(scope)).unwrap(),
            vec![agent.clone()]
        );
        rows.push(other.clone());
        let denial = agent_history(rows.clone(), Some(scope)).unwrap_err();
        assert!(!denial.to_string().contains("private name"));
        assert_eq!(agent_history(rows, None).unwrap(), vec![agent, other]);
    }
}
