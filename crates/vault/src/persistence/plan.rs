//! A planning decision edits existing Markdown, without creating completion
//! facts. Every expectation refers to the same locked, pre-decision state.
use super::*;
use crate::document::Metadata;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

mod completion;
pub(super) mod day;
mod publication;
pub(super) use publication::SLOW_SYNC_NS;
pub(crate) use publication::require_settled;

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "field",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum PlanChange {
    #[serde(deserialize_with = "Option::<Deadline>::deserialize")]
    Deadline(Option<Deadline>),
    DependsOn(Vec<Id>),
    ParentTask(Id),
}

/// Identity and changed revisions from a single durable Vault decision.
/// A receipt describes this publication, not a later filesystem snapshot.
/// An observer must still check its base and account for other writers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommitReceipt {
    pub decision_id: String,
    pub vault_id: Option<String>,
    pub before: BTreeMap<Id, String>,
    pub documents: BTreeMap<Id, String>,
    pub events: Vec<Id>,
}

/// SHA-256 binds every change to one exact observed Markdown revision.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEdit {
    pub id: Id,
    pub expected_revision: String,
    pub changes: Vec<PlanChange>,
}

#[derive(Debug)]
pub struct PlanResult {
    /// One result per distinct target in UUID order, including unchanged targets.
    pub documents: Vec<PersistedDocument>,
    pub receipt: Option<CommitReceipt>,
    pub timings: PlanTimings,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PlanTimings {
    pub decision_id: Option<String>,
    pub preflight_ns: u64,
    pub prepare_ns: u64,
    pub graph_ns: u64,
    pub stage_ns: u64,
    /// Worker elapsed times. These can overlap and must not be added to stage_ns.
    pub stage_write_sum_ns: u64,
    pub stage_sync_sum_ns: u64,
    pub stage_syncs: usize,
    pub staged_bytes: usize,
    pub intent_ns: u64,
    pub intent_bytes: usize,
    pub intent_encode_ns: u64,
    pub intent_stage_ns: u64,
    pub intent_write_ns: u64,
    pub intent_file_sync_ns: u64,
    pub intent_replace_ns: u64,
    pub intent_sync_ns: u64,
    pub guard_ns: u64,
    pub replace_ns: u64,
    pub sync_ns: u64,
    pub finish_ns: u64,
    pub retire_sync_ns: u64,
    pub directory_syncs: usize,
    pub sync_groups: usize,
    pub events_ns: u64,
    pub events: usize,
    pub changes: usize,
    pub candidates: usize,
    pub graph_builds: usize,
    /// DAG comparison and repair work, excluding initial construction.
    pub dag_visited: usize,
    pub dag_traversed: usize,
    pub dag_compared: usize,
    pub dag_moved: usize,
    pub edge_edits: usize,
    pub guard_reads: usize,
    pub staged_reads: usize,
    pub directories: usize,
    pub parallelism: usize,
}

impl PlanTimings {
    fn topology(&mut self, plan: &mcbtodo_domain::DependencyPlan) {
        let work = plan.work();
        self.dag_visited = work.visited;
        self.dag_traversed = work.traversed;
        self.dag_compared = work.compared;
        self.dag_moved = plan.reordered().map_or(0, |r| r.len());
        self.edge_edits = plan.added().len() + plan.removed().len();
    }
}

fn ns(t: Instant) -> u64 {
    t.elapsed().as_nanos() as u64
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    #[serde(default)]
    complete: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    day: bool,
    // Outer None is absent. Explicit null clears the deadline.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_deadline"
    )]
    deadline: Option<Option<Deadline>>,
    dependencies: Option<Vec<Id>>,
    parent: Option<Id>,
}

fn optional_deadline<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<Deadline>>, D::Error> {
    Option::<Deadline>::deserialize(d).map(Some)
}

impl Patch {
    fn render(&self, source: &str, previous: Option<WorkUnitStatus>) -> Result<document::Rendered> {
        if self.complete {
            ensure!(
                self.deadline.is_none() && self.dependencies.is_none() && self.parent.is_none(),
                "mixed completion and planning edit"
            );
            let (_, Metadata::Unit(unit)) = document::parse(source)? else {
                anyhow::bail!("expected a work unit to recover")
            };
            ensure!(
                Some(unit.status) == previous,
                "completion source status mismatch"
            );
            return document::complete_unit(source, &unit, &[]);
        }
        document::edit_plan(
            source,
            self.deadline,
            self.dependencies.as_deref(),
            self.parent,
        )
    }

    fn empty(&self) -> bool {
        !self.complete
            && !self.day
            && self.deadline.is_none()
            && self.dependencies.is_none()
            && self.parent.is_none()
    }

    fn normalize(
        &mut self,
        vault: &Vault,
        id: Id,
        guards: &mut BTreeSet<Id>,
    ) -> Result<(), WriteError> {
        if let Some(deadline) = self.deadline {
            let current = vault
                .deadline(id)
                .ok_or(WriteError::DeadlineTargetNotFound { id })?;
            if current == deadline {
                self.deadline = None;
            }
        }
        if self.dependencies.is_some() || self.parent.is_some() {
            let unit = &vault
                .units
                .get(&id)
                .ok_or(WriteError::WorkUnitNotFound { id })?
                .data;
            if let Some(parent) = self.parent {
                let task = vault
                    .tasks
                    .get(&parent)
                    .ok_or(WriteError::TaskNotFound { id: parent })?;
                if task.data.project_id != unit.project_id {
                    return Err(WriteError::InvalidDocument(anyhow!(
                        "parent task {parent} belongs to another project"
                    )));
                }
                if parent == unit.parent_task_id {
                    self.parent = None;
                } else {
                    guards.insert(parent);
                }
            }
            if self.dependencies.as_ref() == Some(&unit.depends_on) {
                self.dependencies = None;
            }
        }
        Ok(())
    }

    // Check the complete typed result, including fields shared through YAML anchors.
    fn validate(&self, vault: &Vault, id: Id, (title, meta): &document::Parsed) -> Result<()> {
        let valid = match meta {
            Metadata::Unit(actual) if let Some(doc) = vault.units.get(&id) => {
                let mut expected = doc.data.clone();
                if self.complete {
                    expected.status = WorkUnitStatus::Completed;
                }
                if let Some(d) = self.deadline {
                    expected.deadline = d;
                }
                if let Some(p) = self.parent {
                    expected.parent_task_id = p;
                }
                if let Some(deps) = &self.dependencies {
                    expected.depends_on.clone_from(deps);
                }
                *title == doc.title && *actual == expected
            }
            Metadata::Project(actual) if let Some(doc) = vault.projects.get(&id) => {
                let mut expected = doc.data.clone();
                expected.deadline = self.deadline.context("expected project deadline")?;
                *title == doc.title && *actual == expected
            }
            Metadata::Task(actual) if let Some(doc) = vault.tasks.get(&id) => {
                let mut expected = doc.data.clone();
                expected.deadline = self.deadline.context("expected task deadline")?;
                *title == doc.title && *actual == expected
            }
            _ => false,
        };
        ensure!(valid, "plan changed unintended fields in {id}");
        Ok(())
    }
}

struct Candidate {
    doc: PersistedDocument,
    parsed: document::Parsed,
    patch: Patch,
}

/// A successful write and the result of observing it under the same lock.
pub struct PlanPublication {
    pub plan: PlanResult,
    pub observation: Result<crate::VaultObservation, crate::projection::ProjectionError>,
}

impl crate::VaultSession {
    /// Acquire a single writer lock, publish, and pin the exact postimage
    /// before releasing the lock. Later observation errors never undo a plan.
    pub fn publish_plan(
        &self,
        root: &Path,
        timezone: Tz,
        edits: Vec<PlanEdit>,
    ) -> Result<PlanPublication, WriteError> {
        if self.uncached {
            return Err(WriteError::InvalidDocument(anyhow!(
                "publication requires a live session"
            )));
        }
        let store = VaultStore::new(root, timezone).with_session(self.clone());
        let (plan, guard) = store.plan_with(edits, lock)?;
        let observation = self.after_plan(&guard.root, timezone);
        Ok(PlanPublication { plan, observation })
    }
}

impl VaultStore {
    pub fn apply_plan(&self, edits: Vec<PlanEdit>) -> Result<PlanResult, WriteError> {
        self.plan_with(edits, lock).map(|(plan, _)| plan)
    }

    fn plan_with(
        &self,
        edits: Vec<PlanEdit>,
        acquire: fn(&Path) -> Result<WriterLock>,
    ) -> Result<(PlanResult, LockedRoot), WriteError> {
        if edits.is_empty() {
            return Err(WriteError::InvalidDocument(anyhow!("empty plan")));
        }
        let start = Instant::now();
        let (lock, vault) = self.locked_snapshot_with(acquire)?;
        let result = Self::apply_locked(&lock, &vault, edits, ns(start))?;
        Ok((result, lock))
    }

    /// An immediate CLI command has no earlier form or review snapshot.
    /// Bind it to the current bytes under the same lock as publication.
    pub fn set_current_deadline(
        &self,
        id: Id,
        deadline: Option<Deadline>,
    ) -> Result<PersistedDocument, WriteError> {
        let start = Instant::now();
        let (lock, vault) = self.locked_snapshot()?;
        let expected = vault
            .revision(id)
            .ok_or(WriteError::DeadlineTargetNotFound { id })?;
        let edit = PlanEdit {
            id,
            expected_revision: expected.digest(),
            changes: vec![PlanChange::Deadline(deadline)],
        };
        Ok(Self::apply_locked(&lock, &vault, vec![edit], ns(start))?
            .documents
            .pop()
            .unwrap())
    }

    fn apply_locked(
        lock: &LockedRoot,
        vault: &Vault,
        edits: Vec<PlanEdit>,
        preflight_ns: u64,
    ) -> Result<PlanResult, WriteError> {
        let mut timings = PlanTimings {
            preflight_ns,
            ..Default::default()
        };
        let start = Instant::now();
        let mut patches = BTreeMap::<Id, (String, Patch)>::new();
        for PlanEdit {
            id,
            expected_revision,
            changes,
        } in edits
        {
            if changes.is_empty() {
                return Err(WriteError::InvalidDocument(anyhow!(
                    "empty changes for {id}"
                )));
            }
            let (expected, patch) = patches.entry(id).or_default();
            if !expected.is_empty() && *expected != expected_revision {
                return Err(WriteError::StaleRevision { id });
            }
            if expected_revision.len() != 64 {
                return Err(WriteError::StaleRevision { id });
            }
            *expected = expected_revision;
            timings.changes += changes.len();
            for change in changes {
                match change {
                    PlanChange::Deadline(d) => patch.deadline = Some(d),
                    PlanChange::DependsOn(deps) => patch.dependencies = Some(deps),
                    PlanChange::ParentTask(p) => patch.parent = Some(p),
                }
            }
        }
        let mut guards = BTreeSet::new();
        let mut candidates = BTreeMap::new();
        let mut documents = Vec::with_capacity(patches.len());
        let mut edges = false;
        for (id, (digest, mut patch)) in patches {
            patch.normalize(vault, id, &mut guards)?;
            let prior = &vault.revisions[&id];
            if prior.digest() != digest {
                return Err(WriteError::StaleRevision { id });
            }
            guards.insert(id);
            let mut doc = PersistedDocument {
                id,
                path: vault.source(id).unwrap().into(),
                revision: prior.clone(),
            };
            if !patch.empty() {
                edges |= patch.dependencies.is_some();
                let (source, parsed) = patch
                    .render(&prior.0, None)
                    .map_err(WriteError::InvalidDocument)?;
                patch
                    .validate(vault, id, &parsed)
                    .map_err(WriteError::InvalidDocument)?;
                doc.revision = Revision::from_source(source);
                candidates.insert(
                    id,
                    Candidate {
                        doc: doc.clone(),
                        parsed,
                        patch,
                    },
                );
            }
            documents.push(doc);
        }
        timings.candidates = candidates.len();
        timings.prepare_ns = ns(start);
        let graph = if edges {
            let start = Instant::now();
            let graph =
                vault
                    .graph
                    .plan_dependencies(candidates.iter().filter_map(|(&id, c)| {
                        c.patch.dependencies.as_deref().map(|deps| (id, deps))
                    }))
                    .map_err(|e| WriteError::InvalidDocument(e.into()))?;
            timings.topology(&graph);
            timings.graph_ns = ns(start);
            // Keep the full journal guard set for recovery. Single managed
            // replacements need only newly referenced files and the target.
            if candidates.len() == 1 && lock.owns_dependencies(vault) {
                guards.extend(graph.added().iter().map(|&(pre, _)| pre));
            } else {
                guards.extend(
                    candidates
                        .values()
                        .filter_map(|c| c.patch.dependencies.as_ref())
                        .flatten(),
                );
            }
            Some(graph)
        } else {
            None
        };
        let receipt = publication::publish(
            lock,
            vault,
            &guards,
            &candidates,
            publication::Operation::Plan,
            &mut timings,
        )?;
        if let Some(session) = &lock.session {
            session.record_batch(timings.clone());
            session.committed_plan(
                &lock.root,
                candidates.into_values().map(|c| (c.doc, c.parsed)),
                graph.map(crate::session::PendingGraph::Edit),
                receipt.clone(),
            );
        }
        Ok(PlanResult {
            documents,
            receipt,
            timings,
        })
    }

    fn single_change(
        &self,
        id: Id,
        digest: String,
        change: PlanChange,
        acquire: fn(&Path) -> Result<WriterLock>,
    ) -> Result<PersistedDocument, WriteError> {
        let edit = PlanEdit {
            id,
            expected_revision: digest,
            changes: vec![change],
        };
        Ok(self
            .plan_with(vec![edit], acquire)?
            .0
            .documents
            .pop()
            .unwrap())
    }

    pub fn set_deadline(&self, request: SetDeadline) -> Result<PersistedDocument, WriteError> {
        self.single_change(
            request.id,
            request.expected_revision.digest(),
            PlanChange::Deadline(request.deadline),
            lock,
        )
    }

    pub fn try_set_deadline(
        &self,
        id: Id,
        deadline: Option<Deadline>,
        expected_digest: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.single_change(
            id,
            expected_digest.into(),
            PlanChange::Deadline(deadline),
            try_lock,
        )
    }

    pub fn set_work_unit_dependencies(
        &self,
        request: SetWorkUnitDependencies,
    ) -> Result<PersistedDocument, WriteError> {
        self.single_change(
            request.work_unit_id,
            request.expected_revision.digest(),
            PlanChange::DependsOn(request.depends_on),
            lock,
        )
    }

    pub fn try_set_work_unit_dependencies(
        &self,
        id: Id,
        depends_on: Vec<Id>,
        expected_digest: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.single_change(
            id,
            expected_digest.into(),
            PlanChange::DependsOn(depends_on),
            try_lock,
        )
    }
}
