//! Explicit selection and confirmation from one displayed WorkItem query page.

use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, WorkItemBatchChange};
use mcbtodo_vault::VaultStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{VaultCommands, work_query::QueryResult};

pub use mcbtodo_vault::{BatchCommit, BatchDisposition, BatchReview};

pub const MAX_TARGETS: usize = 16;
pub const MAX_CHANGE_BYTES: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    page: String,
    targets: Vec<mcbtodo_vault::BatchTarget>,
    pub change: WorkItemBatchChange,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub selection: Selection,
    pub review: BatchReview,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    pub selection: Selection,
    pub approval: String,
    review_digest: String,
}

impl Selection {
    /// Copies UUIDs and observed revisions from one page, in display order.
    /// Neither adapter can pull a target from a second page or rerun a query
    /// during confirmation.
    pub fn from_page(page: &QueryResult, ids: &[Id], change: WorkItemBatchChange) -> Result<Self> {
        ensure!(
            (1..=MAX_TARGETS).contains(&ids.len()),
            "Select 1–{MAX_TARGETS} WorkItems"
        );
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        ensure!(selected.len() == ids.len(), "Duplicate selected UUID");
        let mut targets = Vec::with_capacity(selected.len());
        let mut found = BTreeSet::new();
        for row in page.groups.iter().flat_map(|group| &group.rows) {
            if selected.contains(&row.id) {
                ensure!(
                    found.insert(row.id),
                    "Duplicate UUID {} on the query page",
                    row.id
                );
                targets.push(mcbtodo_vault::BatchTarget {
                    id: row.id,
                    revision: row.revision.clone(),
                    parent_id: row.parent_id,
                    project_id: row.project_id,
                });
            }
        }
        if let Some(id) = selected.difference(&found).next() {
            anyhow::bail!("WorkItem {id} is absent from the displayed query page");
        }
        let bytes = serde_json::to_vec(page)?;
        ensure!(
            bytes.len() <= super::work_query::MAX_RESULT_BYTES,
            "WorkItem query page exceeds 32 KiB"
        );
        let selection = Self {
            page: format!("{:x}", Sha256::digest(bytes)),
            targets,
            change,
        };
        selection.validate()?;
        Ok(selection)
    }

    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.targets.iter().map(|target| target.id)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX_TARGETS).contains(&self.targets.len()),
            "Select 1–{MAX_TARGETS} WorkItems"
        );
        ensure!(digest(&self.page), "Invalid query page digest");
        ensure!(
            serde_json::to_vec(&self.change)?.len() <= MAX_CHANGE_BYTES,
            "WorkItem batch change exceeds 4 KiB"
        );
        let mut seen = BTreeSet::new();
        for target in &self.targets {
            ensure!(
                seen.insert(target.id),
                "Duplicate selected UUID {}",
                target.id
            );
            ensure!(
                digest(&target.revision),
                "Invalid displayed revision for {}",
                target.id
            );
        }
        Ok(())
    }
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Preview {
    pub fn confirm(self) -> Result<Confirmation> {
        let review_digest = self.review.digest();
        Ok(Confirmation {
            approval: self.review.approval.context("Batch preview was rejected")?,
            selection: self.selection,
            review_digest,
        })
    }
}

impl VaultCommands {
    pub fn review_work_item_batch(&self, selection: Selection) -> Result<Preview> {
        selection.validate()?;
        let review = VaultStore::new(&self.root, self.timezone).review_work_item_batch(
            &selection.targets,
            &selection.change,
            &selection.page,
        )?;
        Ok(Preview { selection, review })
    }

    pub fn commit_work_item_batch(
        &self,
        confirmation: Confirmation,
        nonblocking: bool,
    ) -> Result<BatchCommit> {
        let Confirmation {
            selection,
            approval,
            review_digest,
        } = confirmation;
        selection.validate()?;
        ensure!(
            digest(&approval) && digest(&review_digest),
            "Invalid WorkItem batch approval"
        );
        Ok(
            VaultStore::new(&self.root, self.timezone).commit_work_item_batch(
                &selection.targets,
                &selection.change,
                &selection.page,
                (&approval, &review_digest),
                nonblocking,
            )?,
        )
    }
}
