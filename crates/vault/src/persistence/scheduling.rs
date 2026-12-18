use std::collections::{BTreeMap, BTreeSet};

use mcbtodo_domain::scheduling::{
    CandidateBlock, ConflictCheckOptions, RevisionExpectation, StandaloneTimeBlock,
};
use serde::{Deserialize, Serialize};

use super::{
    graph_batch::{BatchFile, publish_files},
    *,
};
use crate::WorkScheduleRecord;

pub const SCHEDULE_STAGE_PREFIX: &str = ".mcbtodo-schedule-";
const MAX_CHANGES: usize = 16;
const MAX_CANDIDATES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleBlockChange {
    pub block: StandaloneTimeBlock,
    /// Omit for creation. Updating a block requires its exact source revision.
    pub expected_revision: Option<String>,
    /// Required for creation. Updates retain the existing title and body.
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleDraft {
    /// Exactly one observed source revision for every linked WorkItem.
    #[serde(default)]
    pub targets: BTreeMap<Id, String>,
    pub changes: Vec<ScheduleBlockChange>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleReview {
    draft: ScheduleDraft,
    work_schedule: Option<RevisionExpectation>,
    approval: String,
}

impl VaultStore {
    pub fn set_work_schedule(
        &self,
        record: &WorkScheduleRecord,
        expected_revision: Option<&str>,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock, vault) = self.locked_snapshot()?;
        let id = record.id;
        let path = lock.root.join("work-schedule.md");
        let render = |body| {
            document::render_with_body("mcbtodo.work-schedule/v1", record, body)
                .map_err(WriteError::InvalidDocument)
        };
        match vault.work_schedule() {
            Some(doc) => {
                let revision = vault.revision(doc.data.id).expect("loaded WorkSchedule");
                if doc.data.id != id || expected_revision != Some(revision.digest().as_str()) {
                    return Err(WriteError::StaleRevision { id: doc.data.id });
                }
                let (_, _, _, body) = document::split(revision.source_bytes())
                    .map_err(WriteError::InvalidDocument)?;
                replace(path, id, revision, Revision::from_source(render(body)?))
            }
            None => {
                if expected_revision.is_some() {
                    return Err(WriteError::StaleRevision { id });
                }
                check_new_id(&vault, id)?;
                let source = render("\n# Work schedule\n")?;
                let temp = stage(&lock.root, &source, None).map_err(WriteError::Storage)?;
                let directory = open_directory(&lock.root).map_err(WriteError::Storage)?;
                temp.persist_noclobber(&path)
                    .map_err(|error| publish_error(error.error, &path))?;
                sync_published(directory, id, path, Revision::from_source(source))
            }
        }
    }

    pub fn review_schedule(&self, draft: ScheduleDraft) -> Result<ScheduleReview, WriteError> {
        let root = self
            .root
            .canonicalize()
            .map_err(|error| storage(error, "opening", &self.root))?;
        let vault = Vault::load(&root, self.timezone).map_err(WriteError::InvalidVault)?;
        let work_schedule = schedule_revision(&vault);
        validate(&vault, &draft, &work_schedule)?;
        let approval = approval(&root, self.timezone, &draft, &work_schedule)?;
        Ok(ScheduleReview {
            draft,
            work_schedule,
            approval,
        })
    }

    /// Publish exactly the reviewed batch. Callers still own user approval,
    /// durable proposal state, and reconciliation of uncertain outcomes.
    pub fn commit_schedule(
        &self,
        review: ScheduleReview,
        nonblocking: bool,
    ) -> Result<Vec<PersistedDocument>, WriteError> {
        let (lock, vault) = self.locked_snapshot_with(if nonblocking { try_lock } else { lock })?;
        let ScheduleReview {
            draft,
            work_schedule,
            approval: digest,
        } = review;
        if digest != approval(&lock.root, self.timezone, &draft, &work_schedule)? {
            return Err(WriteError::InvalidDocument(anyhow!(
                "schedule review does not match this Vault, timezone or draft"
            )));
        }
        validate(&vault, &draft, &work_schedule)?;
        let destination = lock.root.join("time-blocks");
        let files = draft
            .changes
            .iter()
            .map(|change| prepare_file(&vault, change))
            .collect::<Result<Vec<_>, WriteError>>()?;
        publish_files(
            &destination,
            SCHEDULE_STAGE_PREFIX,
            &files,
            |directory, source| WriteError::SchedulePublicationUncertain { directory, source },
            || {
                // Repeat the same checks just before publication for editors
                // that bypass the cooperative writer lock.
                let current = crate::coverage::load(&lock.root, self.timezone)
                    .map_err(WriteError::InvalidVault)?;
                validate(&current, &draft, &work_schedule)?;
                for file in &files {
                    if let Some(expected) = &file.expected {
                        check_on_disk(&destination.join(&file.name), file.id, expected)?;
                    }
                }
                Ok(())
            },
        )?;
        Ok(files
            .into_iter()
            .map(|file| PersistedDocument {
                id: file.id,
                path: destination.join(file.name),
                revision: Revision::from_source(file.source),
            })
            .collect())
    }
}

fn schedule_revision(vault: &Vault) -> Option<RevisionExpectation> {
    let id = vault.work_schedule()?.data.id;
    Some(RevisionExpectation {
        document_id: id,
        expected_revision: vault.revision(id).expect("loaded WorkSchedule").digest(),
    })
}

fn approval(
    root: &Path,
    timezone: Tz,
    draft: &ScheduleDraft,
    schedule: &Option<RevisionExpectation>,
) -> Result<String, WriteError> {
    let mut digest = Sha256::new();
    // Bind to the canonical OS path without a lossy Unicode conversion.
    let path = root.as_os_str().as_encoded_bytes();
    digest.update(b"mcbtodo-schedule-review-v1\0");
    digest.update(path.len().to_be_bytes());
    digest.update(path);
    digest.update(
        serde_json::to_vec(&(timezone, draft, schedule))
            .map_err(|error| WriteError::InvalidDocument(error.into()))?,
    );
    Ok(hex::encode(digest.finalize()))
}

fn validate(
    vault: &Vault,
    draft: &ScheduleDraft,
    reviewed_schedule: &Option<RevisionExpectation>,
) -> Result<(), WriteError> {
    let invalid = WriteError::InvalidDocument;
    let (mut expectations, candidates, options) = plan(draft).map_err(invalid)?;
    let current_schedule = schedule_revision(vault);
    if reviewed_schedule != &current_schedule {
        let schedule = reviewed_schedule
            .as_ref()
            .or(current_schedule.as_ref())
            .expect("schedule changed");
        return Err(WriteError::StaleRevision {
            id: schedule.document_id,
        });
    }
    expectations.extend(reviewed_schedule.iter().cloned());
    let current_revisions = expectations
        .iter()
        .filter_map(|expectation| {
            let id = expectation.document_id;
            vault.revision(id).map(|revision| (id, revision.digest()))
        })
        .collect();
    let result = vault
        .schedule_snapshot()
        .verify_commit_under_lock(&expectations, &current_revisions, &candidates, &options)
        .map_err(|error| invalid(error.into()))?;
    if !result.is_approved() {
        return Err(WriteError::ScheduleRejected(Box::new(result)));
    }
    for id in draft.targets.keys() {
        if !vault.work_item_locations.contains_key(id) {
            return Err(invalid(anyhow!("target {id} is not a WorkItem")));
        }
    }
    for change in &draft.changes {
        let id = change.block.id();
        if change.expected_revision.is_some() {
            let old = &vault
                .time_blocks
                .get(&id)
                .ok_or_else(|| invalid(anyhow!("{id} is not a standalone TimeBlock")))?
                .data;
            if !old.is_active()
                || old.target() != change.block.target()
                || old.source() != change.block.source()
            {
                return Err(invalid(anyhow!(
                    "cannot change the target or source of TimeBlock {id}, or edit a cancelled block"
                )));
            }
            if !change.block.is_active() {
                let mut cancelled = old.clone();
                cancelled.cancel();
                if cancelled != change.block {
                    return Err(invalid(anyhow!(
                        "cancellation of TimeBlock {id} must preserve all other fields"
                    )));
                }
            }
        } else {
            check_new_id(vault, id)?;
        }
    }
    Ok(())
}

fn plan(
    draft: &ScheduleDraft,
) -> Result<(
    Vec<RevisionExpectation>,
    Vec<CandidateBlock>,
    ConflictCheckOptions,
)> {
    ensure!(
        (1..=MAX_CHANGES).contains(&draft.changes.len()),
        "provide 1–{MAX_CHANGES} TimeBlock changes"
    );
    let targets: BTreeSet<_> = draft
        .changes
        .iter()
        .filter_map(|change| change.block.target())
        .collect();
    ensure!(
        targets.iter().eq(draft.targets.keys()),
        "supply exactly one revision for each linked WorkItem"
    );
    let mut expectations = draft
        .targets
        .iter()
        .map(|(&document_id, expected_revision)| RevisionExpectation {
            document_id,
            expected_revision: expected_revision.clone(),
        })
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut candidates = Vec::new();
    let mut options = ConflictCheckOptions {
        require_within_work_schedule: true,
        ..Default::default()
    };
    for change in &draft.changes {
        let id = change.block.id();
        ensure!(
            seen.insert(id) && !targets.contains(&id),
            "ambiguous TimeBlock UUID {id}"
        );
        if let Some(expected_revision) = &change.expected_revision {
            ensure!(
                change.title.is_none(),
                "omit title when editing TimeBlock {id}"
            );
            expectations.push(RevisionExpectation {
                document_id: id,
                expected_revision: expected_revision.clone(),
            });
            options.exclusions.block_ids.insert(id);
        } else {
            ensure!(
                change.block.is_active(),
                "cannot create a cancelled TimeBlock {id}"
            );
            let title = change
                .title
                .as_deref()
                .context("new TimeBlock requires a title")?;
            ensure!(
                !title.trim().is_empty() && !title.chars().any(char::is_control),
                "invalid TimeBlock title"
            );
        }
        candidates.extend(candidates_for(&change.block)?);
        ensure!(
            candidates.len() <= MAX_CANDIDATES,
            "schedule batch exceeds {MAX_CANDIDATES} occurrences"
        );
    }
    Ok((expectations, candidates, options))
}

fn candidates_for(block: &StandaloneTimeBlock) -> Result<Vec<CandidateBlock>> {
    Ok(block
        .expand_for_review()?
        .into_iter()
        .map(|occurrence| {
            let id = occurrence
                .identity
                .occurrence_key()
                .map_or(block.id(), |key| {
                    uuid::Uuid::new_v5(&block.id(), key.to_string().as_bytes())
                });
            CandidateBlock {
                id,
                target: block.target(),
                span: occurrence.span,
                availability: occurrence.availability,
                source: block.source(),
            }
        })
        .collect())
}

fn prepare_file(vault: &Vault, change: &ScheduleBlockChange) -> Result<BatchFile, WriteError> {
    let id = change.block.id();
    let invalid = WriteError::InvalidDocument;
    let (name, expected, source) = if let Some(doc) = vault.time_blocks.get(&id) {
        let expected = vault.revision(id).expect("loaded TimeBlock").clone();
        let (_, _, _, body) = document::split(expected.source_bytes()).map_err(invalid)?;
        (
            doc.path
                .file_name()
                .expect("loaded Markdown filename")
                .to_owned(),
            Some(expected.clone()),
            document::render_with_body("mcbtodo.time-block/v1", &change.block, body),
        )
    } else {
        (
            format!("{id}.md").into(),
            None,
            document::render(
                "mcbtodo.time-block/v1",
                &change.block,
                change.title.as_deref().expect("validated title"),
                "",
            )
            .map(|(source, _)| source),
        )
    };
    Ok(BatchFile {
        id,
        name,
        expected,
        source: source.map_err(invalid)?,
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, VaultStore) {
        let directory = tempfile::tempdir().unwrap();
        let store = VaultStore::new(directory.path(), chrono_tz::UTC);
        let schedule = serde_json::from_value(serde_json::json!({
            "timezone": "UTC",
            "weekly": {"tuesday": [{"start": "09:00", "end": "12:00"}]},
        }))
        .unwrap();
        store
            .set_work_schedule(
                &WorkScheduleRecord {
                    id: Id::from_u128(10),
                    schedule,
                },
                None,
            )
            .unwrap();
        (directory, store)
    }

    fn draft(slots: &[(u128, &str, &str)]) -> ScheduleDraft {
        let changes = slots
            .iter()
            .map(|&(id, start, end)| ScheduleBlockChange {
                block: serde_json::from_value(serde_json::json!({
                    "id": Id::from_u128(id),
                    "span": {
                        "start": format!("2026-11-10T{start}:00Z"),
                        "end": format!("2026-11-10T{end}:00Z"),
                        "timezone": "UTC",
                    },
                }))
                .unwrap(),
                expected_revision: None,
                title: Some(format!("Block {id}")),
            })
            .collect();
        ScheduleDraft {
            changes,
            targets: BTreeMap::new(),
        }
    }

    #[test]
    fn schedule_approval_uses_writer_lock_and_rejects_the_entire_losing_batch() {
        let (directory, store) = store();
        let a = store
            .review_schedule(draft(&[(1, "09:00", "10:00")]))
            .unwrap();
        let competing = || draft(&[(2, "09:30", "10:30"), (3, "11:00", "12:00")]);
        let b = store.review_schedule(competing()).unwrap();
        let lock = lock(directory.path()).unwrap();
        assert!(
            matches!(store.commit_schedule(b, true), Err(WriteError::Storage(error))
            if error.downcast_ref::<io::Error>().is_some_and(|error| error.kind() == io::ErrorKind::WouldBlock))
        );
        assert!(!directory.path().join("time-blocks").exists());
        drop(lock);
        let b = store.review_schedule(competing()).unwrap();
        store.commit_schedule(a, false).unwrap();
        let Err(WriteError::ScheduleRejected(report)) = store.commit_schedule(b, false) else {
            panic!("expected lock-time occupancy rejection");
        };
        assert!(report.stale_revisions.is_empty());
        assert_eq!(report.conflicts.occupancy_conflicts.len(), 1);
        assert_eq!(
            report.conflicts.occupancy_conflicts[0].candidate_id,
            Id::from_u128(2)
        );
        let reopened = Vault::load(directory.path(), chrono_tz::UTC).unwrap();
        assert_eq!(
            reopened
                .standalone_time_blocks()
                .map(|doc| doc.data.id())
                .collect::<Vec<_>>(),
            [Id::from_u128(1)]
        );
    }

    #[test]
    fn schedule_review_rejects_changes_to_the_batch_or_vault() {
        let (_directory, store) = store();
        let (other_directory, other) = self::store();
        let slot = || draft(&[(1, "09:00", "10:00")]);
        let review = store.review_schedule(slot()).unwrap();
        assert!(matches!(
            other.commit_schedule(review, false),
            Err(WriteError::InvalidDocument(_))
        ));
        assert!(!other_directory.path().join("time-blocks").exists());
        let mut review = store.review_schedule(slot()).unwrap();
        review.draft.changes[0].title = Some("Stale preview".into());
        assert!(matches!(
            store.commit_schedule(review, false),
            Err(WriteError::InvalidDocument(_))
        ));
    }
}
