//! Selects one eligible local workflow transition per daemon turn.

use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use mcbtodo_ports::workflow::{
    PendingRun, PendingRunCursor, WorkflowQueueStore, WorkflowRepository,
};
use mcbtodo_workflow::{
    JobKind, NodeJob, NodeStatus, Progress, RevisionStore, SimulationTrace, StepTrace,
    WorkflowRevision, advance, run::RunSummary,
};

// Bound the number of plans replayed before the next supervisor, timer and IPC turn.
pub(super) const PAGE_SIZE: u32 = 32;
// Recheck wall-clock deadlines periodically to account for clock steps and suspend.
const CLOCK_CHECK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Class {
    #[default]
    Host,
    Script,
    Agent,
}

impl Class {
    fn next(self) -> Self {
        match self {
            Self::Host => Self::Script,
            Self::Script => Self::Agent,
            Self::Agent => Self::Host,
        }
    }
}

pub(super) struct PreparedRun {
    pub run: RunSummary,
    pub progress: PreparedProgress,
}

pub(super) enum PreparedProgress {
    Fail(String),
    Complete(SimulationTrace),
    Next {
        job: NodeJob,
        steps: Vec<StepTrace>,
        revision: Box<WorkflowRevision>,
        has_prior_agent_step: bool,
    },
}

impl PreparedRun {
    fn read(run: RunSummary, store: &dyn WorkflowRepository, revisions: &RevisionStore) -> Self {
        Self {
            progress: Self::evaluate(&run, store, revisions).unwrap_or_else(PreparedProgress::Fail),
            run,
        }
    }

    fn evaluate(
        run: &RunSummary,
        store: &dyn WorkflowRepository,
        revisions: &RevisionStore,
    ) -> Result<PreparedProgress, String> {
        let revision = revisions
            .load(&run.revision)
            .map_err(|error| format!("Could not load published revision: {error}"))?;
        let evaluation_error =
            |error: &dyn std::fmt::Display| format!("Could not evaluate workflow: {error}");
        let history = store
            .history(run.id)
            .map_err(|error| evaluation_error(&error))?;
        match advance(revision.plan(), &history).map_err(|error| evaluation_error(&error))? {
            Progress::Complete(trace) => Ok(PreparedProgress::Complete(trace)),
            Progress::Next { job, steps } => {
                let has_prior_agent_step = matches!(job.kind, JobKind::Agent { .. })
                    && history.iter().any(|step| {
                        step.status != NodeStatus::Skipped && revision.plan().is_agent(&step.node)
                    });
                Ok(PreparedProgress::Next {
                    job,
                    steps,
                    revision: Box::new(revision),
                    has_prior_agent_step,
                })
            }
        }
    }

    fn class(&self) -> Class {
        match &self.progress {
            PreparedProgress::Next { job, .. } => match job.kind {
                JobKind::Action { .. } | JobKind::Approval { .. } => Class::Host,
                JobKind::Script { .. } => Class::Script,
                JobKind::Agent { .. } => Class::Agent,
            },
            PreparedProgress::Complete(_) | PreparedProgress::Fail(_) => Class::Host,
        }
    }
}

pub(super) struct Scheduler {
    wall_now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    preferred: Class,
    search_after: Option<PendingRunCursor>,
    host_after: Option<PendingRunCursor>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            wall_now: Box::new(Utc::now),
            preferred: Class::Host,
            search_after: None,
            host_after: None,
        }
    }
}

impl Scheduler {
    #[cfg(test)]
    pub fn with_clock(now: impl Fn() -> DateTime<Utc> + Send + 'static) -> Self {
        Self {
            wall_now: Box::new(now),
            ..Self::default()
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.wall_now)()
    }

    pub fn dispatch_clock(&self, store: &mut dyn WorkflowQueueStore) -> Result<()> {
        store.dispatch_due_schedule(self.now())
    }

    pub fn wait_timeout(
        &self,
        store: &dyn WorkflowQueueStore,
        worker_capacity: bool,
    ) -> Result<Option<Duration>> {
        // While saturated, the supervisor's poll already revisits the queue.
        // A due run may need a Worker, so its time alone cannot wake us now.
        Ok(store.next_wake_at(worker_capacity)?.map(|due| {
            (due - self.now())
                .to_std()
                .unwrap_or_default()
                .min(CLOCK_CHECK)
        }))
    }

    pub fn admit(
        &mut self,
        store: &dyn WorkflowRepository,
        revisions: &RevisionStore,
        worker_capacity: bool,
    ) -> Result<Option<PreparedRun>> {
        let preferred = if worker_capacity {
            self.preferred
        } else {
            Class::Host
        };
        let after = if worker_capacity {
            &mut self.search_after
        } else {
            &mut self.host_after
        };
        let page = store.pending_page_at((self.wall_now)(), *after, PAGE_SIZE)?;
        let exhausted = page.len() < PAGE_SIZE as usize;
        let last = page.last().map(|entry| entry.cursor);
        let mut fallback = None;
        for PendingRun { run, cursor } in page {
            let prepared = PreparedRun::read(run, store, revisions);
            // An unreadable plan or history cannot establish the next job's
            // class. Preserve failure handling once dispatch is unrestricted.
            if !worker_capacity && matches!(prepared.progress, PreparedProgress::Fail(_)) {
                continue;
            }
            if prepared.class() == preferred {
                if worker_capacity {
                    self.preferred = preferred.next();
                    *after = None;
                } else {
                    *after = Some(cursor);
                }
                return Ok(Some(prepared));
            }
            if worker_capacity && fallback.is_none() {
                fallback = Some(prepared);
            }
        }
        // A fallback can use this turn without displacing the preferred class.
        // Resume that search over the same insertion set after a full page.
        *after = if exhausted { None } else { last };
        if worker_capacity && exhausted {
            self.preferred = preferred.next();
        }
        Ok(fallback)
    }
}
