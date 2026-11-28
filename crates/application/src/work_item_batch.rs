//! Explicit selection and confirmation from displayed WorkItem query pages.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, WorkItemBatchChange};
use mcbtodo_vault::VaultStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{VaultCommands, work_query::QueryResult};

pub use mcbtodo_vault::{BatchCommit, BatchDisposition, BatchReview};

pub const MAX_TARGETS: usize = 16;
pub const MAX_CHANGE_BYTES: usize = 4 * 1024;

/// One WorkItem marked from a displayed query page, retaining its original
/// observed revision and placement across subsequent filter switches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedTarget {
    target: mcbtodo_vault::BatchTarget,
    page: String,
}

impl MarkedTarget {
    pub fn from_page(page: &QueryResult, id: Id) -> Result<Self> {
        let page_digest = checked_page_digest(page)?;
        let mut found = None;
        for row in page.groups.iter().flat_map(|group| &group.rows) {
            if row.id == id {
                ensure!(
                    found.is_none(),
                    "Duplicate UUID {} on the query page",
                    row.id
                );
                found = Some(mcbtodo_vault::BatchTarget {
                    id: row.id,
                    revision: row.revision.clone(),
                    parent_id: row.parent_id,
                    project_id: row.project_id,
                });
            }
        }
        let target = found
            .with_context(|| format!("WorkItem {id} is absent from the displayed query page"))?;
        ensure!(
            digest(&target.revision),
            "Invalid displayed revision for {}",
            target.id
        );
        Ok(Self {
            target,
            page: page_digest,
        })
    }

    pub fn id(&self) -> Id {
        self.target.id
    }

    pub fn revision(&self) -> &str {
        &self.target.revision
    }
}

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
    pub fn from_page(page: &QueryResult, ids: &[Id], change: WorkItemBatchChange) -> Result<Self> {
        Self::from_pages(&[page], ids, change)
    }

    /// Copies UUIDs and observed revisions from one or more displayed query
    /// pages (cross-filter selection) without rerunning a query or silently
    /// replacing a target's observed revision.
    pub fn from_pages(
        pages: &[&QueryResult],
        ids: &[Id],
        change: WorkItemBatchChange,
    ) -> Result<Self> {
        ensure!(
            (1..=MAX_TARGETS).contains(&pages.len()),
            "Provide 1–{MAX_TARGETS} query pages"
        );
        ensure!(
            (1..=MAX_TARGETS).contains(&ids.len()),
            "Select 1–{MAX_TARGETS} WorkItems"
        );
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        ensure!(selected.len() == ids.len(), "Duplicate selected UUID");

        let mut marks = Vec::with_capacity(selected.len());
        let mut resolved: BTreeMap<Id, mcbtodo_vault::BatchTarget> = BTreeMap::new();
        for page in pages {
            let page_digest = checked_page_digest(page)?;
            let mut seen_on_page = BTreeSet::new();
            for row in page.groups.iter().flat_map(|group| &group.rows) {
                if !selected.contains(&row.id) {
                    continue;
                }
                ensure!(
                    seen_on_page.insert(row.id),
                    "Duplicate UUID {} on the query page",
                    row.id
                );
                let target = mcbtodo_vault::BatchTarget {
                    id: row.id,
                    revision: row.revision.clone(),
                    parent_id: row.parent_id,
                    project_id: row.project_id,
                };
                if let Some(existing) = resolved.get(&row.id) {
                    ensure!(
                        existing == &target,
                        "WorkItem {} has conflicting revisions across query pages",
                        row.id
                    );
                } else {
                    resolved.insert(row.id, target.clone());
                    marks.push(MarkedTarget {
                        target,
                        page: page_digest.clone(),
                    });
                }
            }
        }
        if let Some(id) = selected.iter().find(|id| !resolved.contains_key(id)) {
            anyhow::bail!("WorkItem {id} is absent from the displayed query pages");
        }
        Self::from_marked(&marks, change)
    }

    /// Builds a validated selection from explicitly marked targets, preserving
    /// each target's originally observed revision and query page digest.
    pub fn from_marked(marks: &[MarkedTarget], change: WorkItemBatchChange) -> Result<Self> {
        ensure!(
            (1..=MAX_TARGETS).contains(&marks.len()),
            "Select 1–{MAX_TARGETS} WorkItems"
        );
        let first_page = &marks[0].page;
        let same_page = marks.iter().all(|mark| &mark.page == first_page);
        let page = if same_page {
            first_page.clone()
        } else {
            let mut hash = Sha256::new();
            hash.update(b"mcbtodo-work-item-batch-pages-v1");
            for mark in marks {
                ensure!(digest(&mark.page), "Invalid query page digest");
                hash.update(mark.target.id.as_bytes());
                hash.update(mark.page.as_bytes());
            }
            format!("{:x}", hash.finalize())
        };
        let selection = Self {
            page,
            targets: marks.iter().map(|mark| mark.target.clone()).collect(),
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

fn checked_page_digest(page: &QueryResult) -> Result<String> {
    let bytes = serde_json::to_vec(page)?;
    ensure!(
        bytes.len() <= super::work_query::MAX_RESULT_BYTES,
        "WorkItem query page exceeds 32 KiB"
    );
    Ok(format!("{:x}", Sha256::digest(bytes)))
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
