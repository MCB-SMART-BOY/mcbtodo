//! Independent read path for the subset of v2 produced by a v1 migration.
//! The caller also checks a closed file inventory including attachments,
//! unchanged Project and Calendar documents and the original SQLite bytes.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{
    CalendarEntry, CalendarItem, Id, InboxEntry, TaskGraph, WorkItem, WorkItemCompleted,
    WorkItemReadiness, recurrence::Reminder, time::DateSpan,
};
use mcbtodo_storage_sqlite::completion_journal::CompletionJournal;
use serde::{Deserialize, Serialize};

use super::{Metadata, VAULT_METADATA_FILE, WorkItemMigrationPreview};
use crate::{Vault, document};

#[derive(Deserialize)]
#[serde(tag = "schema")]
enum Header {
    #[serde(rename = "mcbtodo.work-item/v2")]
    Item(Box<WorkItem>),
    #[serde(rename = "mcbtodo.reminder/v2")]
    Reminder(Reminder),
    #[serde(rename = "mcbtodo.inbox-entry/v2")]
    Inbox(InboxEntry),
}

#[derive(Serialize, Default)]
pub(super) struct Verified {
    vault_id: String,
    temporary_identity: bool,
    work_items: usize,
    templates: usize,
    occurrences: usize,
    dependencies: usize,
    calendar_entries: usize,
    reminders: usize,
    inbox_entries: usize,
    inbox_targets: usize,
    workflow_bindings: usize,
    evidence: usize,
    completions: usize,
    workflow_eligible_completions: usize,
}

impl Vault {
    pub(super) fn verify_candidate(
        &self,
        original: &Path,
        candidate: &Path,
        preview: &WorkItemMigrationPreview,
        metadata: &Metadata,
    ) -> Result<Verified> {
        let root: Metadata =
            serde_json::from_slice(&fs::read(candidate.join(VAULT_METADATA_FILE))?)?;
        ensure!(
            root == *metadata && root.schema == "mcbtodo.vault/v2",
            "mismatched v2 identity"
        );
        ensure!(
            Self::load(candidate, self.timezone).is_err(),
            "legacy reader accepted v2"
        );
        let mut verified = Verified {
            vault_id: root.vault_id,
            temporary_identity: preview.vault_id.is_none(),
            ..Verified::default()
        };
        let mut items = BTreeMap::new();
        for row in &preview.items {
            let source = fs::read_to_string(candidate.join(format!("work-items/{}.md", row.id)))?;
            let (_, header, _, body) = document::split(&source)?;
            let Header::Item(item) = serde_saphyr::from_str(header)? else {
                anyhow::bail!("expected WorkItem {}", row.id);
            };
            let item = *item;
            ensure!(
                item.id == row.id && item == row.proposed.fields && body == row.proposed.markdown,
                "WorkItem {} differs from v1 mapping",
                row.id
            );
            ensure!(
                items.insert(item.id, item).is_none(),
                "duplicate WorkItem {}",
                row.id
            );
        }
        ensure!(
            items.len() == self.tasks.len() + self.units.len(),
            "incomplete WorkItem coverage"
        );
        verified.work_items = items.len();
        let order = TaskGraph::work_item_order(items.values())?;
        ensure!(
            order
                .into_iter()
                .filter(|id| self.units.contains_key(id))
                .eq(self.graph.order().iter().copied()),
            "WorkUnit topological order changed"
        );
        let mut calendar = BTreeMap::<Id, Vec<CalendarItem>>::new();
        for entry in self
            .calendar()
            .into_iter()
            .filter(|e| items.contains_key(&e.id))
        {
            calendar.entry(entry.id).or_default().push(entry.into());
        }
        for row in &preview.items {
            let item = &items[&row.id];
            let project = item.project_id.context("missing migrated Project")?;
            ensure!(
                self.projects.contains_key(&project),
                "missing Project {project}"
            );
            if let Some(parent) = item.parent_id {
                let parent = items.get(&parent).context("missing parent")?;
                ensure!(
                    parent.parent_id.is_none() && parent.project_id == Some(project),
                    "unexpected hierarchy after migration"
                );
            }
            if let Some(instance) = item.occurrence {
                let template = items
                    .get(&instance.template_id)
                    .context("missing template")?;
                let rule = template.recurrence.context("missing recurrence rule")?;
                let window = DateSpan::new(instance.date, instance.date)?;
                ensure!(
                    item.recurrence.is_none()
                        && item.id == instance.id()
                        && template.project_id == Some(project)
                        && rule.occurrence_dates(window)? == [instance.date],
                    "invalid migrated occurrence {}",
                    item.id
                );
                verified.occurrences += 1;
            }
            let readiness = WorkItemReadiness::derive(
                item.status,
                item.depends_on.iter().map(|id| (*id, items[id].status)),
            );
            ensure!(
                readiness == row.proposed.readiness,
                "readiness changed for {}",
                item.id
            );
            let entries = work_calendar(item, &row.proposed.title);
            ensure!(
                entries == calendar.remove(&item.id).unwrap_or_default(),
                "calendar changed for {}",
                item.id
            );
            verified.calendar_entries += entries.len();
            verified.templates += usize::from(item.recurrence.is_some());
            verified.dependencies += item.depends_on.len();
            verified.workflow_bindings += usize::from(item.workflow_revision.is_some());
            verified.evidence += item.evidence.len();
        }
        let read = |id: Id, path: &Path| -> Result<Header> {
            let source = fs::read_to_string(candidate.join(path.strip_prefix(original)?))?;
            let (_, header, _, body) = document::split(&source)?;
            let (_, _, _, previous) = document::split(self.revisions[&id].source_bytes())?;
            ensure!(body == previous, "changed Markdown for {id}");
            Ok(serde_saphyr::from_str(header)?)
        };
        let active: BTreeSet<_> = self.reminders().map(|doc| doc.data.id).collect();
        for (&id, doc) in &self.reminders {
            let Header::Reminder(reminder) = read(id, &doc.path)? else {
                anyhow::bail!("expected Reminder {id}");
            };
            ensure!(reminder == doc.data, "changed Reminder {id}");
            let enabled = if let Some(target) = reminder.target_id {
                items
                    .get(&target)
                    .context("missing reminder target")?
                    .status
                    .is_active()
            } else {
                true
            };
            ensure!(
                enabled == active.contains(&id),
                "reminder eligibility changed for {id}"
            );
            verified.reminders += 1;
        }
        for (&id, doc) in &self.inbox {
            let Header::Inbox(entry) = read(id, &doc.path)? else {
                anyhow::bail!("expected Inbox entry {id}");
            };
            ensure!(
                entry == doc.data && entry.work_item_id() == doc.data.task_id(),
                "changed Inbox entry {id}"
            );
            verified.inbox_targets += usize::from(items.contains_key(&entry.work_item_id()));
            verified.inbox_entries += 1;
        }
        // Read logical facts through a disposable SQLite copy, without running
        // workflow delivery or rewriting the old Markdown revision digests.
        CompletionJournal::inspect_snapshot(candidate, |entry| {
            let index = verified.completions;
            ensure!(
                !entry.pending && preview.completion_journal.get(index) == Some(&entry),
                "completion history changed"
            );
            let mapped = WorkItemCompleted::from(&entry.record.event);
            ensure!(
                preview.completion_targets.get(index) == Some(&mapped)
                    && items.contains_key(&mapped.work_item_id)
                    && mapped.parent_id.is_some_and(|id| items.contains_key(&id))
                    && mapped
                        .project_id
                        .is_some_and(|id| self.projects.contains_key(&id)),
                "completion target changed"
            );
            verified.completions += 1;
            verified.workflow_eligible_completions += usize::from(entry.trigger_workflows);
            Ok(())
        })?;
        ensure!(
            verified.completions == preview.completion_journal.len(),
            "missing completion facts"
        );
        Ok(verified)
    }
}

fn work_calendar(item: &WorkItem, title: &str) -> Vec<CalendarItem> {
    let mut result = Vec::new();
    if let Some(active) = item.active_period {
        result.push(CalendarEntry::active(item.id, title, active).into());
    }
    if let Some(instance) = item.occurrence {
        result.push(CalendarEntry::task_occurrence(item.id, title, instance.date).into());
    } else if let Some(deadline) = item.deadline {
        result.push(CalendarEntry::deadline(item.id, title, deadline).into());
    }
    for block in &item.time_blocks {
        result
            .push(CalendarEntry::time_block(item.id, title, block.when, block.availability).into());
    }
    result
}
