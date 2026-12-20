//! One disposable graph per Vault. Its owner supplies domain-validated,
//! coalesced changes and starts a new graph on a source or revision gap.

use std::collections::BTreeSet;

use meros::{
    Commit, MerosError, ObjectMap, Provenance, Store,
    relations::{BinaryRelation, Edge, RelationChanges},
};
use uuid::Uuid;

use crate::{
    AdapterError, Result, codes,
    model::{self, RefRel, WorkUnitPayload},
};

const LINKS: BinaryRelation<'static> = RefRel::DependsOn.links().managed(Provenance::Observed);

/// A borrowed after-image. Omit dependencies only for an existing unit whose
/// edges are known to be unchanged. An explicit empty slice clears the edges.
#[derive(Clone, Copy, Debug)]
pub struct LiveUnit<'a> {
    pub id: Uuid,
    pub status: &'a str,
    pub depends_on: Option<&'a [Uuid]>,
}

/// Direct (dependent, prerequisite) changes. Removed UUIDs remain available
/// even when either endpoint was deleted by this transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DependencyChanges {
    pub removed: Vec<(Uuid, Uuid)>,
    pub added: Vec<(Uuid, Uuid)>,
}

pub struct LiveGraph {
    store: Store,
    directory: ObjectMap<Uuid>,
}

impl Default for LiveGraph {
    fn default() -> Self {
        let mut store = Store::new();
        model::register_adapter(&mut store).expect("static schemas on an empty store");
        Self {
            store,
            directory: ObjectMap::new(),
        }
    }
}

impl LiveGraph {
    /// Atomically apply a single final declaration per unit. Untouched units
    /// and retained edges preserve their Meros identity. Membership or status
    /// changes can advance the revision even when the edge delta is empty.
    pub fn apply(
        &mut self,
        upserts: &[LiveUnit<'_>],
        deleted: &[Uuid],
    ) -> Result<Commit<DependencyChanges>> {
        self.apply_inner(upserts, deleted, None)
    }

    /// Apply a validated net delta on an existing generation. The caller owns
    /// the source cursor. All endpoint and membership checks precede commit.
    pub fn apply_known(
        &mut self,
        statuses: &[LiveUnit<'_>],
        changes: &DependencyChanges,
    ) -> Result<Commit<DependencyChanges>> {
        if let Some(row) = statuses.iter().find(|row| row.depends_on.is_some()) {
            return Err(AdapterError::contract(
                codes::INVALID_REFERENCE,
                format!("unexpected declaration for {} in exact edit", row.id),
            ));
        }
        self.apply_inner(statuses, &[], Some(changes))
    }

    fn apply_inner(
        &mut self,
        upserts: &[LiveUnit<'_>],
        deleted: &[Uuid],
        known: Option<&DependencyChanges>,
    ) -> Result<Commit<DependencyChanges>> {
        self.directory
            .commit(&mut self.store, |tx, keys| -> Result<_> {
                let mut touched = BTreeSet::new();
                for unit in upserts {
                    if upserts.len() + deleted.len() > 1 && !touched.insert(unit.id) {
                        return Err(duplicate(unit.id));
                    }
                    if let Some(id) = keys.id(&unit.id) {
                        if tx.get::<WorkUnitPayload>(id)?.status == unit.status {
                            continue;
                        }
                    } else if unit.depends_on.is_none() {
                        return Err(unknown(unit.id));
                    }
                    keys.put(tx, unit.id, payload(unit.status), Provenance::Observed)?;
                }
                // Resolve forward references after allocating every new endpoint.
                let resolve = |key: &Uuid| keys.id(key).ok_or_else(|| unknown(*key));
                if let Some(delta) = known {
                    for (a, b) in &delta.removed {
                        LINKS.remove_edge(tx, resolve(a)?, resolve(b)?)?;
                    }
                    for (a, b) in &delta.added {
                        LINKS.insert_edge(tx, resolve(a)?, resolve(b)?)?;
                    }
                    return Ok(delta.clone());
                }
                let mut edges = RelationChanges::default();
                for unit in upserts {
                    let Some(dependencies) = unit.depends_on else {
                        continue;
                    };
                    let source = resolve(&unit.id)?;
                    let mut targets = Vec::with_capacity(dependencies.len());
                    for key in dependencies {
                        targets.push(keys.id(key).ok_or_else(|| {
                            AdapterError::contract(
                                codes::DANGLING_REF,
                                format!("WorkUnit {} depends on missing {key}", unit.id),
                            )
                        })?);
                    }
                    edges.extend(LINKS.reconcile(tx, source, targets)?);
                }
                // Release all outgoing references first. Surviving references to
                // deleted units fail the transaction, including every status edit.
                for &key in deleted {
                    if !touched.insert(key) {
                        return Err(duplicate(key));
                    }
                    edges.extend(LINKS.reconcile(tx, resolve(&key)?, [])?);
                }
                for key in deleted {
                    keys.remove(tx, key)?.ok_or_else(|| unknown(*key))?;
                }
                // Removed IDs still resolve inside this transaction's receipt.
                let uuid = |id| keys.key(id).copied().ok_or(MerosError::NotFound(id));
                let translate = |edge: Edge| Ok((uuid(edge.source)?, uuid(edge.target)?));
                Ok(DependencyChanges {
                    removed: edges
                        .removed
                        .into_iter()
                        .map(translate)
                        .collect::<Result<_>>()?,
                    added: edges
                        .added
                        .into_iter()
                        .map(translate)
                        .collect::<Result<_>>()?,
                })
            })
    }

    /// Query one committed payload without walking the adjacency.
    pub fn status(&self, id: Uuid) -> Result<&str> {
        let object = self.directory.id(&id).ok_or_else(|| unknown(id))?;
        Ok(&self.store.get::<WorkUnitPayload>(object)?.status)
    }
}

fn payload(status: &str) -> WorkUnitPayload {
    WorkUnitPayload {
        status: status.to_owned(),
        attributes: serde_json::Value::Null,
    }
}

fn duplicate(key: Uuid) -> AdapterError {
    AdapterError::contract(
        codes::DUPLICATE_EXTERNAL_ID,
        format!("repeated WorkUnit {key}"),
    )
}

fn unknown(key: Uuid) -> AdapterError {
    AdapterError::contract(codes::UNKNOWN_ENTITY, format!("unknown WorkUnit {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::SCHEMA_REF_DEPENDS_ON, runtime::Runtime};
    use meros::ObjectId;
    use std::{collections::BTreeMap, sync::Arc};

    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const C: Uuid = Uuid::from_u128(3);
    const D: Uuid = Uuid::from_u128(4);
    const E: Uuid = Uuid::from_u128(5);

    fn unit(id: Uuid, prerequisites: &[Uuid]) -> LiveUnit<'_> {
        LiveUnit {
            id,
            status: "todo",
            depends_on: Some(prerequisites),
        }
    }

    fn complete(id: Uuid) -> LiveUnit<'static> {
        LiveUnit {
            id,
            status: "completed",
            depends_on: None,
        }
    }

    // Independent readback of every committed endpoint and identity.
    fn edges(graph: &LiveGraph) -> BTreeMap<(Uuid, Uuid), ObjectId> {
        let mut actual = BTreeMap::new();
        for id in graph.store.relations_of(SCHEMA_REF_DEPENDS_ON).unwrap() {
            let (from, to) = meros::query::Query::new(&graph.store)
                .binding_pair(id, "source", "target")
                .unwrap()
                .unwrap();
            assert!(
                actual
                    .insert(
                        (
                            *graph.directory.key(from).unwrap(),
                            *graph.directory.key(to).unwrap()
                        ),
                        id
                    )
                    .is_none()
            );
        }
        actual
    }

    fn assert_matches(graph: &LiveGraph, expected: &[LiveUnit<'_>]) {
        assert_eq!(graph.directory.len(), expected.len());
        let mut wanted = BTreeSet::new();
        for unit in expected {
            assert_eq!(graph.status(unit.id).unwrap(), unit.status);
            assert_eq!(
                graph.directory.key(graph.directory.id(&unit.id).unwrap()),
                Some(&unit.id)
            );
            for &target in unit.depends_on.unwrap() {
                wanted.insert((unit.id, target));
            }
        }
        assert!(edges(graph).into_keys().eq(wanted));
    }

    #[test]
    fn exact_edits_preserve_untouched_identity_and_rollback_status_on_stale_edge() -> Result<()> {
        let mut graph = LiveGraph::default();
        let start = graph.apply(
            &[unit(A, &[]), unit(B, &[]), unit(C, &[]), unit(D, &[A, B])],
            &[],
        )?;
        let before = edges(&graph);
        let stale = DependencyChanges {
            removed: vec![(D, A)],
            added: vec![(D, B)],
        };
        assert!(graph.apply_known(&[complete(B)], &stale).is_err());
        assert_eq!(edges(&graph), before);
        assert_eq!(graph.status(B)?, "todo");
        let delta = DependencyChanges {
            removed: vec![(D, A)],
            added: vec![(D, C)],
        };
        let committed = graph.apply_known(&[complete(B)], &delta)?;
        assert_eq!(committed.base_revision, start.revision);
        assert_eq!(committed.value, delta);
        assert_eq!(edges(&graph)[&(D, B)], before[&(D, B)]);
        assert!(graph.apply_known(&[], &delta).is_err());
        assert_eq!(graph.status(B)?, "completed");
        Ok(())
    }

    #[test]
    fn queued_edits_preserve_revision_order_across_a_rejected_batch()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let owner = Runtime::new("live-graph", 3, LiveGraph::default)?;
        let initial = owner.submit(|graph| graph.apply(&[unit(A, &[])], &[]).map(Arc::new))?;
        let rejected = owner.submit(|graph| graph.apply(&[complete(A), complete(B)], &[]))?;
        let retry = owner.submit(|graph| graph.apply(&[complete(A)], &[]))?;
        let retry = retry.wait()??;
        assert!(retry.changed());
        assert_eq!(rejected.wait()?.unwrap_err().code(), codes::UNKNOWN_ENTITY);
        let initial = initial.wait()??;
        assert_eq!(retry.base_revision, initial.revision);
        let reader = Arc::clone(&initial);
        let shared = std::thread::spawn(move || {
            assert!(reader.changed());
            reader
        });
        assert!(Arc::ptr_eq(&initial, &shared.join().unwrap()));
        assert!(owner.execute(|graph| graph.status(A) == Ok("completed"))?);
        owner.shutdown()?;
        Ok(())
    }

    #[test]
    fn edits_preserve_unchanged_edges_and_report_deleted_uuids() -> Result<()> {
        let mut graph = LiveGraph::default();
        let empty = graph.apply(&[], &[])?;
        assert!(!empty.changed());
        let units = [unit(D, &[C, B]), unit(C, &[A]), unit(B, &[A]), unit(A, &[])];
        let initial = graph.apply(&units, &[])?;
        assert!(initial.changed());
        assert_eq!(initial.value.added.len(), 4);
        assert_eq!(initial.base_revision, empty.revision);
        assert_matches(&graph, &units);
        let before = edges(&graph);
        let reordered = graph.apply(&[unit(D, &[B, C])], &[])?;
        assert!(!reordered.changed());
        assert_eq!(reordered.value, DependencyChanges::default());
        assert_eq!(reordered.revision, initial.revision);
        let status = graph.apply(&[complete(A), complete(B)], &[])?;
        assert!(status.changed());
        assert_eq!(status.value, DependencyChanges::default());
        assert_eq!(status.base_revision, initial.revision);
        assert_eq!(status.revision.as_u64(), initial.revision.as_u64() + 1);
        assert_eq!(edges(&graph), before);
        assert!(!graph.apply(&[complete(B)], &[])?.changed());
        let rewire = graph.apply(&[unit(D, &[B, A])], &[])?;
        assert_eq!(rewire.value.removed, [(D, C)]);
        assert_eq!(rewire.value.added, [(D, A)]);
        assert_eq!(rewire.base_revision, status.revision);
        assert_eq!(edges(&graph)[&(D, B)], before[&(D, B)]);
        let a = graph.directory.id(&A).unwrap();
        let edit = graph.apply(&[unit(B, &[]), unit(D, &[B])], &[A, C])?;
        assert_eq!(
            edit.value.removed.into_iter().collect::<BTreeSet<_>>(),
            BTreeSet::from([(C, A), (D, A), (B, A)])
        );
        assert!(edit.value.added.is_empty());
        assert_matches(&graph, &[unit(B, &[]), unit(D, &[B])]);
        assert_eq!(graph.status(A).unwrap_err().code(), codes::UNKNOWN_ENTITY);
        graph.apply(&units, &[])?;
        assert_ne!(graph.directory.id(&A).unwrap(), a);
        assert_eq!(graph.directory.key(a), None);
        assert_matches(&graph, &units);
        graph.apply(&[], &[B, C, A, D])?;
        assert_matches(&graph, &[]);
        Ok(())
    }

    #[test]
    fn a_surviving_reference_rolls_back_edits_edges_insertions_and_deletions() -> Result<()> {
        let mut graph = LiveGraph::default();
        let units = [unit(A, &[]), unit(B, &[A]), unit(C, &[A]), unit(D, &[A])];
        let revision = graph.apply(&units, &[])?.revision;
        let directory = graph.directory.clone();
        let original = edges(&graph);
        let changes = [
            LiveUnit {
                status: "completed",
                ..unit(D, &[E])
            },
            unit(E, &[]),
        ];
        // C still refers to A. B was already removed when Meros rejects A.
        let err = graph.apply(&changes, &[B, A]).unwrap_err();
        assert!(matches!(
            err,
            AdapterError::Meros(meros::MerosError::Referenced { .. })
        ));
        assert_eq!(graph.store.revision(), revision);
        assert_eq!(graph.directory, directory);
        assert_eq!(edges(&graph), original);
        assert_matches(&graph, &units);
        let retry = graph.apply(&changes, &[B, A, C])?;
        assert_eq!(retry.value.added, [(D, E)]);
        assert_eq!(retry.base_revision, revision);
        assert_eq!(retry.revision.as_u64(), revision.as_u64() + 1);
        assert_matches(&graph, &changes);
        Ok(())
    }

    #[test]
    fn malformed_batches_do_not_change_the_committed_view() -> Result<()> {
        let mut graph = LiveGraph::default();
        let before = [unit(A, &[])];
        let revision = graph.apply(&before, &[])?.revision;
        for (upserts, deleted, code) in [
            (
                vec![complete(A), complete(A)],
                vec![],
                codes::DUPLICATE_EXTERNAL_ID,
            ),
            (vec![complete(A)], vec![A], codes::DUPLICATE_EXTERNAL_ID),
            (vec![], vec![A, A], codes::DUPLICATE_EXTERNAL_ID),
            (vec![complete(A)], vec![B], codes::UNKNOWN_ENTITY),
            (
                vec![complete(A), complete(B)],
                vec![],
                codes::UNKNOWN_ENTITY,
            ),
            (
                vec![complete(A), unit(B, &[A, A])],
                vec![],
                codes::INVALID_REFERENCE,
            ),
            (
                vec![complete(A), unit(B, &[C])],
                vec![],
                codes::DANGLING_REF,
            ),
        ] {
            assert_eq!(graph.apply(&upserts, &deleted).unwrap_err().code(), code);
            assert_eq!(graph.store.revision(), revision);
            assert_matches(&graph, &before);
        }
        Ok(())
    }
}
