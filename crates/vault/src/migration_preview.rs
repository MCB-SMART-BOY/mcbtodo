use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{Context, Result};
use chrono_tz::Tz;
use mcbtodo_domain::{Id, Task, WorkItem, WorkItemCompleted, WorkItemReadiness, WorkUnit};
use mcbtodo_storage_sqlite::completion_journal::{CompletionJournal, CompletionSnapshotEntry};
use serde::Serialize;
use serde_json::Value;

use crate::{Document, Vault, coverage, document};

mod rehearsal;
pub use rehearsal::WorkItemRehearsal;

const TASK_SCHEMA: &str = "mcbtodo.task/v1";
const UNIT_SCHEMA: &str = "mcbtodo.work-unit/v1";
const ITEM_SCHEMA: &str = "mcbtodo.work-item/v2";

#[derive(Serialize)]
pub struct WorkItemMigrationPreview {
    schema: &'static str,
    vault_id: Option<String>,
    summary: Summary,
    blocked: bool,
    blockers: Vec<Blocker>,
    items: Vec<MigrationItem>,
    completion_journal: Vec<CompletionSnapshotEntry>,
    /// Join back to the immutable journal by event UUID for sequence, device,
    /// original revisions and delivery eligibility.
    completion_targets: Vec<WorkItemCompleted>,
    workspace_checks_required: [&'static str; 5],
}

#[derive(Serialize)]
struct Summary {
    tasks: usize,
    work_units: usize,
    total: usize,
    previewable: usize,
    blocked: usize,
}

#[derive(Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
enum Blocker {
    UnsupportedWorkItemLayout { paths: Vec<String> },
    PendingCompletionInVault { event_id: Id },
    UnresolvedCompletion { event_id: Id },
    AmbiguousCompletion { event_id: Id },
    InboxIdentityConflict { inbox_id: Id, work_item_id: Id },
}

#[derive(Serialize)]
struct MigrationItem {
    id: Id,
    source: Source,
    proposed: Proposal,
    disposition: Disposition,
    references: Vec<Reference>,
    issues: Vec<Issue>,
}

#[derive(Serialize)]
struct Source {
    schema: &'static str,
    path: String,
    revision: String,
}

#[derive(Serialize)]
struct Proposal {
    schema: &'static str,
    path: String,
    title: String,
    markdown: String,
    fields: WorkItem,
    readiness: WorkItemReadiness,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    Previewable,
    Blocked,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Relation {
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
enum Issue {
    TargetPathOccupied { path: String },
    UnknownField { pointer: String },
    UninspectableFrontMatter { detail: String },
    UnsupportedEstimate { minutes: u32 },
}

impl Vault {
    /// Previews legacy records from one validated, quiescent Vault snapshot.
    pub fn preview_work_item_migration(
        root: &Path,
        timezone: Tz,
    ) -> Result<WorkItemMigrationPreview> {
        let root = root.canonicalize()?;
        let lock = crate::projection::acquire_existing_read_lock(&root)?;
        let (vault, target_paths, vault_id) = coverage::preview_input(&root, timezone)?;
        let report = vault.migration_preview(&root, target_paths, vault_id)?;
        crate::projection::verify_read_lock(&root, lock.as_ref())?;
        Ok(report)
    }

    fn migration_preview(
        &self,
        root: &Path,
        target_paths: Vec<String>,
        vault_id: Option<String>,
    ) -> Result<WorkItemMigrationPreview> {
        let mut items = BTreeMap::new();
        for task in self.tasks.values() {
            items.insert(
                task.data.id,
                self.migration_item(root, task, TASK_SCHEMA, map_task(&task.data), vec![])?,
            );
        }
        for unit in self.units.values() {
            let (fields, issues) = map_unit(&unit.data);
            items.insert(
                unit.data.id,
                self.migration_item(root, unit, UNIT_SCHEMA, fields, issues)?,
            );
        }

        let mut blockers = Vec::new();
        if !target_paths.is_empty() {
            for path in &target_paths {
                let stem = Path::new(path).file_stem().and_then(|s| s.to_str());
                if let Some(id) = stem.and_then(|s| s.parse::<Id>().ok())
                    && let Some(item) = items.get_mut(&id)
                    && path.eq_ignore_ascii_case(&item.proposed.path)
                {
                    item.issues
                        .push(Issue::TargetPathOccupied { path: path.clone() });
                }
            }
            blockers.push(Blocker::UnsupportedWorkItemLayout {
                paths: target_paths,
            });
        }
        self.collect_references(root, &mut items, &mut blockers)?;
        let mut completion_journal = Vec::new();
        let mut completion_targets = Vec::new();
        let mut event_ids = BTreeSet::new();
        CompletionJournal::inspect_snapshot(root, |entry| {
            let event = &entry.record.event;
            if entry.record.sequence <= 0 || !event_ids.insert(event.event_id) {
                blockers.push(Blocker::AmbiguousCompletion {
                    event_id: event.event_id,
                });
            }
            // A historical parent and project need not be the current parent
            // and project. Resolve their original kinds independently.
            if !self.units.contains_key(&event.work_unit_id)
                || !self.tasks.contains_key(&event.parent_task_id)
                || !self.projects.contains_key(&event.project_id)
            {
                blockers.push(Blocker::UnresolvedCompletion {
                    event_id: event.event_id,
                });
            }
            if entry.pending {
                blockers.push(Blocker::PendingCompletionInVault {
                    event_id: event.event_id,
                });
            } else {
                completion_targets.push(WorkItemCompleted::from(event));
            }
            completion_journal.push(entry);
            Ok(())
        })
        .context("reading completion journal for migration preview")?;

        let mut blocked = 0;
        for item in items.values_mut() {
            if !blockers.is_empty() || !item.issues.is_empty() {
                item.disposition = Disposition::Blocked;
                blocked += 1;
            }
        }
        Ok(WorkItemMigrationPreview {
            schema: "mcbtodo.work-item-migration-preview/v2",
            vault_id,
            summary: Summary {
                tasks: self.tasks.len(),
                work_units: self.units.len(),
                total: items.len(),
                previewable: items.len() - blocked,
                blocked,
            },
            blocked: blocked > 0 || !blockers.is_empty(),
            blockers,
            items: items.into_values().collect(),
            completion_journal,
            completion_targets,
            workspace_checks_required: [
                "published_workflow_revisions_and_authorizations",
                "workflow_runs_steps_artifacts_and_evidence",
                "workflow_trigger_rules_cursors_and_receipts",
                "proposal_targets_and_observed_revisions",
                "focus_sessions_and_active_timers",
            ],
        })
    }

    fn collect_references(
        &self,
        root: &Path,
        items: &mut BTreeMap<Id, MigrationItem>,
        blockers: &mut Vec<Blocker>,
    ) -> Result<()> {
        // Both ends of a v1 edge belong to this batch. Record both views of
        // that edge, keeping the v1 paths as the source of the relationship.
        for task in self.tasks.values() {
            if let Some(occurrence) = task.data.occurrence {
                link(
                    items,
                    task.data.id,
                    occurrence.template_id,
                    Relation::RecurrenceTemplate,
                    Relation::RecurrenceOccurrence,
                );
            }
        }
        for doc in self.units.values() {
            let unit = &doc.data;
            link(
                items,
                unit.id,
                unit.parent_task_id,
                Relation::Parent,
                Relation::Child,
            );
            for &id in &unit.depends_on {
                link(
                    items,
                    unit.id,
                    id,
                    Relation::Prerequisite,
                    Relation::Dependent,
                );
            }
        }
        // Keep source paths and kinds for audit. In v2 both targets are WorkItems.
        for doc in self.reminders.values() {
            if let Some(target) = doc.data.target_id
                && let Some(item) = items.get_mut(&target)
            {
                item.external_reference(
                    Relation::Reminder,
                    doc.data.id,
                    "mcbtodo.reminder/v1",
                    relative_path(root, &doc.path)?,
                );
            }
        }
        for doc in self.inbox.values() {
            let id = doc.data.work_item_id();
            let Some(existing) = self.revision(id) else {
                continue;
            };
            // A published Task can change after assignment. Before assignment
            // only the exact bytes accepted by a v1 triage retry prove ownership.
            let matches_capture = match (self.tasks.get(&id), doc.data.project_id) {
                (None, assigned) => match self.units.get(&id) {
                    Some(unit) => {
                        if let Some(project) = assigned {
                            doc.data.filed_work_id == Some(id) && unit.data.project_id == project
                        } else {
                            let (_, (source, _)) = crate::persistence::inbox_unit(
                                &doc.data,
                                self.revisions[&doc.data.id].source_bytes(),
                                unit.data.project_id,
                            )?;
                            existing.source_bytes() == source
                        }
                    }
                    None => false,
                },
                (Some(task), Some(project)) => {
                    doc.data.filed_work_id.is_none() && task.data.project_id == project
                }
                (Some(task), None) => {
                    let source = self.revisions[&doc.data.id].source_bytes();
                    existing.source_bytes()
                        == crate::persistence::inbox_task_source(
                            &doc.data,
                            source,
                            task.data.project_id,
                        )?
                        .0
                }
            };
            if !matches_capture {
                blockers.push(Blocker::InboxIdentityConflict {
                    inbox_id: doc.data.id,
                    work_item_id: id,
                });
            } else if let Some(item) = items.get_mut(&id) {
                item.external_reference(
                    Relation::InboxCapture,
                    doc.data.id,
                    "mcbtodo.inbox-entry/v1",
                    relative_path(root, &doc.path)?,
                );
            }
        }
        Ok(())
    }

    fn migration_item<T: Serialize>(
        &self,
        root: &Path,
        doc: &Document<T>,
        schema: &'static str,
        fields: WorkItem,
        mut issues: Vec<Issue>,
    ) -> Result<MigrationItem> {
        let id = fields.id;
        let revision = self
            .revision(id)
            .context("missing legacy document revision")?;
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
        let project_id = fields.project_id.context("missing legacy Project")?;
        let readiness = WorkItemReadiness::derive(
            fields.status,
            fields
                .depends_on
                .iter()
                .map(|id| (*id, self.units[id].data.status.into())),
        );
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
                readiness,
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

fn map_task(task: &Task) -> WorkItem {
    WorkItem {
        project_id: Some(task.project_id),
        status: task.status,
        priority: task.priority,
        tags: task.tags.clone(),
        active_period: task.active_period,
        deadline: task.deadline,
        recurrence: task.recurrence,
        occurrence: task.occurrence,
        ..WorkItem::new(task.id)
    }
}

fn map_unit(unit: &WorkUnit) -> (WorkItem, Vec<Issue>) {
    let mut issues = Vec::new();
    if unit.estimated_minutes == Some(0) {
        issues.push(Issue::UnsupportedEstimate { minutes: 0 });
    }
    (
        WorkItem {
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

impl MigrationItem {
    fn reference(&self, relation: Relation) -> Reference {
        Reference {
            relation,
            id: self.id,
            schema: self.source.schema,
            path: self.source.path.clone(),
        }
    }

    fn external_reference(
        &mut self,
        relation: Relation,
        id: Id,
        schema: &'static str,
        path: String,
    ) {
        self.references.push(Reference {
            relation,
            id,
            schema,
            path,
        });
    }
}

fn link(
    items: &mut BTreeMap<Id, MigrationItem>,
    from: Id,
    to: Id,
    outgoing: Relation,
    incoming: Relation,
) {
    let target = items[&to].reference(outgoing);
    let source = items[&from].reference(incoming);
    items
        .get_mut(&from)
        .expect("validated source")
        .references
        .push(target);
    items
        .get_mut(&to)
        .expect("validated target")
        .references
        .push(source);
}

fn relative_path(root: &Path, path: &Path) -> Result<String> {
    Ok(path
        .strip_prefix(root)?
        .to_str()
        .context("migration preview requires UTF-8 Vault paths")?
        .replace(std::path::MAIN_SEPARATOR, "/"))
}
