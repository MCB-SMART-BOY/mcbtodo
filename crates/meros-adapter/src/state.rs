//! Projection generation and state metadata types.
//!
//! This module contains only the in-memory, read-only state metadata shared by
//! the projection consumer. JSON/CSR state persistence and recovery, durable
//! projection caches and cross-process state directories from the Meros
//! `tools/projection-prototype` belong to M3 and are intentionally not
//! implemented here. Nothing in this module reads or writes a state file.

use std::collections::BTreeMap;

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
