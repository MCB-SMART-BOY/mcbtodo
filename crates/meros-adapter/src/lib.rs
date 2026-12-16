//! Experimental read-only Meros adapter for mcbtodo projection v1 snapshots.
//!
//! Vault Markdown remains authoritative. This crate builds a disposable
//! read-only Meros Store generation from a snapshot and provides graph and
//! candidate-constraint queries for parity evaluation. There is no write-back
//! path to mcbtodo.

#![forbid(unsafe_code)]

pub mod constraints;
pub mod error;
pub mod graph;
pub mod model;
pub mod projection;
pub mod snapshot;

pub use constraints::{
    ConstraintError, ConstraintReport, ValidatedCandidate, stage_with_meros_schema_only,
    validate_candidate,
};
pub use error::{AdapterError, Result, codes};
pub use graph::{CandidateUnit, GraphData, GraphError, MerosTaskGraph};
pub use model::{EntityKind, RefRel};
pub use projection::ProjectionIndex;
pub use snapshot::{Manifest, Snapshot, SnapshotRecord, SnapshotRef};
