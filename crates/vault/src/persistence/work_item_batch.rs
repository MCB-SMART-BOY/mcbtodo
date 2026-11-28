use std::collections::{BTreeMap, BTreeSet};

use mcbtodo_domain::{
    WorkItemBatchChange, WorkItemCompletionKind, WorkItemDestination, WorkItemLinks,
    WorkItemLocation, resolve_work_item_locations,
};
use serde::{Deserialize, Serialize};

use super::*;

/// Values from a single installed query page, before any projected changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchTarget {
    pub id: Id,
    pub revision: String,
    pub parent_id: Option<Id>,
    pub project_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchValues {
    pub status: WorkItemStatus,
    pub parent_id: Option<Id>,
    pub project_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchRow {
    pub id: Id,
    pub title: String,
    pub displayed_revision: String,
    pub current_revision: Option<String>,
    pub next_revision: Option<String>,
    pub before: Option<BatchValues>,
    pub after: Option<BatchValues>,
    pub property_changes: Vec<PropertyChange>,
    pub descendants_affected: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropertyChange {
    pub field: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReview {
    pub rows: Vec<BatchRow>,
    /// Absent when any selected target failed preflight.
    pub approval: Option<String>,
}

impl BatchReview {
    pub fn digest(&self) -> String {
        hex::encode(Sha256::digest(
            serde_json::to_vec(&self.rows).expect("serializable review"),
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BatchDisposition {
    Published { revision: String },
    Unchanged { revision: String },
    PublishedUnconfirmed { revision: String },
    Failed { error: String },
    Skipped,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum BatchCommit {
    Rejected {
        reason: String,
        review: BatchReview,
    },
    Finished {
        outcomes: Vec<(Id, BatchDisposition)>,
    },
}

impl BatchCommit {
    pub fn succeeded(&self) -> bool {
        matches!(self, Self::Finished { outcomes } if outcomes.iter().all(|(_, outcome)| {
            matches!(outcome, BatchDisposition::Published { .. } | BatchDisposition::Unchanged { .. })
        }))
    }
}

struct Prepared {
    review: BatchReview,
    candidates: Vec<Revision>,
    guards: BTreeSet<Id>,
}

impl VaultStore {
    /// Load an ordinary read snapshot. Preview does not acquire a writer lock,
    /// reconcile the completion journal, or create a file.
    pub fn review_work_item_batch(
        &self,
        targets: &[BatchTarget],
        change: &WorkItemBatchChange,
        page: &str,
    ) -> Result<BatchReview, WriteError> {
        let root = self
            .root
            .canonicalize()
            .map_err(|error| storage(error, "opening", &self.root))?;
        let vault = Vault::load(&root, self.timezone).map_err(WriteError::InvalidVault)?;
        // Validate the same Markdown edit as commit with a scratch timestamp.
        // No time or resulting revision for a recorded transition leaves preview.
        Ok(prepare(&root, &vault, targets, change, page, DateTime::UNIX_EPOCH).review)
    }

    /// Revalidate the whole review under the existing lock, then publish a
    /// prefix of independent, atomic document replacements.
    pub fn commit_work_item_batch(
        &self,
        targets: &[BatchTarget],
        change: &WorkItemBatchChange,
        page: &str,
        approval: (&str, &str),
        nonblocking: bool,
    ) -> Result<BatchCommit, WriteError> {
        let acquire_lock = if nonblocking { try_lock } else { super::lock };
        let (lock, vault) = if matches!(change, WorkItemBatchChange::Status { .. }) {
            self.locked_native_status_snapshot(acquire_lock)?
        } else {
            self.locked_snapshot_with(acquire_lock)?
        };
        let prepared = prepare(&lock.root, &vault, targets, change, page, Utc::now());
        if prepared.review.approval.as_deref() != Some(approval.0)
            || prepared.review.digest() != approval.1
        {
            return Ok(BatchCommit::Rejected {
                reason:
                    "Batch conflict · no selected documents written · refresh and preview again"
                        .into(),
                review: prepared.review,
            });
        }
        let verify = |published: &BTreeMap<Id, Revision>| {
            for &id in &prepared.guards {
                check_on_disk(
                    vault.source(id).expect("guard source"),
                    id,
                    published
                        .get(&id)
                        .or_else(|| vault.revision(id))
                        .expect("guard revision"),
                )?;
            }
            Ok(())
        };
        if let Err(error) = verify(&BTreeMap::new()) {
            return Ok(BatchCommit::Rejected {
                reason: format!("No selected documents written · {}", describe(&error)),
                review: prepared.review,
            });
        }
        Ok(publish_prefix(
            targets,
            prepared.candidates,
            |target, candidate, published| {
                let revision = vault.revision(target.id).expect("prepared revision");
                let path = vault.source(target.id).expect("prepared source");
                if revision == &candidate {
                    check_on_disk(path, target.id, revision)?;
                    return Ok(false);
                }
                replace_checked(path.to_owned(), target.id, revision, candidate, || {
                    verify(published)
                })?;
                Ok(true)
            },
        ))
    }
}

fn describe(error: &WriteError) -> String {
    format!("{error:#}")
        .chars()
        .take(360)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn publish_prefix(
    targets: &[BatchTarget],
    candidates: Vec<Revision>,
    mut publish: impl FnMut(&BatchTarget, Revision, &BTreeMap<Id, Revision>) -> Result<bool, WriteError>,
) -> BatchCommit {
    let mut published = BTreeMap::new();
    let mut stopped = false;
    let outcomes = targets
        .iter()
        .zip(candidates)
        .map(|(target, candidate)| {
            let outcome = if stopped {
                BatchDisposition::Skipped
            } else {
                let digest = candidate.digest();
                match publish(target, candidate.clone(), &published) {
                    Ok(true) => {
                        published.insert(target.id, candidate);
                        BatchDisposition::Published { revision: digest }
                    }
                    Ok(false) => BatchDisposition::Unchanged { revision: digest },
                    Err(WriteError::PublishedButNotSynced { document, .. }) => {
                        stopped = true;
                        BatchDisposition::PublishedUnconfirmed {
                            revision: document.revision.digest(),
                        }
                    }
                    Err(error) => {
                        stopped = true;
                        BatchDisposition::Failed {
                            error: describe(&error),
                        }
                    }
                }
            };
            (target.id, outcome)
        })
        .collect();
    BatchCommit::Finished { outcomes }
}

fn prepare(
    root: &Path,
    vault: &Vault,
    targets: &[BatchTarget],
    change: &WorkItemBatchChange,
    page: &str,
    recorded_at: DateTime<Utc>,
) -> Prepared {
    let mut guards = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut statuses = BTreeMap::new();
    let mut locations = None;
    let mut links = BTreeMap::new();
    if matches!(change, WorkItemBatchChange::Move { .. }) {
        // Bind the hierarchy used to check cycles, ownership and inherited
        // placement. An added/removed descendant changes the approval too.
        links.extend(vault.work_item_query_rows().map(|row| {
            let link = vault.work_item(row.id).map_or(
                WorkItemLinks {
                    parent_id: row.parent_id,
                    project_id: row.project_id,
                },
                |doc| doc.data.links(),
            );
            (row.id, link)
        }));
        guards.extend(links.keys().copied());
        guards.extend(vault.projects.keys().copied());
        locations = Some(vault.work_item_locations.clone());
    }
    let mut candidates = Vec::new();
    let mut rows = Vec::new();
    for target in targets {
        let id = target.id;
        let mut row = BatchRow {
            id,
            title: String::new(),
            displayed_revision: target.revision.clone(),
            current_revision: vault.revision(id).map(Revision::digest),
            next_revision: None,
            before: None,
            after: None,
            property_changes: Vec::new(),
            descendants_affected: 0,
            error: None,
        };
        let candidate = (|| {
            if !seen.insert(id) {
                return Err(WriteError::DuplicateId { id });
            }
            let source = vault
                .outline_work_item_row(id)
                .ok_or(WriteError::StaleRevision { id })?;
            row.title = source.title.chars().take(96).collect();
            let item = source.work_item.expect("WorkItem outline");
            let before = BatchValues {
                status: item.status,
                parent_id: item.parent_id,
                project_id: source.project_id,
            };
            row.before = Some(before.clone());
            if row.current_revision.as_deref() != Some(&target.revision)
                || target.parent_id != before.parent_id
                || target.project_id != before.project_id
            {
                return Err(WriteError::StaleRevision { id });
            }
            guards.insert(id);
            let revision = vault.revision(id).expect("WorkItem revision");
            let mut after = before;
            let candidate = match change {
                WorkItemBatchChange::Patch { patch } => {
                    let candidate = prepare_work_item_patch(vault, id, revision, patch.clone())?;
                    if &candidate != revision {
                        row.property_changes = property_changes(revision, &candidate);
                    }
                    candidate
                }
                WorkItemBatchChange::Status { status } => {
                    let doc = vault
                        .work_item(id)
                        .ok_or(WriteError::NativeWorkItemRequired { id })?;
                    let candidate = prepare_work_item_status(
                        &doc.data,
                        revision,
                        *status,
                        recorded_at,
                        |dependencies| {
                            guards.extend(dependencies);
                            check_work_item_completion_with(id, dependencies, |id| {
                                statuses.get(&id).copied().unwrap_or_else(|| {
                                    vault.work_item_status(id).expect("validated prerequisite")
                                })
                            })
                        },
                    )?;
                    statuses.insert(id, *status);
                    after.status = *status;
                    candidate
                }
                WorkItemBatchChange::Move { destination } => {
                    let current = locations.as_mut().expect("move hierarchy");
                    let (candidate, next, next_links) =
                        prepare_move(vault, id, revision, *destination, &links)?;
                    after.parent_id = next_links.parent_id;
                    after.project_id = next[&id].project_id;
                    row.descendants_affected = current
                        .iter()
                        .filter(|(other, before)| {
                            if **other == id {
                                return false;
                            }
                            let after = next[other];
                            before.project_id != after.project_id || before.depth != after.depth
                        })
                        .count();
                    links.insert(id, next_links);
                    *current = next;
                    candidate
                }
            };
            // The history and status publish in one replacement. Its final
            // digest depends on the time sampled by the lock-held commit.
            if WorkItemCompletionKind::for_transition(
                row.before.as_ref().expect("before").status,
                after.status,
            )
            .is_none()
            {
                row.next_revision = Some(candidate.digest());
            }
            row.after = Some(after);
            Ok(candidate)
        })();
        match candidate {
            Ok(candidate) => candidates.push(candidate),
            Err(error) => row.error = Some(describe(&error)),
        }
        rows.push(row);
    }
    let approval = (!targets.is_empty() && rows.iter().all(|row| row.error.is_none())).then(|| {
        let mut hash = Sha256::new();
        hash.update(b"mcbtodo-work-item-batch-v1");
        hash.update(Sha256::digest(root.as_os_str().as_encoded_bytes()));
        hash.update(page.as_bytes());
        hash.update(serde_json::to_vec(&(change, &rows)).expect("serializable review"));
        for &id in &guards {
            hash.update(id.as_bytes());
            hash.update(vault.revision(id).expect("guard revision").digest());
            hash.update(Sha256::digest(
                vault
                    .source(id)
                    .expect("guard source")
                    .as_os_str()
                    .as_encoded_bytes(),
            ));
        }
        hex::encode(hash.finalize())
    });
    Prepared {
        review: BatchReview { rows, approval },
        candidates,
        guards,
    }
}

fn property_changes(before: &Revision, after: &Revision) -> Vec<PropertyChange> {
    use document::Metadata;
    use serde_json::{Value, json};

    fn values(revision: &Revision) -> [Value; 6] {
        let (title, metadata) = document::parse(revision.source_bytes()).expect("validated patch");
        let title = json!(title);
        match metadata {
            Metadata::WorkItem(item) => [
                title,
                json!(item.priority),
                json!(item.tags),
                json!(item.estimated_minutes),
                json!(item.planned_time),
                json!(item.deadline),
            ],
            Metadata::Task(item) => [
                title,
                json!(item.priority),
                json!(item.tags),
                Value::Null,
                Value::Null,
                json!(item.deadline),
            ],
            Metadata::Unit(item) => [
                title,
                json!(item.priority),
                json!(item.tags),
                json!(item.estimated_minutes),
                Value::Null,
                json!(item.deadline),
            ],
            _ => unreachable!("validated WorkItem schema"),
        }
    }

    fn excerpt(value: Value) -> String {
        let mut text = value.to_string();
        if text.len() > 128 {
            text.truncate(text.floor_char_boundary(128));
            text.push('…');
        }
        text
    }

    ["title", "priority", "tags", "estimate", "plan", "deadline"]
        .into_iter()
        .zip(values(before).into_iter().zip(values(after)))
        .filter(|(_, (before, after))| before != after)
        .map(|(field, (before, after))| PropertyChange {
            field: field.into(),
            before: excerpt(before),
            after: excerpt(after),
        })
        .collect()
}

fn prepare_move(
    vault: &Vault,
    id: Id,
    revision: &Revision,
    destination: WorkItemDestination,
    links: &BTreeMap<Id, WorkItemLinks>,
) -> Result<(Revision, BTreeMap<Id, WorkItemLocation>, WorkItemLinks), WriteError> {
    let doc = vault
        .work_item(id)
        .ok_or(WriteError::NativeWorkItemRequired { id })?;
    let before = doc.data.links();
    let next = match destination {
        WorkItemDestination::Independent => WorkItemLinks {
            parent_id: None,
            project_id: None,
        },
        WorkItemDestination::Project { id } => {
            if !vault.projects.contains_key(&id) {
                return Err(WriteError::ProjectNotFound { id });
            }
            WorkItemLinks {
                parent_id: None,
                project_id: Some(id),
            }
        }
        WorkItemDestination::Parent { id } if before.parent_id == Some(id) => before,
        WorkItemDestination::Parent { id } => WorkItemLinks {
            parent_id: Some(id),
            project_id: None,
        },
    };
    let mut candidate_links = links.clone();
    candidate_links.insert(id, next);
    let locations = resolve_work_item_locations(&candidate_links)
        .map_err(|error| WriteError::InvalidDocument(error.into()))?;
    let candidate = document::move_work_item(&revision.0, &doc.data, next)
        .map(Revision::from_source)
        .map_err(WriteError::InvalidDocument)?;
    if candidate != *revision && doc.data.status == WorkItemStatus::Archived {
        return Err(WriteError::InvalidDocument(anyhow!(
            "archived WorkItem {id} is read-only"
        )));
    }
    Ok((candidate, locations, next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::{Priority, WorkItemPatch};

    fn make_vault(ids: &[Id]) -> (tempfile::TempDir, VaultStore) {
        let dir = tempfile::tempdir().unwrap();
        let items = dir.path().join("work-items");
        fs::create_dir_all(&items).unwrap();
        for (index, id) in ids.iter().enumerate() {
            fs::write(
                items.join(format!("{id}.md")),
                format!(
                    "---\nschema: mcbtodo.work-item/v2\nid: {id}\npriority: normal\n---\n\n# Item {index}\n"
                ),
            )
            .unwrap();
        }
        let store = VaultStore::new(dir.path(), chrono_tz::UTC);
        (dir, store)
    }

    fn targets_for(root: &Path, ids: &[Id]) -> Vec<BatchTarget> {
        let vault = Vault::load(root, chrono_tz::UTC).unwrap();
        ids.iter()
            .map(|&id| BatchTarget {
                id,
                revision: vault.revision(id).unwrap().digest(),
                parent_id: None,
                project_id: None,
            })
            .collect()
    }

    #[test]
    fn status_batch_records_only_committed_transitions_with_matching_receipts() {
        use WorkItemStatus::{Completed, Todo};
        use mcbtodo_domain::WorkItemCompletionKind::{Completed as RecordedCompletion, Reopened};

        let ids = [Id::from_u128(41), Id::from_u128(42)];
        let (dir, store) = make_vault(&ids);
        let root = dir.path();
        let snapshot = || Vault::load(root, chrono_tz::UTC).unwrap();
        let child = snapshot().source(ids[1]).unwrap().to_owned();
        let original = fs::read_to_string(&child).unwrap();
        fs::write(
            &child,
            original.replacen(
                "priority:",
                &format!("depends_on: [{}]\npriority:", ids[0]),
                1,
            ),
        )
        .unwrap();
        let bytes = || ids.map(|id| fs::read(snapshot().source(id).unwrap()).unwrap());
        let page = "c".repeat(64);
        let initial_bytes = bytes();
        let complete = WorkItemBatchChange::Status { status: Completed };
        let reversed = targets_for(root, &[ids[1], ids[0]]);
        let blocked = store
            .review_work_item_batch(&reversed, &complete, &page)
            .unwrap();
        assert!(blocked.approval.is_none());
        assert_eq!(bytes(), initial_bytes);

        let commit =
            |targets: &[BatchTarget], change: &WorkItemBatchChange, review: &BatchReview| {
                store
                    .commit_work_item_batch(
                        targets,
                        change,
                        &page,
                        (review.approval.as_deref().unwrap(), &review.digest()),
                        false,
                    )
                    .unwrap()
            };
        let started = Utc::now();
        let mut original_targets = None;
        let mut original_review = None;
        for (status, kinds) in [
            (Completed, &[RecordedCompletion][..]),
            (Todo, &[RecordedCompletion, Reopened]),
            (
                Completed,
                &[RecordedCompletion, Reopened, RecordedCompletion],
            ),
        ] {
            let change = WorkItemBatchChange::Status { status };
            let targets = targets_for(root, &ids);
            let before = bytes();
            let review = store
                .review_work_item_batch(&targets, &change, &page)
                .unwrap();
            assert!(review.rows.iter().all(|row| row.next_revision.is_none()));
            assert_eq!(bytes(), before);
            let BatchCommit::Finished { outcomes } = commit(&targets, &change, &review) else {
                panic!("valid batch rejected");
            };
            let after = snapshot();
            for (id, outcome) in outcomes {
                assert!(matches!(
                    outcome, BatchDisposition::Published { revision }
                        if revision == after.revision(id).unwrap().digest()
                ));
                let item = &after.work_item(id).unwrap().data;
                assert_eq!(item.status, status);
                let history = after.work_item_history(id).unwrap().unwrap();
                assert!(
                    history
                        .iter()
                        .map(|entry| entry.kind)
                        .eq(kinds.iter().copied())
                );
                assert!(
                    history
                        .iter()
                        .all(|entry| { (started..=Utc::now()).contains(&entry.recorded_at) })
                );
            }
            if original_targets.is_none() {
                original_targets = Some(targets);
                original_review = Some(review);
            }
        }
        let before = bytes();
        assert!(matches!(
            commit(
                &original_targets.unwrap(),
                &complete,
                &original_review.unwrap()
            ),
            BatchCommit::Rejected { .. }
        ));
        let targets = targets_for(root, &ids);
        let review = store
            .review_work_item_batch(&targets, &complete, &page)
            .unwrap();
        assert!(matches!(
            commit(&targets, &complete, &review),
            BatchCommit::Finished { outcomes } if outcomes.iter().all(|(_, outcome)| {
                matches!(outcome, BatchDisposition::Unchanged { .. })
            })
        ));
        assert_eq!(bytes(), before);
        assert!(store.work_unit_completed_events().unwrap().is_empty());
    }

    #[test]
    fn mid_batch_failure_stops_prefix_matches_disk_and_allows_fresh_retry() {
        let ids = [Id::from_u128(11), Id::from_u128(12), Id::from_u128(13)];
        let (dir, store) = make_vault(&ids);
        let page = "a".repeat(64);
        let change = WorkItemBatchChange::Patch {
            patch: WorkItemPatch {
                priority: Some(Priority::Urgent),
                ..Default::default()
            },
        };
        let targets = targets_for(dir.path(), &ids);
        let vault = Vault::load(dir.path(), chrono_tz::UTC).unwrap();
        let prepared = prepare(
            &dir.path().canonicalize().unwrap(),
            &vault,
            &targets,
            &change,
            &page,
            DateTime::UNIX_EPOCH,
        );
        assert!(prepared.review.approval.is_some());

        let original_12 = fs::read(vault.source(ids[1]).unwrap()).unwrap();
        let original_13 = fs::read(vault.source(ids[2]).unwrap()).unwrap();
        let external_12 = String::from_utf8(original_12.clone())
            .unwrap()
            .replace("# Item 1", "# External edit");

        // Publish item 0, then simulate an out-of-band edit to item 1 before item 1 replaces.
        let receipt = publish_prefix(
            &targets,
            prepared.candidates,
            |target, candidate, published| {
                let revision = vault.revision(target.id).unwrap();
                let path = vault.source(target.id).unwrap();
                if target.id == ids[1] {
                    fs::write(path, &external_12).unwrap();
                }
                replace_checked(path.to_owned(), target.id, revision, candidate, || {
                    for &id in &prepared.guards {
                        check_on_disk(
                            vault.source(id).unwrap(),
                            id,
                            published.get(&id).or_else(|| vault.revision(id)).unwrap(),
                        )?;
                    }
                    Ok(())
                })?;
                Ok(true)
            },
        );

        assert!(!receipt.succeeded());
        let BatchCommit::Finished { outcomes } = receipt else {
            panic!("expected finished partial receipt");
        };
        assert_eq!(outcomes.len(), 3);
        let published_rev = match &outcomes[0] {
            (id, BatchDisposition::Published { revision }) if *id == ids[0] => revision.clone(),
            other => panic!("expected item 0 published, got {other:?}"),
        };
        assert!(matches!(
            &outcomes[1],
            (id, BatchDisposition::Failed { error }) if *id == ids[1] && error.contains("stale revision")
        ));
        assert!(matches!(&outcomes[2], (id, BatchDisposition::Skipped) if *id == ids[2]));

        // Verify disk matches receipt exactly and the Vault remains valid.
        let reloaded = Vault::load(dir.path(), chrono_tz::UTC).unwrap();
        assert_eq!(reloaded.revision(ids[0]).unwrap().digest(), published_rev);
        assert_eq!(
            fs::read_to_string(reloaded.source(ids[1]).unwrap()).unwrap(),
            external_12
        );
        assert_eq!(
            fs::read(reloaded.source(ids[2]).unwrap()).unwrap(),
            original_13
        );

        // Fresh review and commit finishes the remaining targets cleanly.
        let retry_targets = targets_for(dir.path(), &ids[1..]);
        let review = store
            .review_work_item_batch(&retry_targets, &change, &page)
            .unwrap();
        let approval = review.approval.clone().unwrap();
        let digest = review.digest();
        let retried = store
            .commit_work_item_batch(&retry_targets, &change, &page, (&approval, &digest), false)
            .unwrap();
        assert!(retried.succeeded());
        let final_vault = Vault::load(dir.path(), chrono_tz::UTC).unwrap();
        for id in ids {
            assert_eq!(
                final_vault.work_item(id).unwrap().data.priority,
                Priority::Urgent
            );
        }
        assert_eq!(
            final_vault.work_item(ids[1]).unwrap().title,
            "External edit"
        );
    }

    #[test]
    fn unconfirmed_durability_stops_prefix_and_marks_remaining_skipped() {
        let ids = [Id::from_u128(21), Id::from_u128(22), Id::from_u128(23)];
        let (dir, _) = make_vault(&ids);
        let targets = targets_for(dir.path(), &ids);
        let vault = Vault::load(dir.path(), chrono_tz::UTC).unwrap();
        let candidates: Vec<_> = ids
            .iter()
            .map(|&id| {
                Revision::from_source(
                    vault
                        .revision(id)
                        .unwrap()
                        .source_bytes()
                        .replace("priority: normal", "priority: high"),
                )
            })
            .collect();
        let receipt = publish_prefix(&targets, candidates, |target, candidate, _| {
            if target.id == ids[1] {
                Err(WriteError::PublishedButNotSynced {
                    document: PersistedDocument {
                        id: target.id,
                        path: vault.source(target.id).unwrap().to_owned(),
                        revision: candidate,
                    },
                    source: io::Error::other("simulated dir sync failure"),
                })
            } else {
                Ok(true)
            }
        });
        assert!(!receipt.succeeded());
        let BatchCommit::Finished { outcomes } = receipt else {
            panic!("expected finished receipt");
        };
        assert!(matches!(outcomes[0].1, BatchDisposition::Published { .. }));
        assert!(matches!(
            outcomes[1].1,
            BatchDisposition::PublishedUnconfirmed { .. }
        ));
        assert!(matches!(outcomes[2].1, BatchDisposition::Skipped));
    }

    #[test]
    fn nonblocking_commit_reports_busy_lock_without_writing() {
        let ids = [Id::from_u128(31)];
        let (dir, store) = make_vault(&ids);
        let page = "b".repeat(64);
        let change = WorkItemBatchChange::Patch {
            patch: WorkItemPatch {
                priority: Some(Priority::High),
                ..Default::default()
            },
        };
        let targets = targets_for(dir.path(), &ids);
        let review = store
            .review_work_item_batch(&targets, &change, &page)
            .unwrap();
        let approval = review.approval.clone().unwrap();
        let digest = review.digest();
        let before = fs::read(dir.path().join(format!("work-items/{}.md", ids[0]))).unwrap();

        let _held = super::super::lock(&dir.path().canonicalize().unwrap()).unwrap();
        let error = store
            .commit_work_item_batch(&targets, &change, &page, (&approval, &digest), true)
            .unwrap_err();
        let busy = matches!(
            &error,
            WriteError::Storage(source)
                if source.chain().any(|cause| {
                    cause
                        .downcast_ref::<io::Error>()
                        .is_some_and(|err| err.kind() == io::ErrorKind::WouldBlock)
                })
        );
        assert!(busy, "expected WouldBlock storage error, got {error:#}");
        assert_eq!(
            fs::read(dir.path().join(format!("work-items/{}.md", ids[0]))).unwrap(),
            before
        );
    }
}
