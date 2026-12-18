//! Read-only projection of a v1 snapshot into a fresh Meros memory Store.
//!
//! Vault Markdown remains the only authority. This store is a disposable
//! read-only projection/generation built inside one Meros transaction; it has
//! no write-back path to mcbtodo.

use std::collections::{BTreeMap, HashMap};

use meros::{BoundStore, MerosError, ObjectId, Provenance, Store, StoreId, Transaction};
use serde_json::Value;

use crate::{
    error::{AdapterError, Result, codes},
    graph::{GraphData, GraphError},
    identity::{DirectoryEntry, ExternalKey, ExternalRef, Tombstone},
    model::{
        self, CalendarEventPayload, EntityKind, InboxEntryPayload, ProjectPayload, RefRel,
        ReminderPayload, SCHEMA_KEYS, TaskPayload, WorkUnitPayload,
    },
    snapshot::{
        Manifest, Snapshot, SnapshotDigests, SnapshotRecord, SnapshotRef, ValidatedSnapshot,
        read_snapshot_dir, validate_snapshot, validate_with_digests,
    },
};

pub use crate::state::{GenerationSummary, ImportOutcome};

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
            for relation in self.store.involving_role(schema_key, "source", source)? {
                let target = model::relation_target(&self.store, schema_key, relation)?;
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

pub(crate) fn update_record(
    tx: &mut Transaction<'_>,
    object_id: ObjectId,
    record: &SnapshotRecord,
) -> std::result::Result<(), MerosError> {
    match record.kind {
        EntityKind::Project => tx.update_payload(
            object_id,
            ProjectPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::Task => tx.update_payload(
            object_id,
            TaskPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::WorkUnit => tx.update_payload(
            object_id,
            WorkUnitPayload {
                status: work_unit_status(&record.attributes),
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::CalendarEvent => tx.update_payload(
            object_id,
            CalendarEventPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::Reminder => tx.update_payload(
            object_id,
            ReminderPayload {
                attributes: record.attributes.clone(),
            },
            Provenance::Observed,
        ),
        EntityKind::InboxEntry => tx.update_payload(
            object_id,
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

/// Inputs controlling one consumer import or update. Default performs no
/// failure injection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// Test hook: abort staging after exactly this many entity mutations.
    /// The staging transaction rolls back and no published state changes.
    pub inject_failure_after_inserts: Option<usize>,
}

/// One published generation: its own bound Meros store plus its directory and
/// reverse index. A full rebuild publishes a fresh store; an incremental
/// update mutates the same bound store atomically and publishes new metadata.
#[derive(Debug)]
pub struct PublishedGeneration {
    generation: u64,
    store_id: StoreId,
    vault_id: String,
    snapshot_id: String,
    content_digest: String,
    manifest: Manifest,
    store: BoundStore,
    directory: BTreeMap<ExternalKey, DirectoryEntry>,
    reverse_directory: ReverseDirectory,
    counts_by_kind: BTreeMap<String, usize>,
    relation_counts: BTreeMap<String, usize>,
}

impl PublishedGeneration {
    /// A validated record has at most one reference per (relation, target).
    /// Keep the Meros IDs so unchanged relations can survive an update.
    fn outgoing(&self, source: ObjectId) -> Result<BTreeMap<(RefRel, EntityKind, &str), ObjectId>> {
        let store: &Store = &self.store;
        let mut refs = BTreeMap::new();
        for schema in SCHEMA_KEYS {
            let rel = model::rel_from_schema(schema).expect("registered adapter schema");
            for relation in store.involving_role(schema, "source", source)? {
                let target = model::relation_target(store, schema, relation)?;
                let (kind, id) = self.reverse_directory.get(&target).ok_or_else(|| {
                    AdapterError::contract(
                        codes::MEROS_STORE_ERROR,
                        "relation target missing from directory",
                    )
                })?;
                refs.insert((rel, *kind, id.as_str()), relation);
            }
        }
        Ok(refs)
    }
}

struct Edit<'a> {
    key: ExternalKey,
    record: &'a SnapshotRecord,
    digest: &'a String,
    existing: Option<ObjectId>,
    links: Vec<&'a SnapshotRef>,
}

/// Read-only projection consumer with staged generation replacement,
/// external identity directory, tombstones and transactional updates.
#[derive(Debug, Default)]
pub struct ProjectionConsumer {
    current: Option<PublishedGeneration>,
    tombstones: BTreeMap<ExternalKey, Tombstone>,
    work_unit_status_changes: Option<Vec<(String, String)>>,
}

impl ProjectionConsumer {
    /// Create an empty consumer with no current generation.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read and validate a snapshot directory without modifying the consumer.
    pub fn check_snapshot_dir(dir: &std::path::Path) -> Result<Snapshot> {
        read_snapshot_dir(dir)
    }

    /// Import a snapshot directory from disk (read-only on the snapshot).
    pub fn import_snapshot_dir(&mut self, dir: &std::path::Path) -> Result<ImportOutcome> {
        self.import_snapshot_dir_with_options(dir, &ImportOptions::default())
    }

    /// Import a snapshot directory with optional injected failure.
    pub fn import_snapshot_dir_with_options(
        &mut self,
        dir: &std::path::Path,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        self.import_validated(&ValidatedSnapshot::from_dir(dir)?, options)
    }

    /// Import an already structured snapshot into a fresh store (full build).
    ///
    /// The snapshot is validated with the single contract validator before
    /// any consumer state changes. A different `vault_id` is rejected without
    /// touching the current generation.
    pub fn import_snapshot(
        &mut self,
        snapshot: &Snapshot,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        let digests = validate_with_digests(snapshot)?;
        self.import_prepared(snapshot, &digests, options)
    }

    /// Import a verified snapshot without re-encoding or revalidating it.
    pub fn import_validated(
        &mut self,
        snapshot: &ValidatedSnapshot,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        self.import_prepared(snapshot.snapshot(), &snapshot.digests, options)
    }

    fn import_prepared(
        &mut self,
        snapshot: &Snapshot,
        digests: &SnapshotDigests,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        let manifest = &snapshot.manifest;
        if let Some(current) = &self.current {
            if current.vault_id != manifest.vault_id {
                return Err(AdapterError::contract(
                    codes::VAULT_ID_MISMATCH,
                    format!(
                        "consumer already projects vault {}; cannot switch to vault {}",
                        current.vault_id, manifest.vault_id
                    ),
                ));
            }
            if current.snapshot_id == manifest.snapshot_id {
                self.work_unit_status_changes = None;
                return Ok(ImportOutcome::Replayed(self.summary()));
            }
        }

        let generation = self
            .current
            .as_ref()
            .map(|current| current.generation + 1)
            .unwrap_or(1);
        let store_id = StoreId::new(format!(
            "mcbtodo-projection/{}/generation/{}",
            manifest.vault_id, generation
        ))
        .map_err(|error| {
            AdapterError::contract(
                codes::MEROS_STORE_ERROR,
                format!("invalid StoreId: {error}"),
            )
        })?;

        // Staging stays local until commit; no published state changes early.
        let mut store = BoundStore::new(store_id.clone());
        model::register_adapter(&mut store)?;
        let mut directory: BTreeMap<ExternalKey, DirectoryEntry> = BTreeMap::new();
        let mut reverse_directory: ReverseDirectory = BTreeMap::new();
        let mut relation_counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut object_by_id: Directory = BTreeMap::new();

        let mut tx = store.begin_transaction();
        for (inserted, record) in snapshot.records.iter().enumerate() {
            if options
                .inject_failure_after_inserts
                .is_some_and(|limit| inserted >= limit)
            {
                tx.rollback();
                return Err(AdapterError::contract(
                    codes::INJECTED_BUILD_FAILURE,
                    format!(
                        "injected failure after {inserted} entity insert(s) in staging generation {generation}"
                    ),
                ));
            }
            let object_id = insert_record(&mut tx, record)?;
            let record_digest = digests.records[inserted].clone();
            object_by_id.insert(record.id.clone(), object_id);
            let key = ExternalKey::new(manifest.vault_id.clone(), record.kind, record.id.clone());
            directory.insert(
                key.clone(),
                DirectoryEntry {
                    key,
                    store_id: store_id.clone(),
                    object_id,
                    generation,
                    snapshot_id: manifest.snapshot_id.clone(),
                    record_digest,
                },
            );
            reverse_directory.insert(object_id, (record.kind, record.id.clone()));
        }
        if let Err(error) = insert_relations(&mut tx, &snapshot.records, &object_by_id) {
            tx.rollback();
            return Err(error);
        }
        for record in &snapshot.records {
            for reference in &record.refs {
                *relation_counts.entry(reference.rel.as_str()).or_default() += 1;
            }
        }
        tx.commit()?;

        let counts_by_kind: BTreeMap<String, usize> = snapshot
            .counts_by_kind()
            .into_iter()
            .map(|(kind, count)| (kind.to_owned(), count))
            .collect();
        let relation_counts = relation_counts
            .into_iter()
            .map(|(rel, count)| (rel.to_owned(), count))
            .collect();
        if let Some(current) = &self.current {
            for (key, entry) in &current.directory {
                if !directory.contains_key(key) {
                    self.tombstones.insert(
                        key.clone(),
                        Tombstone {
                            key: key.clone(),
                            previous_store_id: entry.store_id.clone(),
                            previous_object_id: entry.object_id,
                            previous_generation: entry.generation,
                            previous_snapshot_id: entry.snapshot_id.clone(),
                            removed_by_generation: generation,
                            removed_by_snapshot_id: manifest.snapshot_id.clone(),
                        },
                    );
                }
            }
        }
        for key in directory.keys() {
            self.tombstones.remove(key);
        }

        self.current = Some(PublishedGeneration {
            generation,
            store_id,
            vault_id: manifest.vault_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            content_digest: digests.content.clone(),
            manifest: snapshot.manifest.clone(),
            store,
            directory,
            reverse_directory,
            counts_by_kind,
            relation_counts,
        });
        self.work_unit_status_changes = None;
        Ok(ImportOutcome::Published(self.summary()))
    }

    /// Apply a snapshot as an incremental update in one Meros transaction.
    ///
    /// Unchanged records keep their `ObjectId`; changed records update their
    /// payload and only the references that changed; added records are
    /// inserted and absent records are removed with tombstones recorded. Any
    /// validation or injected failure rolls the transaction back and leaves
    /// the published generation untouched.
    pub fn update_snapshot_dir(&mut self, dir: &std::path::Path) -> Result<ImportOutcome> {
        self.update_snapshot_dir_with_options(dir, &ImportOptions::default())
    }

    /// Incremental update from disk with optional injected failure.
    pub fn update_snapshot_dir_with_options(
        &mut self,
        dir: &std::path::Path,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        self.update_validated(&ValidatedSnapshot::from_dir(dir)?, options)
    }

    /// Apply an already structured snapshot incrementally to the current store.
    pub fn update_snapshot(
        &mut self,
        snapshot: &Snapshot,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        if self.current.is_none() {
            return Err(no_generation());
        }
        let digests = validate_with_digests(snapshot)?;
        self.update_prepared(snapshot, &digests, options)
    }

    /// Update the current generation from previously verified canonical bytes.
    pub fn update_validated(
        &mut self,
        snapshot: &ValidatedSnapshot,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        self.update_prepared(snapshot.snapshot(), &snapshot.digests, options)
    }

    fn update_prepared(
        &mut self,
        snapshot: &Snapshot,
        digests: &SnapshotDigests,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        let current = self.current.as_mut().ok_or_else(no_generation)?;
        let manifest = &snapshot.manifest;
        if current.vault_id != manifest.vault_id {
            return Err(AdapterError::contract(
                codes::VAULT_ID_MISMATCH,
                format!(
                    "consumer already projects vault {}; cannot switch to vault {}",
                    current.vault_id, manifest.vault_id
                ),
            ));
        }
        if current.snapshot_id == manifest.snapshot_id {
            self.work_unit_status_changes = Some(Vec::new());
            return Ok(ImportOutcome::Replayed(self.summary()));
        }
        let generation = current.generation + 1;

        // Compare borrowed identities for the whole snapshot. Only changed or
        // removed sources need a lookup in the Meros relation index.
        let mut unseen: HashMap<_, _> = current
            .directory
            .iter()
            .map(|(key, entry)| ((key.kind, key.business_id.as_str()), entry))
            .collect();
        let mut edits = Vec::new();
        let mut unlinks = Vec::new();
        for (record, digest) in snapshot.records.iter().zip(&digests.records) {
            let previous = unseen.remove(&(record.kind, record.id.as_str()));
            if previous.is_some_and(|entry| &entry.record_digest == digest) {
                continue;
            }
            let existing = previous.map(|entry| entry.object_id);
            let mut outgoing = match existing {
                Some(id) => current.outgoing(id)?,
                None => BTreeMap::new(),
            };
            let mut links = Vec::new();
            for reference in &record.refs {
                let identity = (
                    reference.rel,
                    reference.target_kind,
                    reference.target_id.as_str(),
                );
                if outgoing.remove(&identity).is_none() {
                    links.push(reference);
                }
            }
            unlinks.extend(outgoing.into_iter().map(|((rel, _, _), id)| (rel, id)));
            edits.push(Edit {
                key: ExternalKey::new(&manifest.vault_id, record.kind, &record.id),
                record,
                digest,
                existing,
                links,
            });
        }
        let mut removed: Vec<_> = unseen
            .into_values()
            .map(|entry| entry.key.clone())
            .collect();
        removed.sort_unstable();
        for key in &removed {
            let outgoing = current.outgoing(current.directory[key].object_id)?;
            unlinks.extend(outgoing.into_iter().map(|((rel, _, _), id)| (rel, id)));
        }

        // Validation ruled out references to absent targets. Remove obsolete
        // edges first, then insert every new endpoint before linking it.
        let check_failure = |processed| {
            if options.inject_failure_after_inserts == Some(processed) {
                return Err(AdapterError::contract(
                    codes::INJECTED_BUILD_FAILURE,
                    format!(
                        "injected failure after {processed} incremental entity mutation(s) in generation {generation}"
                    ),
                ));
            }
            Ok(())
        };
        check_failure(0)?;
        let mut inserted = BTreeMap::new();
        let mut tx = current.store.begin_transaction();
        for &(_, id) in &unlinks {
            tx.remove(id)?;
        }
        for (index, edit) in edits.iter().enumerate() {
            if let Some(id) = edit.existing {
                update_record(&mut tx, id, edit.record)?;
            } else {
                inserted.insert(
                    edit.record.id.as_str(),
                    insert_record(&mut tx, edit.record)?,
                );
            }
            check_failure(index + 1)?;
        }
        for (index, key) in removed.iter().enumerate() {
            tx.remove(current.directory[key].object_id)?;
            check_failure(edits.len() + index + 1)?;
        }
        for edit in &edits {
            let source = edit
                .existing
                .unwrap_or_else(|| inserted[edit.record.id.as_str()]);
            for reference in &edit.links {
                let target = inserted
                    .get(reference.target_id.as_str())
                    .copied()
                    .or_else(|| {
                        let key = ExternalKey::new(
                            &manifest.vault_id,
                            reference.target_kind,
                            &reference.target_id,
                        );
                        current.directory.get(&key).map(|entry| entry.object_id)
                    })
                    .ok_or_else(|| {
                        AdapterError::contract(
                            codes::MEROS_STORE_ERROR,
                            "internal update ref target missing",
                        )
                    })?;
                tx.insert_relation(
                    reference.rel.schema_key(),
                    &[("source", source), ("target", target)],
                    Provenance::Observed,
                )?;
            }
        }
        tx.commit()?;

        // A cached task graph remains usable only if its node and edge sets
        // are unchanged. A failed payload lookup also forces a full read.
        self.work_unit_status_changes =
            if removed.iter().any(|key| key.kind == EntityKind::WorkUnit)
                || unlinks.iter().any(|(rel, _)| *rel == RefRel::DependsOn)
            {
                None
            } else {
                let store: &Store = &current.store;
                edits
                    .iter()
                    .filter(|edit| edit.key.kind == EntityKind::WorkUnit)
                    .map(|edit| {
                        if edit.links.iter().any(|link| link.rel == RefRel::DependsOn) {
                            return None;
                        }
                        let payload = store.get::<WorkUnitPayload>(edit.existing?).ok()?;
                        Some((edit.key.business_id.clone(), payload.status.clone()))
                    })
                    .collect()
            };

        // Nothing published before commit. Update indices and counters only
        // for the delta, keeping original metadata for tombstones.
        for (rel, _) in unlinks {
            let count = current
                .relation_counts
                .get_mut(rel.as_str())
                .expect("existing relation");
            *count -= 1;
            if *count == 0 {
                current.relation_counts.remove(rel.as_str());
            }
        }
        for key in removed {
            let previous = current.directory.remove(&key).expect("existing key");
            current.reverse_directory.remove(&previous.object_id);
            *current
                .counts_by_kind
                .get_mut(key.kind.as_str())
                .expect("registered kind") -= 1;
            self.tombstones.insert(
                key,
                Tombstone {
                    key: previous.key,
                    previous_store_id: previous.store_id,
                    previous_object_id: previous.object_id,
                    previous_generation: previous.generation,
                    previous_snapshot_id: previous.snapshot_id,
                    removed_by_generation: generation,
                    removed_by_snapshot_id: manifest.snapshot_id.clone(),
                },
            );
        }
        for edit in edits {
            for reference in edit.links {
                *current
                    .relation_counts
                    .entry(reference.rel.as_str().to_owned())
                    .or_default() += 1;
            }
            if let Some(entry) = current.directory.get_mut(&edit.key) {
                entry.record_digest.clone_from(edit.digest);
            } else {
                let object_id = inserted[edit.record.id.as_str()];
                let key = edit.key;
                *current
                    .counts_by_kind
                    .get_mut(key.kind.as_str())
                    .expect("registered kind") += 1;
                self.tombstones.remove(&key);
                current
                    .reverse_directory
                    .insert(object_id, (key.kind, key.business_id.clone()));
                current.directory.insert(
                    key.clone(),
                    DirectoryEntry {
                        key,
                        store_id: current.store_id.clone(),
                        object_id,
                        generation,
                        snapshot_id: manifest.snapshot_id.clone(),
                        record_digest: edit.digest.clone(),
                    },
                );
            }
        }
        // DirectoryEntry exposes the generation and snapshot ID for *all*
        // records, including unchanged ones. Reuse its allocated strings.
        for entry in current.directory.values_mut() {
            entry.generation = generation;
            entry.snapshot_id.clone_from(&manifest.snapshot_id);
        }
        current.generation = generation;
        current.snapshot_id.clone_from(&manifest.snapshot_id);
        current.content_digest.clone_from(&digests.content);
        current.manifest = manifest.clone();
        Ok(ImportOutcome::Published(self.summary()))
    }

    /// Updated WorkUnit UUIDs and committed statuses from the last successful
    /// incremental update, including edits that kept the same status. Apply
    /// only to a graph of the immediately preceding generation. A replay
    /// yields an empty slice. Imports and topology changes require a full
    /// graph read and return `None`. Failed updates preserve the last result.
    pub fn work_unit_status_changes(&self) -> Option<&[(String, String)]> {
        self.work_unit_status_changes.as_deref()
    }

    /// Current generation number, if any.
    pub fn generation(&self) -> Option<u64> {
        self.current.as_ref().map(|current| current.generation)
    }

    /// Current committed store revision (0 before any generation).
    pub fn revision(&self) -> u64 {
        self.current
            .as_ref()
            .map(|current| current.store.revision().as_u64())
            .unwrap_or(0)
    }

    pub fn vault_id(&self) -> Option<&str> {
        self.current
            .as_ref()
            .map(|current| current.vault_id.as_str())
    }

    pub fn snapshot_id(&self) -> Option<&str> {
        self.current
            .as_ref()
            .map(|current| current.snapshot_id.as_str())
    }

    pub fn content_digest(&self) -> Option<&str> {
        self.current
            .as_ref()
            .map(|current| current.content_digest.as_str())
    }

    pub fn manifest(&self) -> Option<&Manifest> {
        self.current.as_ref().map(|current| &current.manifest)
    }

    /// Borrow the current read-only in-memory Meros store for diagnostics.
    pub fn store(&self) -> Option<&Store> {
        self.current.as_ref().map(|current| &*current.store)
    }

    /// Summary of the current generation.
    pub fn summary(&self) -> GenerationSummary {
        let Some(current) = &self.current else {
            return GenerationSummary {
                generation: 0,
                vault_id: String::new(),
                snapshot_id: String::new(),
                content_digest: String::new(),
                entity_count: 0,
                relation_count: 0,
                counts_by_kind: BTreeMap::new(),
                relation_counts: BTreeMap::new(),
                tombstone_count: self.tombstones.len(),
                revision: 0,
            };
        };
        GenerationSummary {
            generation: current.generation,
            vault_id: current.vault_id.clone(),
            snapshot_id: current.snapshot_id.clone(),
            content_digest: current.content_digest.clone(),
            entity_count: current.directory.len(),
            relation_count: current.relation_counts.values().sum(),
            counts_by_kind: current.counts_by_kind.clone(),
            relation_counts: current.relation_counts.clone(),
            tombstone_count: self.tombstones.len(),
            revision: current.store.revision().as_u64(),
        }
    }

    /// Active external identity directory of the current generation.
    pub fn directory(&self) -> Option<&BTreeMap<ExternalKey, DirectoryEntry>> {
        self.current.as_ref().map(|current| &current.directory)
    }

    /// Tombstones accumulated in the consumer-owned directory.
    pub fn tombstones(&self) -> &BTreeMap<ExternalKey, Tombstone> {
        &self.tombstones
    }

    /// Look up a directory entry by full external key.
    pub fn entry(&self, key: &ExternalKey) -> Option<&DirectoryEntry> {
        self.current
            .as_ref()
            .and_then(|current| current.directory.get(key))
    }

    /// Look up a directory entry in the current vault by kind and business UUID.
    pub fn entry_by_business_id(
        &self,
        kind: EntityKind,
        business_id: &str,
    ) -> Option<&DirectoryEntry> {
        let current = self.current.as_ref()?;
        let key = ExternalKey::new(current.vault_id.clone(), kind, business_id);
        current.directory.get(&key)
    }

    /// Read an entity's references from the Meros relation projection,
    /// translated back to business UUIDs through the reverse directory.
    pub fn references_of(&self, kind: EntityKind, business_id: &str) -> Result<Vec<ExternalRef>> {
        let current = self.current.as_ref().ok_or_else(|| {
            AdapterError::contract(
                codes::NO_GENERATION,
                "no projection generation is published",
            )
        })?;
        let key = ExternalKey::new(current.vault_id.clone(), kind, business_id);
        let entry = current.directory.get(&key).ok_or_else(|| {
            AdapterError::contract(
                codes::UNKNOWN_ENTITY,
                format!(
                    "{} {business_id} is not in the current generation",
                    kind.as_str()
                ),
            )
        })?;
        Ok(current
            .outgoing(entry.object_id)?
            .into_keys()
            .map(|(rel, target_kind, id)| ExternalRef {
                rel,
                target_kind,
                target_business_id: id.to_owned(),
            })
            .collect())
    }

    /// Query the WorkUnit `depends_on` graph over the current generation.
    pub fn work_unit_graph(&self) -> std::result::Result<GraphData, GraphError> {
        let current = self
            .current
            .as_ref()
            .ok_or_else(|| GraphError::Store("no projection generation is published".to_owned()))?;
        let store: &Store = &current.store;
        GraphData::from_store(store, &current.reverse_directory)
    }
}

fn no_generation() -> AdapterError {
    AdapterError::contract(
        codes::NO_GENERATION,
        "incremental update requires an existing published generation",
    )
}
