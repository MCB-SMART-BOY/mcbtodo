//! Read-only projection of a v1 snapshot into a fresh Meros memory Store.
//!
//! Vault Markdown remains the only authority. This store is a disposable
//! read-only projection/generation built inside one Meros transaction; it has
//! no write-back path to mcbtodo.

use std::collections::{BTreeMap, BTreeSet};

use meros_core::{BoundStore, MerosError, ObjectId, Provenance, Store, StoreId, Transaction};
use serde_json::Value;

use crate::{
    error::{AdapterError, Result, codes},
    graph::{GraphData, GraphError},
    identity::{DirectoryEntry, ExternalKey, ExternalRef, Tombstone},
    model::{
        self, CalendarEventPayload, EntityKind, InboxEntryPayload, ProjectPayload, RefRel,
        ReminderPayload, SCHEMA_KEYS, TaskPayload, WorkUnitPayload,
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

/// Counts and identifiers of one published generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationSummary {
    pub generation: u64,
    pub vault_id: String,
    pub snapshot_id: String,
    pub content_digest: String,
    pub entity_count: usize,
    pub relation_count: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
    pub relation_counts: BTreeMap<String, usize>,
    pub tombstone_count: usize,
    /// Committed store revision after the generation was published.
    pub revision: u64,
}

/// Result of an import/update: newly staged/published or idempotent replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    Published(GenerationSummary),
    Replayed(GenerationSummary),
}

impl ImportOutcome {
    pub fn summary(&self) -> &GenerationSummary {
        match self {
            Self::Published(summary) | Self::Replayed(summary) => summary,
        }
    }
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

/// Read-only projection consumer with staged generation replacement,
/// external identity directory, tombstones and transactional updates.
#[derive(Debug, Default)]
pub struct ProjectionConsumer {
    current: Option<PublishedGeneration>,
    tombstones: BTreeMap<ExternalKey, Tombstone>,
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
        let snapshot = read_snapshot_dir(dir)?;
        self.import_snapshot(&snapshot, options)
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
        validate_snapshot(snapshot)?;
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
        let mut relation_counts: BTreeMap<String, usize> = BTreeMap::new();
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
            let object_id = insert_record(&mut tx, record).map_err(meros_error)?;
            let record_digest = record.record_digest()?;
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
                *relation_counts
                    .entry(reference.rel.as_str().to_owned())
                    .or_insert(0) += 1;
            }
        }
        if let Err(error) = tx.commit() {
            return Err(meros_error(error));
        }

        let counts_by_kind: BTreeMap<String, usize> = snapshot
            .counts_by_kind()
            .into_iter()
            .map(|(kind, count)| (kind.to_owned(), count))
            .collect();
        let relation_count: usize = relation_counts.values().sum();

        let mut tombstones = self.tombstones.clone();
        if let Some(current) = &self.current {
            let new_keys: BTreeSet<ExternalKey> = directory.keys().cloned().collect();
            for (key, entry) in &current.directory {
                if key.vault_id == manifest.vault_id && !new_keys.contains(key) {
                    tombstones.insert(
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
            tombstones.remove(key);
        }

        let summary = GenerationSummary {
            generation,
            vault_id: manifest.vault_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            content_digest: snapshot.content_digest()?,
            entity_count: snapshot.records.len(),
            relation_count,
            counts_by_kind: counts_by_kind.clone(),
            relation_counts: relation_counts.clone(),
            tombstone_count: tombstones.len(),
            revision: store.revision().as_u64(),
        };
        self.current = Some(PublishedGeneration {
            generation,
            store_id,
            vault_id: manifest.vault_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            content_digest: summary.content_digest.clone(),
            manifest: snapshot.manifest.clone(),
            store,
            directory,
            reverse_directory,
            counts_by_kind,
            relation_counts,
        });
        self.tombstones = tombstones;
        Ok(ImportOutcome::Published(summary))
    }

    /// Apply a snapshot as an incremental update in one Meros transaction.
    ///
    /// Unchanged records keep their `ObjectId`; changed records update their
    /// payload and replace only their reference relations; added records are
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
        let snapshot = read_snapshot_dir(dir)?;
        self.update_snapshot(&snapshot, options)
    }

    /// Apply an already structured snapshot incrementally to the current store.
    pub fn update_snapshot(
        &mut self,
        snapshot: &Snapshot,
        options: &ImportOptions,
    ) -> Result<ImportOutcome> {
        if self.current.is_none() {
            return Err(AdapterError::contract(
                codes::NO_GENERATION,
                "incremental update requires an existing published generation",
            ));
        }
        validate_snapshot(snapshot)?;
        let manifest = &snapshot.manifest;
        {
            let current = self.current.as_ref().expect("checked above");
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
                return Ok(ImportOutcome::Replayed(self.summary()));
            }
        }

        let mut new_digests: BTreeMap<ExternalKey, String> = BTreeMap::new();
        for record in &snapshot.records {
            let key = ExternalKey::new(manifest.vault_id.clone(), record.kind, record.id.clone());
            new_digests.insert(key, record.record_digest()?);
        }
        let content_digest = snapshot.content_digest()?;
        let generation = self.current.as_ref().expect("checked above").generation + 1;
        let old_directory = self
            .current
            .as_ref()
            .expect("checked above")
            .directory
            .clone();

        let removed_keys: Vec<ExternalKey> = old_directory
            .keys()
            .filter(|key| !new_digests.contains_key(*key))
            .cloned()
            .collect();
        let mut added_keys: BTreeSet<ExternalKey> = BTreeSet::new();
        let mut changed_keys: BTreeSet<ExternalKey> = BTreeSet::new();
        for (key, digest) in &new_digests {
            match old_directory.get(key) {
                None => {
                    added_keys.insert(key.clone());
                }
                Some(entry) if &entry.record_digest != digest => {
                    changed_keys.insert(key.clone());
                }
                Some(_) => {}
            }
        }

        let mut relations_to_remove: BTreeSet<ObjectId> = BTreeSet::new();
        let changed_or_removed_ids: BTreeSet<ObjectId> = changed_keys
            .iter()
            .chain(removed_keys.iter())
            .map(|key| old_directory[key].object_id)
            .collect();
        {
            let current = self.current.as_ref().expect("checked above");
            let store: &Store = &current.store;
            for key in changed_keys.iter().chain(removed_keys.iter()) {
                let old_id = old_directory[key].object_id;
                for schema_key in SCHEMA_KEYS {
                    let relations: Vec<ObjectId> = store
                        .involving_role(schema_key, "source", old_id)
                        .map_err(meros_error)?
                        .collect();
                    relations_to_remove.extend(relations);
                }
            }
            for key in &removed_keys {
                let old_id = old_directory[key].object_id;
                for schema_key in SCHEMA_KEYS {
                    let relations: Vec<ObjectId> = store
                        .involving_role(schema_key, "target", old_id)
                        .map_err(meros_error)?
                        .collect();
                    for relation_id in relations {
                        if !relations_to_remove.contains(&relation_id) {
                            let bindings: Vec<(String, ObjectId)> = store
                                .bindings_of(relation_id)
                                .map_err(meros_error)?
                                .map(|(role, object)| (role.to_owned(), object))
                                .collect();
                            let source = bindings
                                .iter()
                                .find(|(role, _)| role == "source")
                                .map(|(_, id)| *id);
                            if !source.is_some_and(|id| changed_or_removed_ids.contains(&id)) {
                                return Err(AdapterError::contract(
                                    codes::MEROS_STORE_ERROR,
                                    "unchanged source still references a removed object",
                                ));
                            }
                            relations_to_remove.insert(relation_id);
                        }
                    }
                }
            }
        }

        let mut new_ids: BTreeMap<String, ObjectId> = BTreeMap::new();
        let mut new_directory = old_directory.clone();
        for (key, digest) in &new_digests {
            if let Some(entry) = old_directory.get(key)
                && &entry.record_digest == digest
            {
                new_ids.insert(key.business_id.clone(), entry.object_id);
            }
        }
        for key in &changed_keys {
            let entry = &old_directory[key];
            new_ids.insert(key.business_id.clone(), entry.object_id);
            new_directory.insert(
                key.clone(),
                DirectoryEntry {
                    key: key.clone(),
                    store_id: entry.store_id.clone(),
                    object_id: entry.object_id,
                    generation,
                    snapshot_id: manifest.snapshot_id.clone(),
                    record_digest: new_digests[key].clone(),
                },
            );
        }
        for key in &added_keys {
            new_directory.remove(key);
        }

        let fail_at = options.inject_failure_after_inserts;
        let mut processed = 0usize;
        let abort = |tx: &mut Transaction<'_>, processed: usize| -> AdapterError {
            tx.rollback();
            AdapterError::contract(
                codes::INJECTED_BUILD_FAILURE,
                format!(
                    "injected failure after {processed} incremental entity mutation(s) in generation {generation}"
                ),
            )
        };

        {
            let current = self.current.as_mut().expect("checked above");
            let store_id = current.store_id.clone();
            let mut tx = current.store.begin_transaction();
            if fail_at.is_some_and(|limit| limit == 0) {
                return Err(abort(&mut tx, 0));
            }
            for relation_id in &relations_to_remove {
                if let Err(error) = tx.remove(*relation_id) {
                    return Err(meros_error(error));
                }
            }
            for record in &snapshot.records {
                let key =
                    ExternalKey::new(manifest.vault_id.clone(), record.kind, record.id.clone());
                if changed_keys.contains(&key) {
                    let object_id = old_directory[&key].object_id;
                    if let Err(error) = update_record(&mut tx, object_id, record) {
                        return Err(meros_error(error));
                    }
                    new_directory.insert(
                        key.clone(),
                        DirectoryEntry {
                            key: key.clone(),
                            store_id: store_id.clone(),
                            object_id,
                            generation,
                            snapshot_id: manifest.snapshot_id.clone(),
                            record_digest: new_digests[&key].clone(),
                        },
                    );
                    processed += 1;
                    if fail_at.is_some_and(|limit| processed >= limit) {
                        return Err(abort(&mut tx, processed));
                    }
                } else if added_keys.contains(&key) {
                    let object_id = match insert_record(&mut tx, record) {
                        Ok(id) => id,
                        Err(error) => return Err(meros_error(error)),
                    };
                    new_ids.insert(record.id.clone(), object_id);
                    new_directory.insert(
                        key.clone(),
                        DirectoryEntry {
                            key: key.clone(),
                            store_id: store_id.clone(),
                            object_id,
                            generation,
                            snapshot_id: manifest.snapshot_id.clone(),
                            record_digest: new_digests[&key].clone(),
                        },
                    );
                    processed += 1;
                    if fail_at.is_some_and(|limit| processed >= limit) {
                        return Err(abort(&mut tx, processed));
                    }
                }
            }
            for key in &removed_keys {
                let object_id = old_directory[key].object_id;
                if let Err(error) = tx.remove(object_id) {
                    return Err(meros_error(error));
                }
                new_directory.remove(key);
                processed += 1;
                if fail_at.is_some_and(|limit| processed >= limit) {
                    return Err(abort(&mut tx, processed));
                }
            }
            for (key, digest) in &new_digests {
                if let Some(entry) = new_directory.get_mut(key)
                    && &entry.record_digest == digest
                {
                    entry.generation = generation;
                    entry.snapshot_id = manifest.snapshot_id.clone();
                }
            }
            for record in &snapshot.records {
                let key =
                    ExternalKey::new(manifest.vault_id.clone(), record.kind, record.id.clone());
                let source = match new_ids.get(&record.id).copied() {
                    Some(id) => id,
                    None => {
                        return Err(AdapterError::contract(
                            codes::MEROS_STORE_ERROR,
                            "internal update source missing",
                        ));
                    }
                };
                if added_keys.contains(&key) || changed_keys.contains(&key) {
                    for reference in &record.refs {
                        let target = match new_ids.get(&reference.target_id).copied() {
                            Some(id) => id,
                            None => {
                                return Err(AdapterError::contract(
                                    codes::MEROS_STORE_ERROR,
                                    "internal update ref target missing",
                                ));
                            }
                        };
                        if let Err(error) = tx.insert_relation(
                            reference.rel.schema_key(),
                            &[("source", source), ("target", target)],
                            Provenance::Observed,
                        ) {
                            return Err(meros_error(error));
                        }
                    }
                }
            }
            if let Err(error) = tx.commit() {
                return Err(meros_error(error));
            }
        }

        let mut reverse_directory: ReverseDirectory = BTreeMap::new();
        for (key, entry) in &new_directory {
            reverse_directory.insert(entry.object_id, (key.kind, key.business_id.clone()));
        }
        let counts_by_kind: BTreeMap<String, usize> = snapshot
            .counts_by_kind()
            .into_iter()
            .map(|(kind, count)| (kind.to_owned(), count))
            .collect();
        let relation_counts: BTreeMap<String, usize> = snapshot
            .records
            .iter()
            .flat_map(|record| record.refs.iter())
            .fold(BTreeMap::new(), |mut counts, reference| {
                *counts.entry(reference.rel.as_str().to_owned()).or_insert(0) += 1;
                counts
            });
        let relation_count: usize = relation_counts.values().sum();

        let mut tombstones = self.tombstones.clone();
        for (key, entry) in &old_directory {
            if !new_digests.contains_key(key) {
                tombstones.insert(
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
        for key in new_digests.keys() {
            tombstones.remove(key);
        }

        let current = self.current.as_mut().expect("checked above");
        current.generation = generation;
        current.snapshot_id = manifest.snapshot_id.clone();
        current.content_digest = content_digest.clone();
        current.manifest = snapshot.manifest.clone();
        current.directory = new_directory;
        current.reverse_directory = reverse_directory;
        current.counts_by_kind = counts_by_kind.clone();
        current.relation_counts = relation_counts.clone();
        let summary = GenerationSummary {
            generation,
            vault_id: manifest.vault_id.clone(),
            snapshot_id: manifest.snapshot_id.clone(),
            content_digest,
            entity_count: snapshot.records.len(),
            relation_count,
            counts_by_kind,
            relation_counts,
            tombstone_count: tombstones.len(),
            revision: current.store.revision().as_u64(),
        };
        self.tombstones = tombstones;
        Ok(ImportOutcome::Published(summary))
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
        let store: &Store = &current.store;
        let mut out = Vec::new();
        for schema_key in SCHEMA_KEYS {
            let relations: Vec<ObjectId> = store
                .involving_role(schema_key, "source", entry.object_id)
                .map_err(meros_error)?
                .collect();
            for relation_id in relations {
                let mut target_business_id = None;
                for (role, target) in store.bindings_of(relation_id).map_err(meros_error)? {
                    if role == "source" {
                        continue;
                    }
                    if role != "target" {
                        return Err(AdapterError::contract(
                            codes::MEROS_STORE_ERROR,
                            "adapter relation has unexpected role",
                        ));
                    }
                    let (target_kind, target_id) =
                        current.reverse_directory.get(&target).ok_or_else(|| {
                            AdapterError::contract(
                                codes::MEROS_STORE_ERROR,
                                "relation target missing from directory",
                            )
                        })?;
                    target_business_id = Some((*target_kind, target_id.clone()));
                }
                let rel = model::rel_from_schema(schema_key).ok_or_else(|| {
                    AdapterError::contract(
                        codes::MEROS_STORE_ERROR,
                        "unknown adapter relation schema",
                    )
                })?;
                let (target_kind, target_business_id) = target_business_id.ok_or_else(|| {
                    AdapterError::contract(
                        codes::MEROS_STORE_ERROR,
                        "adapter relation missing target binding",
                    )
                })?;
                out.push(ExternalRef {
                    rel,
                    target_kind,
                    target_business_id,
                });
            }
        }
        out.sort();
        Ok(out)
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

fn meros_error(error: MerosError) -> AdapterError {
    AdapterError::Meros(error)
}
