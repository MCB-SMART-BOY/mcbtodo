//! A locked decision for all requested work units. The plan itself is the
//! durable intent. No per-file SQLite pending rows or intermediate receipts.
use super::*;
use mcbtodo_domain::{DoneBatchReceipt, DoneItem, MAX_DONE_TARGETS, Unlocked};
use mcbtodo_storage_sqlite::completion_journal::CompletionFact;

type Observation = Result<crate::VaultObservation, crate::projection::ProjectionError>;

impl crate::VaultSession {
    pub fn publish_completions(
        &self,
        root: &Path,
        timezone: Tz,
        origin: Id,
        select: impl FnOnce(&Vault) -> Result<Vec<Id>, WriteError>,
    ) -> Result<(DoneBatchReceipt, Observation), WriteError> {
        if self.uncached {
            return Err(WriteError::InvalidDocument(anyhow!(
                "batch needs a live session"
            )));
        }
        let store = VaultStore::new(root, timezone).with_session(self.clone());
        let t = Instant::now();
        let (lock, vault) = store.locked_snapshot_with(try_lock)?;
        let mut stats = PlanTimings {
            preflight_ns: ns(t),
            ..Default::default()
        };
        let t = Instant::now();
        let ids = select(&vault)?;
        if !(1..=MAX_DONE_TARGETS).contains(&ids.len()) {
            return Err(WriteError::InvalidDocument(anyhow!(
                "invalid completion batch size"
            )));
        }
        let mut order = vec![];
        let mut guards = BTreeSet::new();
        let mut changed = BTreeSet::new();
        for id in ids {
            if !guards.insert(id) {
                continue;
            }
            order.push(id);
            match vault
                .units
                .get(&id)
                .ok_or(WriteError::WorkUnitNotFound { id })?
                .data
                .status
            {
                WorkUnitStatus::Cancelled => return Err(WriteError::Cancelled { id }),
                WorkUnitStatus::Completed => (),
                _ => {
                    changed.insert(id);
                }
            }
        }
        // Kahn on the induced subgraph. Unrelated units never enter the queue.
        let mut degree = BTreeMap::new();
        let mut ready = BTreeSet::new();
        for &id in &changed {
            let mut count = 0;
            for &dep in &vault.units[&id].data.depends_on {
                guards.insert(dep);
                if changed.contains(&dep) {
                    count += 1;
                } else if vault.units[&dep].data.status != WorkUnitStatus::Completed {
                    return Err(WriteError::Blocked { id });
                }
            }
            degree.insert(id, count);
            if count == 0 {
                ready.insert(id);
            }
        }
        let mut edits = BTreeMap::new();
        let mut facts = Vec::with_capacity(changed.len());
        let mut item_facts = BTreeMap::new();
        while let Some(id) = ready.pop_first() {
            let unit = &vault.units[&id];
            let data = &unit.data;
            let prior = &vault.revisions[&id];
            let (source, parsed) = document::complete_unit(prior.source_bytes(), data, &[])
                .map_err(WriteError::InvalidDocument)?;
            let patch = Patch {
                complete: true,
                ..Default::default()
            };
            patch
                .validate(&vault, id, &parsed)
                .map_err(WriteError::InvalidDocument)?;
            let doc = PersistedDocument {
                id,
                path: unit.path.clone(),
                revision: Revision::from_source(source),
            };
            let event = WorkUnitCompleted {
                event_id: Id::new_v4(),
                work_unit_id: id,
                project_id: data.project_id,
                parent_task_id: data.parent_task_id,
                occurred_at: Utc::now(),
                previous_status: data.status,
                evidence: data.evidence.clone(),
            };
            item_facts.insert(id, facts.len());
            facts.push(CompletionFact {
                event,
                before: prior.digest(),
                after: doc.revision.digest(),
                origin: Some(origin),
            });
            edits.insert(id, Candidate { doc, parsed, patch });
            for next in vault.graph.dependents(id) {
                if let Some(n) = degree.get_mut(next) {
                    *n -= 1;
                    if *n == 0 {
                        ready.insert(*next);
                    }
                }
            }
        }
        if facts.len() != changed.len() {
            return Err(WriteError::InvalidDocument(anyhow!(
                "cyclic completion batch"
            )));
        }
        stats.candidates = facts.len();
        stats.changes = facts.len();
        stats.prepare_ns = ns(t);
        publication::publish(&lock, &vault, &guards, &edits, &facts, None, &mut stats)?;
        let t = Instant::now();
        let items = order
            .into_iter()
            .map(|id| {
                let fact = item_facts.get(&id).map(|&i| &facts[i]);
                DoneItem {
                    id,
                    title: vault.units[&id].title.clone(),
                    revision: fact
                        .map_or_else(|| vault.revisions[&id].digest(), |f| f.after.clone()),
                    event_id: fact.map(|f| f.event.event_id),
                }
            })
            .collect();
        let unlocked = vault
            .graph
            .batch_unlocks(&changed)
            .into_iter()
            .map(|id| Unlocked {
                id,
                title: vault.units[&id].title.clone(),
            })
            .collect();
        self.record_feedback(ns(t));
        self.record_batch(stats);
        self.committed(&lock.root, edits.into_values().map(|c| (c.doc, c.parsed)));
        drop(vault);
        // Finish before releasing the writer lock. No second filesystem
        // observation and no publication between the command and its input.
        let observation = self.after_plan(&lock.root, timezone);
        Ok((
            DoneBatchReceipt {
                items,
                unlocked,
                projection_updated: false,
            },
            observation,
        ))
    }
}
