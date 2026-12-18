use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use chrono_tz::Tz;
use mcbtodo_domain::{EvidenceRef, Id, Task, WorkItem, WorkUnit};
use mcbtodo_storage_sqlite::completion_journal::{CompletionJournal, CompletionSnapshotEntry};
use serde::Serialize;
use serde_json::Value;

use crate::{Document, Vault, document};

const TASK_SCHEMA: &str = "mcbtodo.task/v1";
const UNIT_SCHEMA: &str = "mcbtodo.work-unit/v1";
const ITEM_SCHEMA: &str = "mcbtodo.work-item/v2";

#[derive(Serialize)]
pub struct ReviewedMigrationPreview {
    schema: &'static str,
    timezone: Tz,
    pub(super) items: Vec<MigrationItem>,
    pub(super) completion_journal: Vec<CompletionSnapshotEntry>,
    workspace_checks_required: [&'static str; 5],
}

#[derive(Serialize)]
pub(super) struct MigrationItem {
    pub id: Id,
    pub source: Source,
    pub proposed: Proposal,
    disposition: Disposition,
    references: Vec<Reference>,
    pub issues: Vec<Issue>,
}

#[derive(Serialize)]
pub(super) struct Source {
    pub schema: &'static str,
    pub path: String,
    pub revision: String,
}

#[derive(Serialize)]
pub(super) struct Proposal {
    pub schema: &'static str,
    pub path: String,
    title: String,
    pub markdown: String,
    pub fields: WorkItem,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    Previewable,
    Blocked,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Relation {
    Project,
    Parent,
    Child,
    Prerequisite,
    Dependent,
    RecurrenceTemplate,
    RecurrenceOccurrence,
    Reminder,
    InboxCapture,
}

#[derive(Serialize)]
struct Reference {
    relation: Relation,
    id: Id,
    schema: &'static str,
    path: String,
}

#[derive(Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub(super) enum Issue {
    TargetPathOccupied {
        path: String,
        occupant_id: Option<Id>,
    },
    UnknownField {
        pointer: String,
    },
    UninspectableFrontMatter {
        detail: String,
    },
    UnsupportedRecurrence {
        value: Value,
    },
    UnsupportedOccurrence {
        value: Value,
    },
    UnsupportedEstimate {
        minutes: u32,
    },
    LegacyReferenceRequiresReview {
        relation: Relation,
        id: Id,
    },
    LegacyWorkflowBinding,
    EvidenceRequiresWorkspaceReview {
        reference: EvidenceRef,
    },
    CompletionHistory {
        event_id: Id,
        pending: bool,
    },
    PendingCompletionInVault {
        event_id: Id,
    },
}

impl Vault {
    /// Previews legacy records from one validated, quiescent Vault snapshot.
    pub fn preview_reviewed_work_item_migration(
        root: &Path,
        timezone: Tz,
    ) -> Result<ReviewedMigrationPreview> {
        let root = root.canonicalize()?;
        let lock = crate::projection::read_lock(&root, false)?;
        let (vault, root, target_paths) = Self::load_with_work_item_paths(&root, timezone)?;
        let preview = vault.reviewed_migration_preview(&root, &target_paths)?;
        crate::projection::verify_read_lock(&root, lock.as_ref())?;
        Ok(preview)
    }

    pub(super) fn reviewed_migration_preview(
        &self,
        root: &Path,
        target_paths: &[PathBuf],
    ) -> Result<ReviewedMigrationPreview> {
        let mut items = BTreeMap::new();
        for task in self.tasks.values() {
            let (fields, issues) = map_task(&task.data)?;
            items.insert(
                task.data.id,
                self.reviewed_migration_item(root, task, TASK_SCHEMA, fields, issues)?,
            );
        }
        for unit in self.units.values() {
            let (fields, issues) = map_unit(&unit.data);
            items.insert(
                unit.data.id,
                self.reviewed_migration_item(root, unit, UNIT_SCHEMA, fields, issues)?,
            );
        }

        let occupants: BTreeMap<_, _> = self
            .work_items
            .values()
            .map(|doc| (&doc.path, doc.data.id))
            .collect();
        for path in target_paths {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let folded = name.to_ascii_lowercase();
            let Some(id) = folded
                .strip_suffix(".md")
                .and_then(|stem| stem.parse::<Id>().ok())
            else {
                continue;
            };
            if let Some(item) = items.get_mut(&id)
                && folded == format!("{id}.md")
            {
                item.issues.push(Issue::TargetPathOccupied {
                    path: relative_path(root, path)?,
                    occupant_id: occupants.get(path).copied(),
                });
            }
        }
        let mut references = References {
            root,
            items: &mut items,
        };
        for task in self.tasks.values() {
            if let Some(occurrence) = task.data.occurrence {
                references.link(
                    (task.data.id, &task.path, TASK_SCHEMA),
                    (
                        occurrence.template_id,
                        &self.tasks[&occurrence.template_id].path,
                        TASK_SCHEMA,
                    ),
                    Relation::RecurrenceTemplate,
                    Relation::RecurrenceOccurrence,
                    false,
                )?;
            }
        }
        for doc in self.units.values() {
            let unit = &doc.data;
            let from = (unit.id, doc.path.as_path(), UNIT_SCHEMA);
            references.link(
                from,
                (
                    unit.parent_task_id,
                    &self.tasks[&unit.parent_task_id].path,
                    TASK_SCHEMA,
                ),
                Relation::Parent,
                Relation::Child,
                true,
            )?;
            for &id in &unit.depends_on {
                references.link(
                    from,
                    (id, &self.units[&id].path, UNIT_SCHEMA),
                    Relation::Prerequisite,
                    Relation::Dependent,
                    true,
                )?;
            }
        }
        for doc in self.work_items.values() {
            let from = (doc.data.id, doc.path.as_path(), ITEM_SCHEMA);
            if let Some(parent) = doc.data.parent_id {
                references.add(parent, from, Relation::Child, false)?;
            }
            for &id in &doc.data.depends_on {
                references.add(id, from, Relation::Dependent, false)?;
            }
        }
        for doc in self.reminders.values() {
            if let Some(id) = doc.data.target_id {
                references.add(
                    id,
                    (doc.data.id, &doc.path, "mcbtodo.reminder/v1"),
                    Relation::Reminder,
                    true,
                )?;
            }
        }
        for doc in self.inbox.values() {
            references.add(
                doc.data.task_id(),
                (doc.data.id, &doc.path, "mcbtodo.inbox-entry/v1"),
                Relation::InboxCapture,
                true,
            )?;
        }
        let mut completion_journal = Vec::new();
        CompletionJournal::inspect_snapshot(root, |entry| {
            let event = &entry.record.event;
            for id in [event.work_unit_id, event.parent_task_id] {
                if let Some(item) = items.get_mut(&id) {
                    item.issues.push(Issue::CompletionHistory {
                        event_id: event.event_id,
                        pending: entry.pending,
                    });
                }
            }
            if entry.pending {
                // Vault writers cannot proceed while a prepared intent needs reconciliation.
                for item in items.values_mut() {
                    item.issues.push(Issue::PendingCompletionInVault {
                        event_id: event.event_id,
                    });
                }
            }
            completion_journal.push(entry);
            Ok(())
        })
        .context("reading completion journal for migration preview")?;

        let items = items
            .into_values()
            .map(|mut item| {
                if !item.issues.is_empty() {
                    item.disposition = Disposition::Blocked;
                }
                item
            })
            .collect();
        Ok(ReviewedMigrationPreview {
            schema: "mcbtodo.work-item-migration-preview/v1",
            timezone: self.timezone(),
            items,
            completion_journal,
            workspace_checks_required: [
                "published_workflow_revisions_and_authorizations",
                "workflow_runs_steps_artifacts_and_evidence",
                "workflow_trigger_rules_cursors_and_receipts",
                "proposal_targets_and_observed_revisions",
                "focus_sessions_and_active_timers",
            ],
        })
    }

    fn reviewed_migration_item<T: Serialize>(
        &self,
        root: &Path,
        doc: &Document<T>,
        schema: &'static str,
        fields: WorkItem,
        mut issues: Vec<Issue>,
    ) -> Result<MigrationItem> {
        let id = fields.id;
        let revision = self.revision(id).expect("validated legacy document");
        let (_, header, _, markdown) = document::split(revision.source_bytes())?;
        match serde_saphyr::from_str::<Value>(header) {
            Ok(raw) => {
                let mut known = serde_json::to_value(&doc.data)?;
                known["schema"] = Value::String(schema.into());
                // The legacy representations omit these keys when unset.
                let optional: &[&str] = if schema == TASK_SCHEMA {
                    &["recurrence", "occurrence"]
                } else {
                    &["workflow_revision", "evidence"]
                };
                let fields = known.as_object_mut().expect("serialized legacy struct");
                for key in optional {
                    fields.entry(*key).or_insert(Value::Null);
                }
                collect_unknown_fields(&raw, &known, "", &mut issues);
            }
            Err(err) => issues.push(Issue::UninspectableFrontMatter {
                detail: err.to_string(),
            }),
        }
        let project_id = self.work_item_locations[&id]
            .project_id
            .expect("legacy Project");
        Ok(MigrationItem {
            id,
            source: Source {
                schema,
                path: relative_path(root, &doc.path)?,
                revision: revision.digest(),
            },
            proposed: Proposal {
                schema: ITEM_SCHEMA,
                path: format!("work-items/{id}.md"),
                title: doc.title.clone(),
                markdown: markdown.into(),
                fields,
            },
            disposition: Disposition::Previewable,
            references: vec![Reference {
                relation: Relation::Project,
                id: project_id,
                schema: "mcbtodo.project/v1",
                path: relative_path(root, &self.projects[&project_id].path)?,
            }],
            issues,
        })
    }
}

fn map_task(task: &Task) -> Result<(WorkItem, Vec<Issue>)> {
    let mut issues = Vec::new();
    if let Some(rule) = task.recurrence {
        issues.push(Issue::UnsupportedRecurrence {
            value: serde_json::to_value(rule)?,
        });
    }
    if let Some(occurrence) = task.occurrence {
        issues.push(Issue::UnsupportedOccurrence {
            value: serde_json::to_value(occurrence)?,
        });
    }
    Ok((
        WorkItem {
            id: task.id,
            project_id: Some(task.project_id),
            status: task.status,
            priority: task.priority,
            tags: task.tags.clone(),
            active_period: task.active_period,
            deadline: task.deadline,
            ..WorkItem::new(task.id)
        },
        issues,
    ))
}

fn map_unit(unit: &WorkUnit) -> (WorkItem, Vec<Issue>) {
    let mut issues = Vec::new();
    if unit.estimated_minutes == Some(0) {
        issues.push(Issue::UnsupportedEstimate { minutes: 0 });
    }
    if unit.workflow_revision.is_some() {
        // The v2 field preserves the hash, but v1 completion still dispatches by WorkUnit.
        issues.push(Issue::LegacyWorkflowBinding);
    }
    issues.extend(
        unit.evidence
            .iter()
            .map(|&reference| Issue::EvidenceRequiresWorkspaceReview { reference }),
    );
    (
        WorkItem {
            id: unit.id,
            project_id: Some(unit.project_id),
            parent_id: Some(unit.parent_task_id),
            status: unit.status.into(),
            priority: unit.priority,
            tags: unit.tags.clone(),
            depends_on: unit.depends_on.clone(),
            estimated_minutes: unit.estimated_minutes.and_then(std::num::NonZeroU32::new),
            deadline: unit.deadline,
            time_blocks: unit.time_blocks.clone(),
            workflow_revision: unit.workflow_revision.clone(),
            evidence: unit.evidence.clone(),
            ..WorkItem::new(unit.id)
        },
        issues,
    )
}

fn collect_unknown_fields(raw: &Value, known: &Value, pointer: &str, issues: &mut Vec<Issue>) {
    match (raw, known) {
        (Value::Object(raw), Value::Object(known)) => {
            let mut keys: Vec<_> = raw.keys().collect();
            keys.sort_unstable();
            for key in keys {
                let value = &raw[key];
                let pointer = format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"));
                if let Some(known) = known.get(key) {
                    collect_unknown_fields(value, known, &pointer, issues);
                } else {
                    issues.push(Issue::UnknownField { pointer });
                }
            }
        }
        (Value::Array(raw), Value::Array(known)) => {
            for (index, (value, known)) in raw.iter().zip(known).enumerate() {
                collect_unknown_fields(value, known, &format!("{pointer}/{index}"), issues);
            }
        }
        _ => {}
    }
}

type RelatedDocument<'a> = (Id, &'a Path, &'static str);

struct References<'a> {
    root: &'a Path,
    items: &'a mut BTreeMap<Id, MigrationItem>,
}

impl References<'_> {
    fn add(
        &mut self,
        target: Id,
        document: RelatedDocument<'_>,
        relation: Relation,
        legacy_only: bool,
    ) -> Result<()> {
        if let Some(item) = self.items.get_mut(&target) {
            let (id, path, schema) = document;
            item.references.push(Reference {
                relation,
                id,
                schema,
                path: relative_path(self.root, path)?,
            });
            if legacy_only {
                item.issues
                    .push(Issue::LegacyReferenceRequiresReview { relation, id });
            }
        }
        Ok(())
    }

    fn link(
        &mut self,
        from: RelatedDocument<'_>,
        to: RelatedDocument<'_>,
        outgoing: Relation,
        incoming: Relation,
        legacy_only: bool,
    ) -> Result<()> {
        self.add(from.0, to, outgoing, false)?;
        self.add(to.0, from, incoming, legacy_only)
    }
}

fn relative_path(root: &Path, path: &Path) -> Result<String> {
    path.strip_prefix(root)?
        .iter()
        .map(|part| {
            part.to_str()
                .context("migration preview requires UTF-8 Vault paths")
        })
        .collect::<Result<Vec<_>>>()
        .map(|parts| parts.join("/"))
}
