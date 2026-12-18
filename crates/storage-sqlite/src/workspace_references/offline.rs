use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, WorkUnit};
use mcbtodo_workflow::{
    NodeStatus, RevisionStore, Scalar, StepTrace,
    schedule::{ScheduleSummary, Trigger},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::{CompletionSnapshotEntry, WorkspaceAudit};
use crate::workspace_snapshot::SnapshotKind;

/// Match stable v1 identities before the offline switch. Each Task pair is
/// (task_id, project_id). A missing store means that check is unverified.
pub fn audit<'a>(
    directory: &Path,
    units: impl IntoIterator<Item = &'a WorkUnit>,
    tasks: impl IntoIterator<Item = (Id, Id)>,
    reminders: impl IntoIterator<Item = Id>,
    events: &[CompletionSnapshotEntry],
) -> Result<WorkspaceAudit> {
    ensure!(
        fs::symlink_metadata(directory)?.is_dir(),
        "expected a real state directory"
    );
    let mut report = WorkspaceAudit::default();
    let units: BTreeMap<_, _> = units.into_iter().map(|u| (u.id, u)).collect();
    let tasks: BTreeMap<_, _> = tasks.into_iter().collect();
    let reminders: BTreeSet<_> = reminders.into_iter().collect();

    if let Some(db) = database(directory, "focus.sqlite3", SnapshotKind::Focus)? {
        let mut sessions =
            db.prepare("SELECT id, work_unit_id, state FROM focus_sessions ORDER BY id")?;
        let mut rows = sessions.query([])?;
        while let Some(row) = rows.next()? {
            report.focus_sessions += 1;
            report.active_timers += usize::from(row.get_ref(2)?.as_str()? != "stopped");
            if let Some(id) = row.get_ref(1)?.as_str_or_null()?
                && !units.contains_key(&id.parse()?)
            {
                report.blockers.push(format!(
                    "focus session {} refers to missing WorkUnit {id}",
                    row.get_ref(0)?.as_str()?
                ));
            }
        }
    } else {
        report.unverified.push("focus.sqlite3".into());
    }

    let db = database(directory, "workflow.sqlite3", SnapshotKind::Workflow)?;
    if let Some(db) = db.as_ref() {
        let mut notices = db.prepare(
            "SELECT id, reminder_id, target_id FROM reminder_notifications ORDER BY sequence",
        )?;
        let mut rows = notices.query([])?;
        while let Some(row) = rows.next()? {
            report.reminders += 1;
            let reminder = row.get_ref(1)?.as_str()?.parse()?;
            let target: Option<Id> = row
                .get_ref(2)?
                .as_str_or_null()?
                .map(str::parse)
                .transpose()?;
            // Targets are historical. The reminder can have been retargeted since delivery.
            if !reminders.contains(&reminder)
                || target.is_some_and(|id| !units.contains_key(&id) && !tasks.contains_key(&id))
            {
                report.blockers.push(format!(
                    "unresolved reminder or target for notification {}",
                    row.get_ref(0)?.as_str()?
                ));
            }
        }
        report.check_deliveries(db, &units, events)?;
        report.check_evidence(db, &units, events)?;
    } else {
        report.unverified.push("workflow.sqlite3".into());
    }
    report.check_publications(directory, db.as_ref(), &units, &tasks)?;
    Ok(report)
}

fn database(directory: &Path, name: &str, kind: SnapshotKind) -> Result<Option<Connection>> {
    for suffix in ["-journal", "-wal", "-shm"] {
        ensure!(
            absent(&directory.join(format!("{name}{suffix}")))?,
            "unexpected {name}{suffix} in offline state"
        );
    }
    let path = directory.join(name);
    if absent(&path)? {
        return Ok(None);
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "expected regular snapshot {name}"
    );
    Ok(Some(kind.open_validated(&path)?))
}

fn absent(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        result => result.map(|_| false).map_err(Into::into),
    }
}

impl WorkspaceAudit {
    fn check_deliveries(
        &mut self,
        db: &Connection,
        units: &BTreeMap<Id, &WorkUnit>,
        events: &[CompletionSnapshotEntry],
    ) -> Result<()> {
        let committed: BTreeMap<_, _> = events
            .iter()
            .filter(|e| !e.pending)
            .map(|e| (e.record.event.event_id, e))
            .collect();
        let mut sequences: BTreeSet<_> = committed.values().map(|e| e.record.sequence).collect();
        sequences.insert(0);
        let mut targets = BTreeMap::new();
        let mut schedules = db.prepare(
            "SELECT s.summary, r.work_unit_id, r.revision, r.cursor
             FROM workflow_schedules s LEFT JOIN workflow_completion_rules r ON r.schedule_id=s.id ORDER BY s.id"
        )?;
        let mut rows = schedules.query([])?;
        while let Some(row) = rows.next()? {
            let summary: ScheduleSummary = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            let id = summary.id;
            let cursor: Option<i64> = row.get(3)?;
            let Trigger::WorkUnitCompleted { work_unit_id } = summary.trigger else {
                if cursor.is_some() {
                    self.blockers
                        .push(format!("unexpected completion rule for {id}"));
                }
                continue;
            };
            if let Some(cursor) = cursor {
                self.completion_cursors.insert(id, cursor);
            }
            if !units.contains_key(&work_unit_id)
                || cursor.is_some() != summary.enabled
                || cursor.is_some_and(|c| !sequences.contains(&c))
                || (cursor.is_some()
                    && (row.get_ref(1)?.as_str()? != work_unit_id.to_string()
                        || row.get_ref(2)?.as_str()? != summary.revision))
            {
                self.blockers.push(format!(
                    "inconsistent completion rule, target or cursor for {id}"
                ));
            }
            // Disabling a schedule removes its rule but preserves past receipts.
            targets.insert(id, (work_unit_id, summary.revision, cursor));
        }
        let mut receipts = db.prepare(
            "SELECT d.schedule_id, d.event_id, r.schedule_id, r.revision
             FROM workflow_completion_receipts d JOIN workflow_runs r ON r.id=d.run_id
             ORDER BY d.schedule_id, d.event_id",
        )?;
        let mut rows = receipts.query([])?;
        while let Some(row) = rows.next()? {
            self.receipts += 1;
            let schedule: Id = row.get_ref(0)?.as_str()?.parse()?;
            let event: Id = row.get_ref(1)?.as_str()?.parse()?;
            let run_schedule = row.get_ref(2)?.as_str_or_null()?;
            let revision = row.get_ref(3)?.as_str()?;
            let valid = targets
                .get(&schedule)
                .zip(committed.get(&event))
                .is_some_and(|((unit, hash, cursor), entry)| {
                    entry.trigger_workflows
                        && entry.record.event.work_unit_id == *unit
                        && cursor.is_none_or(|c| c >= entry.record.sequence)
                        && run_schedule == Some(schedule.to_string().as_str())
                        && revision == hash
                });
            if !valid {
                self.blockers.push(format!(
                    "unresolved completion receipt for schedule {schedule} and event {event}"
                ));
            }
        }
        // A lost receipt also invalidates the mapping in the other direction.
        // A registration cutoff by itself cannot tell whether any event ran.
        let mut orphaned = db.prepare(
            "SELECT r.id, r.schedule_id FROM workflow_runs r
             LEFT JOIN workflow_completion_receipts d ON d.run_id=r.id
             WHERE r.schedule_id IS NOT NULL AND d.run_id IS NULL ORDER BY r.id",
        )?;
        let mut rows = orphaned.query([])?;
        while let Some(row) = rows.next()? {
            let id: Id = row.get_ref(1)?.as_str()?.parse()?;
            if targets.contains_key(&id) {
                self.blockers.push(format!(
                    "missing completion receipt for run {}",
                    row.get_ref(0)?.as_str()?
                ));
            }
        }
        Ok(())
    }

    fn check_evidence(
        &mut self,
        db: &Connection,
        units: &BTreeMap<Id, &WorkUnit>,
        events: &[CompletionSnapshotEntry],
    ) -> Result<()> {
        let mut steps = db.prepare(
            "SELECT r.revision, s.trace FROM workflow_steps s JOIN workflow_runs r ON s.run_id=r.id
             WHERE s.run_id=?1 AND s.position=?2",
        )?;
        // A historical event records evidence at completion, before any subsequent rebind.
        let current = units
            .values()
            .map(|unit| (unit.workflow_revision.as_ref(), &unit.evidence));
        let historical = events
            .iter()
            .map(|event| (None, &event.record.event.evidence));
        for (binding, references) in current.chain(historical) {
            for evidence in references {
                self.evidence += 1;
                let mut rows = steps.query((evidence.run_id.to_string(), evidence.step_index))?;
                if let Some(row) = rows.next()? {
                    let hash = row.get_ref(0)?.as_str()?;
                    let step: StepTrace = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
                    if step.status == NodeStatus::Succeeded
                        && binding.is_none_or(|b| b.as_str() == hash)
                    {
                        continue;
                    }
                }
                self.blockers.push(format!(
                    "missing, unsuccessful or differently bound evidence {}:{}",
                    evidence.run_id, evidence.step_index
                ));
            }
        }
        Ok(())
    }

    fn check_publications(
        &mut self,
        directory: &Path,
        db: Option<&Connection>,
        units: &BTreeMap<Id, &WorkUnit>,
        tasks: &BTreeMap<Id, Id>,
    ) -> Result<()> {
        let workflows = directory.join("workflows");
        if !absent(&workflows)? {
            ensure!(
                fs::symlink_metadata(&workflows)?.is_dir(),
                "invalid workflows directory"
            );
        }
        let revisions = if absent(&workflows.join("revisions"))? {
            self.unverified.push("workflows/revisions".into());
            None
        } else {
            ensure!(
                fs::symlink_metadata(workflows.join("revisions"))?.is_dir(),
                "invalid revisions directory"
            );
            Some(RevisionStore::new(directory))
        };
        // Group run IDs once. Repeated scans per publication would cost
        // O(revisions × runs) and may sort entire artifact blobs.
        let mut runs: BTreeMap<String, Vec<String>> = units
            .values()
            .filter_map(|unit| {
                unit.workflow_revision
                    .as_ref()
                    .map(|h| (h.to_string(), Vec::new()))
            })
            .collect();
        if let Some(db) = db {
            let mut query = db.prepare("SELECT revision,id FROM workflow_runs ORDER BY id")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                runs.entry(row.get(0)?).or_default().push(row.get(1)?);
            }
            let mut query = db.prepare(
                "SELECT revision FROM script_authorizations
                UNION SELECT json_extract(summary, '$.revision') FROM workflow_schedules
                UNION SELECT json_extract(summary, '$.trigger.upstream_revision')
                      FROM workflow_schedules WHERE json_extract(summary, '$.trigger.kind')='dependency'",
            )?;
            for revision in query.query_map([], |row| row.get(0))? {
                runs.entry(revision?).or_default();
            }
        }
        for (hash, run_ids) in runs {
            let revision = match revisions
                .as_ref()
                .map(|store| store.load(&hash))
                .transpose()
            {
                Ok(value) => value,
                Err(e) => {
                    self.blockers
                        .push(format!("invalid or missing revision {hash}: {e}"));
                    None
                }
            };
            let plan = revision.as_ref().map(|r| r.plan());
            self.publications += usize::from(plan.is_some());
            let Some(db) = db else { continue };
            let mut grants = db.prepare_cached(
                "SELECT node FROM script_authorizations WHERE revision=?1 ORDER BY node",
            )?;
            let mut rows = grants.query([&hash])?;
            while let Some(row) = rows.next()? {
                let Some(plan) = plan else {
                    self.mark_unverified("script_authorizations.nodes");
                    break;
                };
                let node = row.get_ref(0)?.as_str()?;
                self.script_authorizations += 1;
                if !plan.is_script(node) {
                    self.blockers
                        .push(format!("authorization for unknown script {hash}/{node}"));
                }
            }
            for id in run_ids {
                self.check_steps(db, &id, plan, tasks)?;
            }
        }
        Ok(())
    }

    fn mark_unverified(&mut self, check: &str) {
        if !self.unverified.iter().any(|name| name == check) {
            self.unverified.push(check.into());
        }
    }

    fn check_steps(
        &mut self,
        db: &Connection,
        run: &str,
        plan: Option<&mcbtodo_workflow::ExecutionPlan>,
        tasks: &BTreeMap<Id, Id>,
    ) -> Result<()> {
        let mut steps = db.prepare_cached(
            "SELECT s.trace,s.artifact_hash,s.artifact_type,a.data,s.position
             FROM workflow_steps s LEFT JOIN workflow_artifacts a ON a.sha256=s.artifact_hash
             WHERE s.run_id=?1 ORDER BY s.position",
        )?;
        let mut rows = steps.query([run])?;
        let mut expected_position = 0;
        while let Some(row) = rows.next()? {
            let step: StepTrace = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            let index = row.get::<_, u32>(4)? as usize;
            if index != expected_position
                || plan.is_some_and(|p| p.node_order().get(index) != Some(&step.node))
            {
                self.blockers
                    .push(format!("inconsistent step {index} for run {run}"));
            }
            expected_position += 1;
            // A workflow definition is optional in a partial backup. Never
            // infer a task.create action from opaque artifact bytes alone.
            if plan.is_none() {
                self.mark_unverified("workflow_steps.plan_and_task_create_references");
            }
            if let Some(expected) = row.get_ref(1)?.as_str_or_null()? {
                let bytes = row.get_ref(3)?.as_blob()?;
                if hex::encode(Sha256::digest(bytes)) != expected {
                    self.blockers
                        .push(format!("artifact digest mismatch {expected}"));
                    continue;
                }
            }
            if step.status == NodeStatus::Succeeded
                && plan.is_some_and(|p| p.is_task_create(&step.node))
            {
                #[derive(serde::Deserialize)]
                struct Created {
                    task_id: Id,
                    project_id: Id,
                }
                let artifact: Created = serde_json::from_slice(row.get_ref(3)?.as_blob()?)
                    .context("invalid task.create artifact")?;
                self.task_artifacts += 1;
                let input = match step.inputs.get("project_id") {
                    Some(Scalar::String(id)) => id.parse::<Id>().ok(),
                    _ => None,
                };
                if row.get_ref(2)?.as_str()? != "application/json"
                    || input != Some(artifact.project_id)
                    || tasks.get(&artifact.task_id) != Some(&artifact.project_id)
                {
                    self.blockers.push(format!(
                        "unresolved task.create artifact for {}",
                        artifact.task_id
                    ));
                }
            }
        }
        Ok(())
    }
}
