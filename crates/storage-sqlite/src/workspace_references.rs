//! Read-only cross-store checks against a stopped workspace's state directory.
//! No live store is opened: startup would recover attempts and running timers.
use std::collections::BTreeMap;

use mcbtodo_domain::Id;
use serde::Serialize;

use crate::completion_journal::CompletionSnapshotEntry;

#[derive(Default, Serialize)]
pub struct WorkspaceAudit {
    pub blockers: Vec<String>,
    pub unverified: Vec<String>,
    pub proposals: Option<usize>,
    focus_sessions: usize,
    active_timers: usize,
    reminders: usize,
    completion_cursors: BTreeMap<Id, i64>,
    receipts: usize,
    evidence: usize,
    task_artifacts: usize,
    publications: usize,
    script_authorizations: usize,
}

#[cfg(unix)]
mod offline;
#[cfg(unix)]
pub use offline::audit;

#[cfg(not(unix))]
pub fn audit<'a>(
    _: &std::path::Path,
    _: impl IntoIterator<Item = &'a mcbtodo_domain::WorkUnit>,
    _: impl IntoIterator<Item = (Id, Id)>,
    _: impl IntoIterator<Item = Id>,
    _: &[CompletionSnapshotEntry],
) -> anyhow::Result<WorkspaceAudit> {
    anyhow::bail!("workspace snapshot checks are unavailable on this platform")
}

#[cfg(all(test, unix))]
mod tests;
