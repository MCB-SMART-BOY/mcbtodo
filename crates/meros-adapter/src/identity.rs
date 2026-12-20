//! External identity directory, tombstones and external-coordinate references.
//!
//! Business UUIDs remain the stable external identity. Meros `ObjectId`s and
//! `StoreId`s are confined to the adapter's consumer-side directory and never
//! appear in Vault Markdown, IPC payloads or workflow configuration.

use meros::{ObjectId, StoreId};

use crate::model::{EntityKind, RefRel};

/// Stable external identity key: `(vault_id, kind, business_uuid)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExternalKey {
    pub vault_id: String,
    pub kind: EntityKind,
    pub business_id: String,
}

impl ExternalKey {
    pub fn new(
        vault_id: impl Into<String>,
        kind: EntityKind,
        business_id: impl Into<String>,
    ) -> Self {
        Self {
            vault_id: vault_id.into(),
            kind,
            business_id: business_id.into(),
        }
    }
}

/// Consumer-owned identity directory entry for one external key in one
/// generation. Independent consumers can allocate the same store label and
/// object ID for different records. Resolve the external key in the receiving
/// directory before following a reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub key: ExternalKey,
    pub store_id: StoreId,
    pub object_id: ObjectId,
    pub generation: u64,
    /// Source snapshot digest that produced this mapping.
    pub snapshot_id: String,
    /// SHA-256 of this record's canonical NDJSON line (`sha256:<hex>`).
    pub record_digest: String,
}

/// Tombstone for an external key absent from a newer full snapshot of the same
/// Vault. Tombstones never appear in the active directory or store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tombstone {
    pub key: ExternalKey,
    pub previous_store_id: StoreId,
    pub previous_object_id: ObjectId,
    pub previous_generation: u64,
    pub previous_snapshot_id: String,
    pub removed_by_generation: u64,
    pub removed_by_snapshot_id: String,
}

/// A reference rendered only in external coordinates (business UUIDs).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExternalRef {
    pub rel: RefRel,
    pub target_kind: EntityKind,
    pub target_business_id: String,
}
