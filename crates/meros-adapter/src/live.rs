//! Disposable, per-Vault dependency graph for a single owner.
//!
//! The caller supplies committed changes in order and checks the Vault
//! identity, source revision and domain DAG. This store has no snapshot
//! manifest, source bytes, history or write-back path.

use std::collections::BTreeSet;

use meros::{Commit, ObjectId, Provenance, Store, Transaction};

use crate::{
    AdapterError, CandidateUnit, EntityKind, GraphData, GraphError, Result, codes,
    model::{self, SCHEMA_REF_DEPENDS_ON, WorkUnitPayload},
    projection::{Directory, ReverseDirectory},
};

/// The direct edges and statuses needed by the WorkUnit graph query.
pub struct LiveGraph {
    store: Store,
    directory: Directory,
    reverse: ReverseDirectory,
}

impl Default for LiveGraph {
    fn default() -> Self {
        let mut store = Store::new();
        model::register_adapter(&mut store).expect("static schemas on an empty store");
        Self {
            store,
            directory: Directory::new(),
            reverse: ReverseDirectory::new(),
        }
    }
}

impl LiveGraph {
    /// Apply a domain-validated batch atomically. The commit's value indicates
    /// a change to membership or dependencies. Status-only edits advance the
    /// store revision too. Omitted units retain their previous state.
    /// Start a fresh graph on a source change or gap in the commit stream.
    pub fn apply(&mut self, upserts: &[CandidateUnit], deleted: &[String]) -> Result<Commit<bool>> {
        let mut inserted = Directory::new();
        let commit = meros::commit(&mut self.store, |tx| -> Result<_> {
            let mut touched = BTreeSet::new();
            // Allocate every endpoint before reading dependencies. Preserve the
            // original object and revision on an unchanged payload.
            for unit in upserts {
                if !touched.insert(&unit.id) {
                    return Err(duplicate(&unit.id));
                }
                if let Some(&id) = self.directory.get(&unit.id) {
                    update_status(tx, id, &unit.status)?;
                } else {
                    let id = tx.insert(payload(&unit.status), Provenance::Observed)?;
                    inserted.insert(unit.id.clone(), id);
                }
            }
            let resolve = |key: &str| {
                inserted
                    .get(key)
                    .or_else(|| self.directory.get(key))
                    .copied()
            };
            let mut topology = !inserted.is_empty() || !deleted.is_empty();
            for unit in upserts {
                let source = resolve(&unit.id).expect("allocated above");
                let mut targets = BTreeSet::new();
                for key in &unit.depends_on {
                    let target = resolve(key).ok_or_else(|| {
                        AdapterError::contract(
                            codes::DANGLING_REF,
                            format!("WorkUnit {} depends on missing {key}", unit.id),
                        )
                    })?;
                    if !targets.insert(target) {
                        return Err(AdapterError::contract(
                            codes::INVALID_REFERENCE,
                            format!("WorkUnit {} repeats dependency {key}", unit.id),
                        ));
                    }
                }
                topology |= replace_edges(tx, source, targets)?;
            }
            // Unlink the deleted sources first, in any order. Meros rejects a
            // deletion still referenced by a surviving unit and rolls back all
            // changes, including status updates and newly inserted dependencies.
            for key in deleted {
                if !touched.insert(key) {
                    return Err(duplicate(key));
                }
                let &source = self.directory.get(key).ok_or_else(|| unknown(key))?;
                replace_edges(tx, source, BTreeSet::new())?;
            }
            for key in deleted {
                tx.remove(self.directory[key])?;
            }
            Ok(topology)
        })?;
        // Publish the directory delta only after all Meros writes commit.
        for key in deleted {
            let id = self.directory.remove(key).expect("deleted above");
            self.reverse.remove(&id);
        }
        for (key, id) in inserted {
            self.reverse.insert(id, (EntityKind::WorkUnit, key.clone()));
            self.directory.insert(key, id);
        }
        Ok(commit)
    }

    /// Apply a committed batch known to preserve membership and dependencies.
    /// Only the addressed payloads are read, even for high-degree nodes.
    pub fn apply_statuses(&mut self, statuses: &[(&str, &str)]) -> Result<Commit<()>> {
        meros::commit(&mut self.store, |tx| {
            let mut touched = BTreeSet::new();
            for &(key, status) in statuses {
                if statuses.len() > 1 && !touched.insert(key) {
                    return Err(duplicate(key));
                }
                let &id = self.directory.get(key).ok_or_else(|| unknown(key))?;
                update_status(tx, id, status)?;
            }
            Ok(())
        })
    }

    /// Query a committed payload without walking other nodes.
    pub fn status(&self, id: &str) -> Result<&str> {
        let &object = self.directory.get(id).ok_or_else(|| unknown(id))?;
        Ok(&self.store.get::<WorkUnitPayload>(object)?.status)
    }

    /// Read back the committed direct edges of one edited source.
    pub fn prerequisites(&self, key: &str) -> Result<Vec<&str>> {
        let &source = self.directory.get(key).ok_or_else(|| unknown(key))?;
        let mut keys = Vec::new();
        for relation in self
            .store
            .involving_role(SCHEMA_REF_DEPENDS_ON, "source", source)?
        {
            let target = model::relation_target(&self.store, SCHEMA_REF_DEPENDS_ON, relation)?;
            let (_, id) = self.reverse.get(&target).ok_or_else(|| unknown(key))?;
            keys.push(id.as_str());
        }
        keys.sort_unstable();
        Ok(keys)
    }

    /// Recompute the deterministic order and direct dependencies from Meros.
    pub fn work_unit_graph(&self) -> std::result::Result<GraphData, GraphError> {
        GraphData::from_store(&self.store, &self.reverse)
    }
}

fn payload(status: &str) -> WorkUnitPayload {
    WorkUnitPayload {
        status: status.to_owned(),
        attributes: serde_json::Value::Null,
    }
}

fn update_status(tx: &mut Transaction<'_>, id: ObjectId, status: &str) -> Result<()> {
    if tx.get::<WorkUnitPayload>(id)?.status != status {
        tx.update_payload(id, payload(status), Provenance::Observed)?;
    }
    Ok(())
}

fn replace_edges(
    tx: &mut Transaction<'_>,
    source: ObjectId,
    mut targets: BTreeSet<ObjectId>,
) -> Result<bool> {
    let mut obsolete = Vec::new();
    for edge in tx.involving_role(SCHEMA_REF_DEPENDS_ON, "source", source)? {
        let target = model::relation_target(tx, SCHEMA_REF_DEPENDS_ON, edge)?;
        if !targets.remove(&target) {
            obsolete.push(edge);
        }
    }
    let changed = !obsolete.is_empty() || !targets.is_empty();
    for edge in obsolete {
        tx.remove(edge)?;
    }
    for target in targets {
        tx.insert_relation(
            SCHEMA_REF_DEPENDS_ON,
            &[("source", source), ("target", target)],
            Provenance::Observed,
        )?;
    }
    Ok(changed)
}

fn duplicate(key: &str) -> AdapterError {
    AdapterError::contract(
        codes::DUPLICATE_EXTERNAL_ID,
        format!("repeated WorkUnit {key}"),
    )
}

fn unknown(key: &str) -> AdapterError {
    AdapterError::contract(codes::UNKNOWN_ENTITY, format!("unknown WorkUnit {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MerosTaskGraph;

    fn unit(id: &str, status: &str, prerequisites: &[&str]) -> CandidateUnit {
        CandidateUnit {
            id: id.to_owned(),
            status: status.to_owned(),
            depends_on: prerequisites.iter().map(|key| (*key).to_owned()).collect(),
        }
    }

    fn assert_matches(graph: &LiveGraph, expected: &[CandidateUnit]) {
        let rebuilt = MerosTaskGraph::build(expected.iter().cloned()).unwrap();
        assert_eq!(&graph.work_unit_graph().unwrap(), rebuilt.graph());
        assert_eq!(graph.directory.len(), expected.len());
        assert_eq!(graph.reverse.len(), expected.len());
        for unit in expected {
            assert_eq!(graph.status(&unit.id).unwrap(), unit.status);
            assert_eq!(graph.reverse[&graph.directory[&unit.id]].1, unit.id);
        }
    }

    fn edges(graph: &LiveGraph) -> Vec<ObjectId> {
        graph
            .store
            .relations_of(SCHEMA_REF_DEPENDS_ON)
            .unwrap()
            .collect()
    }

    #[test]
    fn queued_edits_preserve_revision_order_across_a_rejected_batch()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use crate::runtime::Runtime;
        use std::sync::Arc;

        let owner = Runtime::new("live-graph", 3, LiveGraph::default)?;
        let initial =
            owner.submit(|graph| graph.apply(&[unit("a", "todo", &[])], &[]).map(Arc::new))?;
        let rejected = owner
            .submit(|graph| graph.apply_statuses(&[("a", "completed"), ("missing", "todo")]))?;
        let retry = owner.submit(|graph| graph.apply_statuses(&[("a", "completed")]))?;

        // Consume replies in reverse order. The failed edit must leave the
        // revision and status intact so that retrying still makes a change.
        let retry = retry.wait()??;
        assert!(retry.changed());
        assert_eq!(rejected.wait()?.unwrap_err().code(), codes::UNKNOWN_ENTITY);
        let initial = initial.wait()??;
        assert_eq!(retry.base_revision, initial.revision);
        let reader = Arc::clone(&initial);
        let shared = std::thread::spawn(move || {
            assert!(reader.changed() && reader.value);
            reader
        });
        assert!(Arc::ptr_eq(&initial, &shared.join().unwrap()));
        assert!(owner.execute(|graph| graph.status("a") == Ok("completed"))?);
        owner.shutdown()?;
        Ok(())
    }

    #[test]
    fn edits_preserve_unchanged_edges_and_support_explicit_deletion_and_restore() -> Result<()> {
        let mut graph = LiveGraph::default();
        let empty = graph.apply(&[], &[])?;
        assert!(!empty.changed() && !empty.value);
        let mut units = [
            unit("d", "todo", &["c", "b"]),
            unit("c", "completed", &["a"]),
            unit("b", "todo", &["a"]),
            unit("a", "completed", &[]),
        ];
        let initial = graph.apply(&units, &[])?;
        assert!(initial.changed() && initial.value);
        assert_eq!(initial.base_revision, empty.revision);
        assert_eq!(initial.revision, graph.store.revision());
        assert_matches(&graph, &units);
        let before = edges(&graph);
        units[0].depends_on.reverse();
        let reordered = graph.apply(&units[..1], &[])?;
        assert!(!reordered.changed() && !reordered.value);
        assert_eq!(reordered.revision, initial.revision);
        assert_eq!(graph.store.revision(), initial.revision);
        units[2].status = "completed".into();
        let status = graph.apply(&units[2..3], &[])?;
        assert!(status.changed() && !status.value);
        assert_eq!(status.base_revision, initial.revision);
        assert_eq!(edges(&graph), before);
        assert_matches(&graph, &units);
        units[0].depends_on.pop();
        let rewire = graph.apply(&units[..1], &[])?;
        assert!(rewire.changed() && rewire.value);
        assert_eq!(rewire.base_revision, status.revision);
        assert_matches(&graph, &units);
        let a = graph.directory["a"];
        units[2].depends_on.clear();
        assert!(graph.apply(&units[2..3], &["a".into(), "c".into()])?.value);
        assert_matches(&graph, &[units[0].clone(), units[2].clone()]);
        assert_eq!(graph.status("a").unwrap_err().code(), codes::UNKNOWN_ENTITY);
        assert!(graph.apply(&units, &[])?.value);
        assert_ne!(graph.directory["a"], a);
        assert_matches(&graph, &units);
        assert!(
            graph
                .apply(&[], &["b".into(), "c".into(), "a".into(), "d".into()])?
                .value
        );
        assert_matches(&graph, &[]);
        Ok(())
    }

    #[test]
    fn status_batches_are_atomic_and_leave_existing_relation_ids_unchanged() -> Result<()> {
        let mut graph = LiveGraph::default();
        let mut units = [
            unit("a", "todo", &[]),
            unit("b", "todo", &[]),
            unit("c", "todo", &["a", "b"]),
        ];
        let before = graph.apply(&units, &[])?.revision;
        let original = edges(&graph);
        assert!(!graph.apply_statuses(&[])?.changed());
        assert!(!graph.apply_statuses(&[("a", "todo")])?.changed());
        for (invalid, expected_code) in [
            (
                [("a", "completed"), ("missing", "todo")],
                codes::UNKNOWN_ENTITY,
            ),
            (
                [("a", "completed"), ("a", "cancelled")],
                codes::DUPLICATE_EXTERNAL_ID,
            ),
        ] {
            assert_eq!(
                graph.apply_statuses(&invalid).unwrap_err().code(),
                expected_code
            );
            assert_eq!(graph.store.revision(), before);
            assert_matches(&graph, &units);
        }
        let commit = graph.apply_statuses(&[("a", "completed"), ("b", "completed")])?;
        units[0].status = "completed".into();
        units[1].status = "completed".into();
        assert!(commit.changed());
        assert_eq!(commit.base_revision, before);
        assert_eq!(commit.revision, graph.store.revision());
        assert_eq!(commit.revision.as_u64(), before.as_u64() + 1);
        assert_eq!(edges(&graph), original);
        assert_matches(&graph, &units);
        Ok(())
    }

    #[test]
    fn a_surviving_reference_rolls_back_edits_edges_insertions_and_deletions() -> Result<()> {
        let mut graph = LiveGraph::default();
        let units = [
            unit("a", "todo", &[]),
            unit("b", "todo", &["a"]),
            unit("c", "todo", &["a"]),
            unit("d", "todo", &["a"]),
        ];
        let revision = graph.apply(&units, &[])?.revision;
        let directory = graph.directory.clone();
        let reverse = graph.reverse.clone();
        let changes = [unit("d", "completed", &["e"]), unit("e", "cancelled", &[])];
        // Removing b and replacing d's prerequisite leaves c pointing to a.
        // Failure occurs inside Meros, after b itself was already removed.
        let err = graph
            .apply(&changes, &["b".into(), "a".into()])
            .unwrap_err();
        assert!(matches!(
            err,
            AdapterError::Meros(meros::MerosError::Referenced { .. })
        ));
        assert_eq!(graph.store.revision(), revision);
        assert_eq!(graph.directory, directory);
        assert_eq!(graph.reverse, reverse);
        assert_matches(&graph, &units);
        let retry = graph.apply(&changes, &["b".into(), "a".into(), "c".into()])?;
        assert!(retry.value);
        assert_eq!(retry.base_revision, revision);
        assert_eq!(retry.revision.as_u64(), revision.as_u64() + 1);
        assert_matches(&graph, &changes);
        Ok(())
    }

    #[test]
    fn malformed_batches_do_not_change_the_committed_view() -> Result<()> {
        let mut graph = LiveGraph::default();
        let before = [unit("a", "todo", &[])];
        let revision = graph.apply(&before, &[])?.revision;
        let update = unit("a", "completed", &[]);
        for (upserts, deleted) in [
            (vec![update.clone(), update.clone()], vec![]),
            (vec![update.clone()], vec!["a".into()]),
            (vec![], vec!["a".into(), "a".into()]),
            (vec![update.clone()], vec!["missing".into()]),
            (vec![update.clone(), unit("b", "todo", &["a", "a"])], vec![]),
            (vec![update, unit("b", "todo", &["missing"])], vec![]),
        ] {
            assert!(graph.apply(&upserts, &deleted).is_err());
            assert_eq!(graph.store.revision(), revision);
            assert_matches(&graph, &before);
        }
        Ok(())
    }
}
