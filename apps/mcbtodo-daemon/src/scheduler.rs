//! Selects one eligible local workflow transition per daemon turn.

use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use mcbtodo_application::workflow_execution::{DispatchClass, PreparedRun};
use mcbtodo_ports::workflow::{
    PendingRun, PendingRunCursor, WorkflowQueueStore, WorkflowRepository,
};
use mcbtodo_workflow::RevisionStore;

// Bound the number of plans replayed before the next supervisor, timer and IPC turn.
pub(super) const PAGE_SIZE: u32 = 32;
// Recheck wall-clock deadlines periodically to account for clock steps and suspend.
const CLOCK_CHECK: Duration = Duration::from_secs(1);

fn next_class(current: DispatchClass) -> DispatchClass {
    match current {
        DispatchClass::Host => DispatchClass::Script,
        DispatchClass::Script => DispatchClass::Agent,
        DispatchClass::Agent => DispatchClass::Host,
    }
}

pub(super) struct Scheduler {
    wall_now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    preferred: DispatchClass,
    search_after: Option<PendingRunCursor>,
    host_after: Option<PendingRunCursor>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            wall_now: Box::new(Utc::now),
            preferred: DispatchClass::Host,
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
            DispatchClass::Host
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
            let class = prepared.dispatch_class();
            if !worker_capacity && class.is_none() {
                continue;
            }
            if class.unwrap_or(DispatchClass::Host) == preferred {
                if worker_capacity {
                    self.preferred = next_class(preferred);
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
            self.preferred = next_class(preferred);
        }
        Ok(fallback)
    }
}
