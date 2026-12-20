use std::{collections::BTreeSet, path::Path};

use anyhow::Result;
use chrono::{DateTime, Utc};
use mcbtodo_domain::{Id, WorkUnitCompleted};
use mcbtodo_vault::{
    CompletionEventRecord, VaultStore, WriteError,
    logical_sync::{self, Package},
    projection,
};

use super::LocalMarkdown;

pub use mcbtodo_vault::logical_sync::MAX_PACKAGE_BYTES;

/// A logical completion fact with its journal-local cursor. Import always
/// selects the destination through a local binding.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct CompletionEntry(mcbtodo_application::CompletionExportEntry);

impl From<CompletionEventRecord> for CompletionEntry {
    fn from(record: CompletionEventRecord) -> Self {
        Self(record.into())
    }
}

impl LocalMarkdown<'_> {
    pub fn completion_events(self) -> Result<Vec<WorkUnitCompleted>, WriteError> {
        VaultStore::new(self.root, self.zone).work_unit_completed_events()
    }

    pub fn completion_page(self, after: i64) -> Result<Vec<CompletionEventRecord>, WriteError> {
        VaultStore::new(self.root, self.zone).work_unit_completion_export_page(after)
    }

    /// Each event commits separately. Returns false for an already recorded event.
    pub fn import_completion(self, entry: CompletionEntry) -> Result<bool> {
        entry.0.import_into(&VaultStore::new(self.root, self.zone))
    }

    pub fn upgrade_completion_journal(
        self,
        apply: bool,
    ) -> Result<mcbtodo_vault::CompletionUpgrade> {
        VaultStore::new(self.root, self.zone).upgrade_completion_journal(apply)
    }

    pub fn export_logical_sync(
        self,
        selected: &BTreeSet<Id>,
        base: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let base = base.map(Package::decode).transpose()?;
        Package::export(self.root, self.zone, selected, base.as_ref())?.encode()
    }

    pub fn preview_logical_sync(self, bytes: &[u8]) -> Result<logical_sync::Preview> {
        VaultStore::new(self.root, self.zone).preview_logical_sync(&Package::decode(bytes)?)
    }

    pub fn apply_logical_sync(self, bytes: &[u8], confirm: &str) -> Result<logical_sync::Applied> {
        VaultStore::new(self.root, self.zone).apply_logical_sync(&Package::decode(bytes)?, confirm)
    }

    pub fn initialize_vault_id(
        self,
    ) -> Result<projection::VaultIdInit, projection::ProjectionError> {
        projection::initialize_vault_id(self.root)
    }

    pub fn export_projection(
        self,
        output: &Path,
        observed_at: Option<DateTime<Utc>>,
    ) -> Result<projection::ExportReceipt, projection::ProjectionError> {
        projection::export_projection(self.root, self.zone, output, observed_at)
    }
}
