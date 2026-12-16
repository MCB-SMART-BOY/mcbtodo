//! Read-only projection of a v1 snapshot into a fresh Meros memory Store.
//!
//! Vault Markdown remains the only authority. This store is a disposable
//! read-only projection/generation built inside one Meros transaction; it has
//! no write-back path to mcbtodo.

use std::collections::BTreeMap;

use meros_core::{MerosError, ObjectId, Provenance, Store, Transaction};
use serde_json::Value;

use crate::{
    error::{AdapterError, Result},
    graph::{GraphData, GraphError},
    model::{
        self, CalendarEventPayload, EntityKind, InboxEntryPayload, ProjectPayload, RefRel,
        ReminderPayload, TaskPayload, WorkUnitPayload,
    },
    snapshot::{Manifest, Snapshot, SnapshotRecord, read_snapshot_dir, validate_snapshot},
};

/// Business UUID -> Meros ObjectId external identity map.
pub type Directory = BTreeMap<String, ObjectId>;

/// Meros ObjectId -> external `(kind, business UUID)` reverse map.
pub type ReverseDirectory = BTreeMap<ObjectId, (EntityKind, String)>;

/// One disposable read-only generation held in a Meros Store.
pub struct ProjectionIndex {
    manifest: Manifest,
    store: Store,
    directory: Directory,
    reverse: ReverseDirectory,
    relation_count: usize,
}

impl ProjectionIndex {
    pub fn from_snapshot_dir(dir: &std::path::Path) -> Result<Self> {
        let snapshot = read_snapshot_dir(dir)?;
        Self::stage_snapshot(&snapshot)
    }

    /// Validate a caller-supplied structured snapshot, then stage it in one
    /// Meros transaction. Invalid snapshots return a contract diagnostic
    /// instead of panicking or partially updating state.
    pub fn from_snapshot(snapshot: &Snapshot) -> Result<Self> {
        validate_snapshot(snapshot)?;
        Self::stage_snapshot(snapshot)
    }

    /// Validate canonical snapshot bytes once and stage the resulting snapshot.
    ///
    /// This is the direct in-memory entry point used by production callers
    /// that captured a projection without writing snapshot files.
    pub fn from_snapshot_bytes(manifest_bytes: &[u8], records_bytes: &[u8]) -> Result<Self> {
        let snapshot = crate::snapshot::validate_snapshot_bytes(manifest_bytes, records_bytes)?;
        Self::stage_snapshot(&snapshot)
    }

    fn stage_snapshot(snapshot: &Snapshot) -> Result<Self> {
        let mut store = Store::new();
        model::register_adapter(&mut store)?;
        let mut directory = Directory::new();
        let mut reverse = ReverseDirectory::new();
        let relation_count;
        {
            let mut tx = store.begin_transaction();
            for record in &snapshot.records {
                let object_id = insert_record(&mut tx, record)?;
                directory.insert(record.id.clone(), object_id);
                reverse.insert(object_id, (record.kind, record.id.clone()));
            }
            relation_count = insert_relations(&mut tx, &snapshot.records, &directory)?;
            tx.commit()?;
        }
        Ok(Self {
            manifest: snapshot.manifest.clone(),
            store,
            directory,
            reverse,
            relation_count,
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn directory(&self) -> &Directory {
        &self.directory
    }

    pub fn relation_count(&self) -> usize {
        self.relation_count
    }

    /// Query the WorkUnit `depends_on` graph from the Meros relation store.
    pub fn work_unit_graph(&self) -> std::result::Result<GraphData, GraphError> {
        GraphData::from_store(&self.store, &self.reverse)
    }

    /// Read an entity's refs back from Meros relations in external coordinates.
    pub fn references_of(&self, business_id: &str) -> Result<Vec<(RefRel, EntityKind, String)>> {
        let source = self.directory.get(business_id).copied().ok_or_else(|| {
            AdapterError::contract(crate::error::codes::INVALID_RECORD, "unknown entity")
        })?;
        let mut refs = Vec::new();
        for schema_key in model::SCHEMA_KEYS {
            let rel = model::rel_from_schema(schema_key).ok_or_else(|| {
                AdapterError::contract(
                    crate::error::codes::INVALID_REFERENCE,
                    format!("unknown relation schema {schema_key}"),
                )
            })?;
            let relations: Vec<ObjectId> = self
                .store
                .involving_role(schema_key, "source", source)?
                .collect();
            for relation in relations {
                let mut target = None;
                for (role, object) in self.store.bindings_of(relation)? {
                    if role == "target" {
                        target = Some(object);
                    }
                }
                let target = target.ok_or(MerosError::MissingRole {
                    schema: schema_key.to_owned(),
                    role: "target".to_owned(),
                })?;
                let (target_kind, target_id) = self
                    .reverse
                    .get(&target)
                    .cloned()
                    .ok_or(MerosError::NotFound(target))?;
                refs.push((rel, target_kind, target_id));
            }
        }
        refs.sort();
        Ok(refs)
    }
}

pub(crate) fn insert_record(
    tx: &mut Transaction<'_>,
    record: &SnapshotRecord,
) -> std::result::Result<ObjectId, MerosError> {
    match record.kind {
        EntityKind::Project => tx.insert(
            ProjectPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::Task => tx.insert(
            TaskPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::WorkUnit => tx.insert(
            WorkUnitPayload {
                status: work_unit_status(&record.attributes),
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::CalendarEvent => tx.insert(
            CalendarEventPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::Reminder => tx.insert(
            ReminderPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::InboxEntry => tx.insert(
            InboxEntryPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
    }
}

pub(crate) fn insert_relations(
    tx: &mut Transaction<'_>,
    records: &[SnapshotRecord],
    directory: &Directory,
) -> Result<usize> {
    let mut count = 0;
    for record in records {
        let source = *directory.get(&record.id).ok_or_else(|| {
            AdapterError::contract(
                crate::error::codes::INVALID_RECORD,
                format!("record {} is missing from the staging directory", record.id),
            )
        })?;
        for reference in &record.refs {
            let target = *directory.get(&reference.target_id).ok_or_else(|| {
                AdapterError::contract(
                    crate::error::codes::DANGLING_REF,
                    format!(
                        "record {} references missing target {}",
                        record.id, reference.target_id
                    ),
                )
            })?;
            tx.insert_relation(
                reference.rel.schema_key(),
                &[("source", source), ("target", target)],
                Provenance::Observed,
            )?;
            count += 1;
        }
    }
    Ok(count)
}

pub(crate) fn validate_staging_identities(snapshot: &Snapshot) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for record in &snapshot.records {
        if !seen.insert(record.id.as_str()) {
            return Err(AdapterError::contract(
                crate::error::codes::DUPLICATE_EXTERNAL_ID,
                format!("duplicate external UUID {}", record.id),
            ));
        }
    }
    Ok(())
}

pub(crate) fn work_unit_status(attributes: &Value) -> String {
    attributes
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
