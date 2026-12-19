//! Read-only Meros adapter for projection v1 snapshots and local Vault changes.
//!
//! Vault Markdown remains authoritative. This crate validates projection
//! snapshots once, maintains read-only Meros Store generations with external
//! business identity, tombstones and transactional incremental updates, and
//! provides graph and candidate-constraint queries. There is no write-back
//! path to mcbtodo.

#![forbid(unsafe_code)]

pub mod constraints;
pub mod error;
pub mod graph;
pub mod identity;
mod live;
pub mod model;
pub mod projection;
pub mod snapshot;
pub mod state;

pub use constraints::{
    ConstraintError, ConstraintReport, ValidatedCandidate, stage_with_meros_schema_only,
    validate_candidate,
};
pub use error::{AdapterError, Result, codes};
pub use graph::{GraphData, GraphError};
pub use identity::{DirectoryEntry, ExternalKey, ExternalRef, Tombstone};
pub use live::{DependencyChanges, LiveGraph, LiveUnit};
pub use meros::{ChangeWindow, runtime};
pub use model::{EntityKind, RefRel};
pub use projection::{ImportOptions, ProjectionConsumer, ProjectionIndex, PublishedGeneration};
pub use snapshot::{Manifest, Snapshot, SnapshotRecord, SnapshotRef};
pub use state::{GenerationSummary, ImportOutcome};
