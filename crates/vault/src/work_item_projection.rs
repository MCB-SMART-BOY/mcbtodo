//! One borrowed view of the three active Markdown document kinds.
//! Conversion of documents belongs to the explicit migration operations.
use super::{
    Document, Id, OutlineRow, Priority, Project, Vault, WorkItemOutline, WorkItemQueryRow,
    WorkItemReadiness, WorkItemSource, WorkItemStatus,
};
use mcbtodo_domain::{
    EvidenceRef, TimeBlock, WorkItemFieldAvailability, WorkItemFieldCapabilities,
    WorkItemFieldCapability, WorkItemFieldWriteSupport, WorkflowRevisionHash,
    time::{DateTimeSpan, Deadline, Span},
};
use std::{collections::BTreeMap, path::Path};

struct Item<'a> {
    title: &'a str,
    path: &'a Path,
    source: WorkItemSource,
    parent_id: Option<Id>,
    status: WorkItemStatus,
    priority: Priority,
    tags: &'a [String],
    estimate: Option<u32>,
    plan: Option<DateTimeSpan>,
    deadline: Option<Deadline>,
    active: Option<Span>,
    blocks: &'a [TimeBlock],
    dependencies: &'a [Id],
    workflow: Option<&'a WorkflowRevisionHash>,
    evidence: &'a [EvidenceRef],
}

impl Vault {
    fn item(&self, id: Id) -> Option<Item<'_>> {
        if let Some(doc) = self.work_items.get(&id) {
            let data = &doc.data;
            return Some(Item {
                title: &doc.title,
                path: &doc.path,
                source: WorkItemSource::Native,
                parent_id: data.parent_id,
                status: data.status,
                priority: data.priority,
                tags: &data.tags,
                estimate: data.estimated_minutes.map(u32::from),
                plan: data.planned_time,
                deadline: data.deadline,
                active: data.active_period,
                blocks: &data.time_blocks,
                dependencies: &data.depends_on,
                workflow: data.workflow_revision.as_ref(),
                evidence: &data.evidence,
            });
        }
        if let Some(doc) = self.tasks.get(&id) {
            let data = &doc.data;
            return Some(Item {
                title: &doc.title,
                path: &doc.path,
                source: WorkItemSource::LegacyTask,
                parent_id: None,
                status: data.status,
                priority: data.priority,
                tags: &data.tags,
                estimate: None,
                plan: None,
                deadline: data.deadline,
                active: data.active_period,
                blocks: &[],
                dependencies: &[],
                workflow: None,
                evidence: &[],
            });
        }
        let doc = self.units.get(&id)?;
        let data = &doc.data;
        Some(Item {
            title: &doc.title,
            path: &doc.path,
            source: WorkItemSource::LegacyWorkUnit,
            parent_id: Some(data.parent_task_id),
            status: data.status.into(),
            priority: data.priority,
            tags: &data.tags,
            estimate: data.estimated_minutes,
            plan: None,
            deadline: data.deadline,
            active: None,
            blocks: &data.time_blocks,
            dependencies: &data.depends_on,
            workflow: data.workflow_revision.as_ref(),
            evidence: &data.evidence,
        })
    }

    /// Compact outline and detailed inspection share identity, ordering and readiness.
    pub fn outline_entry(&self, id: Id) -> Option<OutlineRow<'_>> {
        self.outline_work_item_row(id)
            .or_else(|| self.projects.get(&id).map(project_row))
    }

    pub fn outline(&self) -> Vec<OutlineRow<'_>> {
        self.outline_rows(false)
    }

    pub fn work_item_rows(&self) -> impl Iterator<Item = OutlineRow<'_>> {
        self.outline_rows(true)
            .into_iter()
            .filter(|row| row.work_item.is_some())
    }

    fn outline_rows(&self, detailed: bool) -> Vec<OutlineRow<'_>> {
        let mut children = BTreeMap::<Option<Id>, Vec<_>>::new();
        for &id in self.work_item_locations.keys() {
            let row = self.item_row(id, detailed).expect("validated WorkItem");
            let parent_id = row.work_item.as_ref().expect("WorkItem metadata").parent_id;
            children
                .entry(parent_id.or(row.project_id))
                .or_default()
                .push(row);
        }
        let mut rows = Vec::new();
        for project in self.projects.values() {
            rows.push(project_row(project));
            append_work_item_tree(&mut rows, &mut children, Some(project.data.id));
        }
        append_work_item_tree(&mut rows, &mut children, None);
        rows
    }

    pub(super) fn outline_work_item_row(&self, id: Id) -> Option<OutlineRow<'_>> {
        self.item_row(id, false)
    }

    pub fn work_item_row(&self, id: Id) -> Option<OutlineRow<'_>> {
        self.item_row(id, true)
    }

    fn item_row(&self, id: Id, detailed: bool) -> Option<OutlineRow<'_>> {
        let location = self.work_item_locations.get(&id)?;
        let item = self.item(id)?;
        let readiness = self.readiness_for(item.status, item.dependencies);
        let (blocked, task_id) = match item.source {
            WorkItemSource::Native => {
                (matches!(readiness, WorkItemReadiness::Blocked { .. }), None)
            }
            WorkItemSource::LegacyTask => (false, Some(id)),
            WorkItemSource::LegacyWorkUnit => (self.graph.blocked(id), item.parent_id),
        };
        // Compact IPC excludes unbounded lists and the per-field inspection report.
        let mut outline = WorkItemOutline {
            source: item.source,
            parent_id: item.parent_id,
            status: item.status,
            readiness,
            estimated_minutes: if detailed || item.source == WorkItemSource::Native {
                item.estimate
            } else {
                None
            },
            planned_time: item.plan,
            active_period: None,
            deadline: None,
            time_blocks: Vec::new(),
            depends_on: Vec::new(),
            workflow_revision: None,
            evidence: Vec::new(),
            field_capabilities: None,
        };
        if detailed {
            outline.active_period = item.active;
            outline.deadline = item.deadline;
            outline.time_blocks = item.blocks.to_vec();
            outline.depends_on = item.dependencies.to_vec();
            outline.workflow_revision = item.workflow.cloned();
            outline.evidence = item.evidence.to_vec();
            outline.field_capabilities = Some(item.capabilities());
        }
        Some(OutlineRow {
            id,
            depth: location.depth,
            title: item.title,
            path: item.path,
            blocked,
            project_id: location.project_id,
            task_id,
            work_item: Some(outline),
        })
    }

    /// Bounded queries never materialize the outline, document bodies or evidence lists.
    pub fn work_item_query_rows(&self) -> impl Iterator<Item = WorkItemQueryRow<'_>> {
        self.work_item_locations.iter().map(|(&id, location)| {
            let item = self.item(id).expect("validated WorkItem");
            WorkItemQueryRow {
                id,
                title: item.title,
                revision: &self.revisions[&id],
                project_id: location.project_id,
                parent_id: item.parent_id,
                source: item.source,
                status: item.status,
                readiness: self.readiness_for(item.status, item.dependencies),
                priority: item.priority,
                tags: item.tags,
                estimated_minutes: item.estimate,
                planned_start: item.plan.map(|span| span.start()),
                planned_end: item.plan.map(|span| span.end()),
                deadline: item.deadline,
            }
        })
    }
}

impl Item<'_> {
    fn capabilities(&self) -> WorkItemFieldCapabilities {
        use WorkItemFieldAvailability::{Default, NoCorrespondingField, Present};
        use WorkItemFieldWriteSupport::{Supported, Unsupported};
        use WorkItemSource::{LegacyTask, LegacyWorkUnit, Native};
        let absent = WorkItemFieldCapability {
            availability: NoCorrespondingField,
            native_command_write: Unsupported,
        };
        let field = |present, native_command_write| WorkItemFieldCapability {
            availability: if present { Present } else { Default },
            native_command_write,
        };
        let shared = |present, write| match self.source {
            Native => field(present, write),
            LegacyWorkUnit => field(present, Unsupported),
            LegacyTask => absent,
        };
        WorkItemFieldCapabilities {
            estimated_minutes: shared(self.estimate.is_some(), Supported),
            planned_time: if self.source == Native {
                field(self.plan.is_some(), Supported)
            } else {
                absent
            },
            active_period: if self.source == LegacyWorkUnit {
                absent
            } else {
                field(self.active.is_some(), Unsupported)
            },
            deadline: field(self.deadline.is_some(), Unsupported),
            time_blocks: shared(!self.blocks.is_empty(), Unsupported),
            depends_on: shared(!self.dependencies.is_empty(), Supported),
            workflow_revision: shared(self.workflow.is_some(), Unsupported),
            evidence: shared(!self.evidence.is_empty(), Unsupported),
        }
    }
}

fn project_row(project: &Document<Project>) -> OutlineRow<'_> {
    OutlineRow {
        id: project.data.id,
        depth: 0,
        title: &project.title,
        path: &project.path,
        blocked: false,
        project_id: Some(project.data.id),
        task_id: None,
        work_item: None,
    }
}

fn append_work_item_tree<'a>(
    rows: &mut Vec<OutlineRow<'a>>,
    children: &mut BTreeMap<Option<Id>, Vec<OutlineRow<'a>>>,
    parent: Option<Id>,
) {
    let mut stack = children.remove(&parent).unwrap_or_default();
    stack.reverse();
    while let Some(row) = stack.pop() {
        stack.extend(children.remove(&Some(row.id)).into_iter().flatten().rev());
        rows.push(row);
    }
}
