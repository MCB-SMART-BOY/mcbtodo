//! One locked preflight and one observation per daily edit, including
//! first use. New leaves only reference existing UUIDs, so cannot form cycles.
use super::*;
use crate::{VaultObservation, projection::ProjectionError};
use chrono::NaiveDate;
use mcbtodo_domain::{EditReceipt, time::DateTimeSpan};

pub enum DailyEdit {
    Add {
        title: String,
        task: Option<Id>,
        deps: Vec<Id>,
    },
    Capture(String),
    File {
        id: Id,
        revision: Option<String>,
    },
    Rename {
        id: Id,
        revision: Option<String>,
        title: String,
    },
    Unschedule {
        id: Id,
        revision: Option<String>,
        remove: DateTimeSpan,
    },
    Reopen {
        id: Id,
        revision: Option<String>,
    },
    Undo {
        id: Id,
        revision: Option<String>,
        proof: Option<String>,
        preview: bool,
    },
    Dependency {
        id: Id,
        revision: Option<String>,
        prerequisite: Id,
        add: bool,
    },
    Due {
        id: Id,
        revision: Option<String>,
        date: Option<NaiveDate>,
    },
    Schedule {
        id: Id,
        revision: Option<String>,
        replace: Option<DateTimeSpan>,
        next: DateTimeSpan,
        conflicts: Vec<mcbtodo_domain::CalendarItem>,
        preview: bool,
    },
}
type Changes = Vec<(PersistedDocument, document::Parsed)>;

impl crate::VaultSession {
    pub fn publish_edit(
        &self,
        root: &Path,
        timezone: Tz,
        decide: impl FnOnce(&Vault) -> Result<DailyEdit, WriteError>,
    ) -> Result<(EditReceipt, Result<VaultObservation, ProjectionError>), WriteError> {
        if self.uncached {
            return Err(invalid("edits require a live session"));
        }
        let store = VaultStore::new(root, timezone).with_session(self.clone());
        let (lock, vault) = store.locked_snapshot_with(try_lock)?;
        let mut changes = vec![];
        let decision = decide(&vault)?;
        let mut graph = None;
        let mut receipt = apply(&lock, &vault, decision, &mut changes, &mut graph)?;
        receipt.changed = !changes.is_empty();
        self.committed_with_graph(
            &lock.root,
            changes,
            graph.map(crate::session::PendingGraph::Edit),
        );
        drop(vault);
        Ok((receipt, self.after_plan(&lock.root, timezone)))
    }
}
fn invalid(message: &str) -> WriteError {
    WriteError::InvalidDocument(anyhow!("{message}"))
}
fn receipt(id: Id, title: String, revision: &Revision) -> EditReceipt {
    EditReceipt {
        id,
        title,
        revision: revision.digest(),
        before: None,
        after: None,
        date: None,
        undo: None,
        projection_warning: Some(mcbtodo_domain::ProjectionWarning::Pending),
        changed: false,
        preview: false,
        conflicts: vec![],
    }
}
fn checked<'a>(vault: &'a Vault, id: Id, token: Option<&str>) -> Result<&'a Revision, WriteError> {
    let rev = vault.revision(id).ok_or(WriteError::StaleRevision { id })?;
    if token.is_some_and(|s| !s.eq_ignore_ascii_case(&rev.digest())) {
        return Err(WriteError::StaleRevision { id });
    }
    Ok(rev)
}

fn apply(
    lock: &LockedRoot,
    vault: &Vault,
    edit: DailyEdit,
    changes: &mut Changes,
    graph: &mut Option<mcbtodo_domain::DependencyPlan>,
) -> Result<EditReceipt, WriteError> {
    let (id, token) = match &edit {
        DailyEdit::Capture(title) => {
            let id = Id::new_v4();
            check_new_id(vault, id)?;
            let entry = InboxEntry {
                id,
                filed_work_id: None,
                captured_at: Utc::now(),
                project_id: None,
                tags: vec![],
            };
            let (source, parsed) = document::render("mcbtodo.inbox-entry/v1", &entry, title, "")
                .map_err(WriteError::InvalidDocument)?;
            let doc = publish_in_directory(&lock.root, "inbox", id, source)?;
            let result = receipt(id, title.clone(), &doc.revision);
            changes.push((doc, parsed));
            return Ok(result);
        }
        DailyEdit::Add { title, task, deps } => {
            let (project, parent) = destination(vault, *task)?;
            let work = unit(Id::new_v4(), project, parent, deps.clone());
            let rendered = document::render("mcbtodo.work-unit/v1", &work, title, "")
                .map_err(WriteError::InvalidDocument)?;
            return insert(lock, vault, work, rendered, None, changes);
        }
        DailyEdit::File { id, revision } => {
            return file(lock, vault, *id, revision.as_deref(), changes);
        }
        DailyEdit::Rename { id, revision, .. }
        | DailyEdit::Unschedule { id, revision, .. }
        | DailyEdit::Reopen { id, revision }
        | DailyEdit::Undo { id, revision, .. }
        | DailyEdit::Dependency { id, revision, .. }
        | DailyEdit::Due { id, revision, .. }
        | DailyEdit::Schedule { id, revision, .. } => (*id, revision.as_deref()),
    };
    let doc = vault
        .units
        .get(&id)
        .ok_or(WriteError::WorkUnitNotFound { id })?;
    let rev = checked(vault, id, token)?;
    let guarded = token.is_some();
    let mut result = receipt(id, doc.title.clone(), rev);
    let mut expected = doc.data.clone();
    let reverting = matches!(edit, DailyEdit::Undo { .. });
    let history = &lock.session.as_ref().expect("live edit session").undo;
    let closed = matches!(
        expected.status,
        WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
    );
    let mut exact = None;
    let (source, parsed) = match edit {
        DailyEdit::Undo { preview, proof, .. } => {
            let (text, prior) = history.read(&lock.root, id, rev)?;
            let document::Metadata::Unit(old) = &prior.1 else {
                return Err(invalid("Not a work item"));
            };
            if old.status == WorkUnitStatus::Completed && !closed && vault.graph.blocked(id) {
                return Err(WriteError::Blocked { id });
            }
            let hash = hex::encode(Sha256::digest(text.as_bytes()));
            if proof.is_some_and(|p| !p.eq_ignore_ascii_case(&hash)) {
                return Err(WriteError::StaleRevision { id });
            }
            result.preview = preview;
            result.undo = Some(Box::new(mcbtodo_domain::UndoChange {
                proof: hash,
                change: undo::describe(vault, id, old, &prior.0)?,
            }));
            expected = old.clone();
            result.title = prior.0.clone();
            Ok((text, prior))
        }
        DailyEdit::Rename { title, .. } => {
            if doc.title == title {
                return Ok(result);
            }
            result.title = title;
            document::rename_unit(rev.source_bytes(), &result.title)
        }
        DailyEdit::Reopen { .. } => {
            if !closed {
                return Err(invalid("Only completed or cancelled work can be reopened"));
            }
            expected.status = WorkUnitStatus::Todo;
            document::reopen(rev.source_bytes())
        }
        DailyEdit::Dependency {
            prerequisite, add, ..
        } => {
            if closed {
                return Err(invalid("Reopen work before changing its prerequisites"));
            }
            if id == prerequisite {
                return Err(invalid("Work cannot depend on itself"));
            }
            if vault
                .graph
                .prerequisites(id)
                .expect("known work")
                .contains(&prerequisite)
                == add
            {
                return Ok(result);
            }
            exact = Some((prerequisite, add));
            if add {
                expected.depends_on.push(prerequisite);
            } else {
                expected.depends_on.retain(|other| *other != prerequisite);
            }
            document::edit_plan(rev.source_bytes(), None, Some(&expected.depends_on), None)
        }
        DailyEdit::Unschedule { remove, .. } => {
            if closed {
                return Err(invalid("Reopen work before removing a time block"));
            }
            if !guarded {
                return Err(invalid("Removing a block requires its observed revision"));
            }
            let index = block_index(id, &expected.time_blocks, remove)?;
            expected.time_blocks.remove(index);
            result.before = Some(remove);
            document::remove_block(rev.source_bytes(), index)
        }
        DailyEdit::Due { date, .. } => {
            result.date = date;
            expected.deadline = date.map(|value| Deadline::Date { value });
            if expected.deadline == doc.data.deadline {
                return Ok(result);
            }
            document::edit_plan(rev.source_bytes(), Some(expected.deadline), None, None)
        }
        DailyEdit::Schedule {
            replace,
            next,
            preview,
            conflicts,
            ..
        } => {
            result.before = replace;
            result.after = Some(next);
            result.preview = preview;
            result.conflicts = conflicts;
            let blocks = &mut expected.time_blocks;
            let index = if let Some(old) = replace {
                if !guarded {
                    return Err(invalid("Moving a block requires its observed revision"));
                }
                let i = block_index(id, blocks, old)?;
                if old == next {
                    return Ok(result);
                }
                Some(i)
            } else {
                None
            };
            if blocks
                .iter()
                .any(|b| b.when.start() == next.start() && b.when.end() == next.end())
            {
                return Err(invalid("This work already has a block at that time"));
            }
            if let Some(i) = index {
                blocks[i].when = next;
                document::move_block(rev.source_bytes(), i, next)
            } else {
                let block = TimeBlock {
                    when: next,
                    availability: Default::default(),
                };
                blocks.push(block.clone());
                document::append_time_block(rev.source_bytes(), &doc.data, &block)
            }
        }
        _ => unreachable!(),
    }
    .map_err(WriteError::InvalidDocument)?;
    if !matches!(&parsed.1,document::Metadata::Unit(unit) if *unit==expected)
        || result.title != parsed.0
    {
        return Err(invalid("Edit would change unrelated work data"));
    }
    if exact.is_some() || (reverting && expected.depends_on != doc.data.depends_on) {
        let start = Instant::now();
        let plan = match exact {
            Some((prerequisite, add)) => vault.graph.plan_dependency(id, prerequisite, add),
            None => vault
                .graph
                .plan_dependencies([(id, expected.depends_on.as_slice())]),
        }
        .map_err(|e| WriteError::InvalidDocument(e.into()))?;
        if !result.preview
            && let Some(session) = &lock.session
        {
            session.record_topology(&plan, start.elapsed().as_nanos() as u64);
        }
        let start = Instant::now();
        let reads = if lock.owns_dependencies(vault) {
            for &(dep, _) in plan.added() {
                check_on_disk(&vault.units[&dep].path, dep, &vault.revisions[&dep])?;
            }
            plan.added().len()
        } else {
            check_sources(vault, &expected.depends_on)?;
            expected.depends_on.len()
        };
        if let Some(session) = &lock.session {
            session.record_prerequisite_guards(reads, start.elapsed().as_nanos() as u64);
        }
        *graph = Some(plan);
    }
    if !result.preview {
        let next = Revision::from_source(source);
        if !reverting {
            history.save(&lock.root, id, rev, &next)?;
        }
        let updated = lock.replace_recorded(doc.path.clone(), id, rev, next)?;
        if reverting {
            history.consume(&lock.root, id);
        }
        result.revision = updated.revision.digest();
        changes.push((updated, parsed));
    }
    if reverting && result.preview {
        result.title = doc.title.clone()
    }
    Ok(result)
}

pub(super) fn block_index(
    id: Id,
    blocks: &[TimeBlock],
    old: DateTimeSpan,
) -> Result<usize, WriteError> {
    let mut matches = blocks.iter().enumerate().filter(|(_, b)| b.when == old);
    let Some((i, _)) = matches.next() else {
        return Err(WriteError::StaleRevision { id });
    };
    if matches.next().is_some() {
        return Err(invalid("Multiple blocks match this interval"));
    }
    Ok(i)
}

fn daily_task(project: Id) -> Id {
    Id::new_v5(&project, b"mcbtodo.daily")
}
fn destination(vault: &Vault, task: Option<Id>) -> Result<(Id, Id), WriteError> {
    if let Some(id) = task {
        let task = &vault
            .tasks
            .get(&id)
            .ok_or(WriteError::TaskNotFound { id })?
            .data;
        return Ok((task.project_id, id));
    }
    // The task UUID binds the default to a project even after title/path edits.
    let mut defaults = vault.projects.keys().filter_map(|&p| {
        let id = daily_task(p);
        vault
            .tasks
            .get(&id)
            .filter(|t| t.data.project_id == p)
            .map(|_| (p, id))
    });
    if let Some(pair) = defaults.next() {
        if defaults.next().is_some() {
            return Err(invalid("Multiple daily tasks. Select a parent with --to"));
        }
        return Ok(pair);
    }
    let project = Id::new_v4();
    Ok((project, daily_task(project)))
}
fn unit(id: Id, project_id: Id, parent_task_id: Id, depends_on: Vec<Id>) -> WorkUnit {
    WorkUnit {
        id,
        project_id,
        parent_task_id,
        depends_on,
        status: Default::default(),
        priority: Default::default(),
        estimated_minutes: None,
        deadline: None,
        time_blocks: vec![],
        workflow_revision: None,
        evidence: vec![],
        tags: vec![],
    }
}
pub(crate) fn inbox_unit(
    entry: &InboxEntry,
    source: &str,
    project: Id,
) -> Result<(WorkUnit, document::Rendered)> {
    let (title, body) = document::inbox_task_content(source)?;
    let mut work = unit(entry.work_item_id(), project, daily_task(project), vec![]);
    work.tags.clone_from(&entry.tags);
    let rendered = document::render("mcbtodo.work-unit/v1", &work, &title, &body)?;
    Ok((work, rendered))
}
fn file(
    lock: &LockedRoot,
    vault: &Vault,
    id: Id,
    token: Option<&str>,
    changes: &mut Changes,
) -> Result<EditReceipt, WriteError> {
    let entry = vault
        .inbox
        .get(&id)
        .ok_or(WriteError::InboxEntryNotFound { id })?;
    let rev = checked(vault, id, token)?;
    let work_id = entry.data.work_item_id();
    let prior = vault.units.get(&work_id);
    if let Some(project) = entry.data.project_id {
        let item = prior
            .filter(|d| entry.data.filed_work_id == Some(work_id) && d.data.project_id == project)
            .ok_or_else(|| invalid("Inbox entry has already been filed elsewhere"))?;
        return Ok(receipt(
            work_id,
            item.title.clone(),
            &vault.revisions[&work_id],
        ));
    }
    let project = destination(vault, None)?.0;
    let (work, rendered) = inbox_unit(&entry.data, rev.source_bytes(), project)
        .map_err(WriteError::InvalidDocument)?;
    let (source, parsed) = document::set_inbox_project(rev.source_bytes(), project, Some(work_id))
        .map_err(WriteError::InvalidDocument)?;
    let result = if let Some(item) = prior {
        let existing = &vault.revisions[&work_id];
        if existing.source_bytes() != rendered.0 {
            return Err(invalid(
                "The destination already exists with different contents. Inspect both documents before filing",
            ));
        }
        check_on_disk(&item.path, work_id, existing)?;
        receipt(work_id, item.title.clone(), existing)
    } else {
        insert(lock, vault, work, rendered, Some(id), changes)?
    };
    // Only mark the capture filed after its executable document is durable.
    // A retry must prove exact ownership of any interrupted publication.
    let updated =
        replace(entry.path.clone(), id, rev, Revision::from_source(source)).map_err(|e| {
            WriteError::FilingUncertain {
                entry: id,
                work: result.id,
                source: e.into(),
            }
        })?;
    changes.push((updated, parsed));
    Ok(result)
}

fn insert(
    lock: &LockedRoot,
    vault: &Vault,
    work: WorkUnit,
    (source, parsed): document::Rendered,
    entry: Option<Id>,
    changes: &mut Changes,
) -> Result<EditReceipt, WriteError> {
    let id = work.id;
    let project = work.project_id;
    let parent = work.parent_task_id;
    check_new_id(vault, id)?;
    let unique = check_new_prerequisites(vault, &work)?;
    let verify = || {
        for &target in unique.iter().chain(entry.iter()) {
            check_on_disk(
                vault.source(target).unwrap(),
                target,
                &vault.revisions[&target],
            )?;
        }
        Ok(())
    };
    let doc = if let Some(existing) = vault.projects.get(&project) {
        let task = vault
            .tasks
            .get(&parent)
            .filter(|t| t.data.project_id == project)
            .ok_or(WriteError::TaskNotFound { id: parent })?;
        publish_child(&existing.path, "units", id, source, || {
            check_on_disk(&existing.path, project, &vault.revisions[&project])?;
            check_on_disk(&task.path, parent, &vault.revisions[&parent])?;
            verify()
        })?
    } else {
        check_new_id(vault, project)?;
        check_new_id(vault, parent)?;
        let data = Project {
            id: project,
            status: Default::default(),
            active_period: None,
            deadline: None,
            tags: vec![],
        };
        let (project_src, project_data) = document::render("mcbtodo.project/v1", &data, "个人", "")
            .map_err(WriteError::InvalidDocument)?;
        let (task_src, task_data) =
            document::render("mcbtodo.task/v1", &Task::new(parent, project), "日常", "")
                .map_err(WriteError::InvalidDocument)?;
        let slug = format!("daily-{project}");
        let dir = lock.root.join("projects").join(&slug);
        let mut child = None;
        let published = publish_project(&lock.root, &slug, project, project_src, |stage| {
            let mut task = publish_in_directory(stage, "tasks", parent, task_src)?;
            let mut item = publish_in_directory(stage, "units", id, source)?;
            task.path = dir.join("tasks").join(format!("{parent}.md"));
            item.path = dir.join("units").join(format!("{id}.md"));
            changes.push((task, task_data));
            child = Some(item);
            verify()
        })?;
        changes.push((published, project_data));
        child.expect("project staged with first work unit")
    };
    let result = receipt(id, parsed.0.clone(), &doc.revision);
    changes.push((doc, parsed));
    Ok(result)
}
