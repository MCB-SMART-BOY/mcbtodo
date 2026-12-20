use std::{
    io::{self, BufRead, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use chrono::{DateTime, FixedOffset, NaiveDate};
use clap::{Args, Subcommand, ValueEnum};
use mcbtodo_domain::{
    Availability, DependencyOperation, EvidenceRef, Id, InboxEntry, Priority, Project, Task,
    WorkItem, WorkItemDependencyEdit, WorkItemPatch, WorkItemPlacement, WorkItemPlanningEdit,
    WorkItemSource, WorkItemStatus, WorkUnit, WorkflowRevisionHash,
    recurrence::{CalendarRecurrence, ReminderSchedule},
    time::{DateSpan, Deadline, Span},
};
use mcbtodo_local::markdown_local::{
    CompletionEntry, LocalMarkdown, Revision, Vault, document_revision_in_snapshot, project_inbox,
    work_item_batch::{MAX_CHANGE_BYTES, MAX_TARGETS, Preview, Selection},
    work_query::QueryResult,
};
use mcbtodo_platform::WorkspacePaths;

use crate::{daemon_client, parse_day};

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Classify the entire Vault and validate all supported documents.
    Coverage {
        #[arg(long)]
        json: bool,
    },
    /// Apply a JSON array of revision-checked planning edits from standard input.
    ApplyPlan,
    /// Finish an interrupted planning or multi-item completion decision.
    RecoverPlan,
    /// Capture an unclassified item in the Inbox.
    CaptureInbox {
        #[command(flatten)]
        document: NewDocument,
    },
    /// Print Inbox entries as JSON Lines.
    ListInbox,
    /// Capture a WorkItem independently, under a Project, or under an existing item.
    CreateWorkItem {
        #[command(flatten)]
        document: NewDocument,
        #[arg(long, value_enum, default_value = "normal")]
        priority: PriorityArg,
        #[arg(long, conflicts_with = "parent")]
        project: Option<Id>,
        #[arg(long)]
        parent: Option<Id>,
    },
    /// Print native WorkItems as JSON Lines.
    ListWorkItems {
        /// Include v1 Task and WorkUnit documents in the same projection.
        #[arg(long)]
        all_schemas: bool,
        /// Find exactly one WorkItem by UUID, across all schemas.
        #[arg(long)]
        id: Option<Id>,
    },
    /// Preview, apply, or recover legacy WorkItem migrations, or run bounded WorkItem batch operations.
    WorkItem {
        #[command(subcommand)]
        command: WorkItemCommand,
    },
    /// Update a native WorkItem against the revision returned by list-work-items.
    SetWorkItemStatus {
        #[arg(long)]
        id: Id,
        #[arg(long)]
        revision: String,
        /// todo (also reopens), in_progress, waiting_review, completed, cancelled or archived (same-value only).
        #[arg(long, value_parser = parse_work_item_status)]
        status: WorkItemStatus,
    },
    /// Change properties of one WorkItem against its confirmed revision.
    PatchWorkItem {
        #[command(flatten)]
        target: WorkItemRevision,
        #[arg(long, value_name = "JSON")]
        patch_json: String,
    },
    /// Set a native WorkItem estimate in positive whole minutes.
    SetWorkItemEstimate {
        #[command(flatten)]
        target: WorkItemRevision,
        #[arg(long)]
        minutes: NonZeroU32,
    },
    /// Clear a native WorkItem estimate.
    ClearWorkItemEstimate {
        #[command(flatten)]
        target: WorkItemRevision,
    },
    /// Set a native WorkItem's planned time using RFC 3339 endpoints.
    SetWorkItemPlan {
        #[command(flatten)]
        target: WorkItemRevision,
        #[arg(long, value_parser = parse_timestamp)]
        start: DateTime<FixedOffset>,
        #[arg(long, value_parser = parse_timestamp)]
        end: DateTime<FixedOffset>,
    },
    /// Clear a native WorkItem's planned time.
    ClearWorkItemPlan {
        #[command(flatten)]
        target: WorkItemRevision,
    },
    /// Add an existing WorkItem, Task or WorkUnit as a native WorkItem's prerequisite.
    AddWorkItemDependency(WorkItemDependencyTarget),
    /// Remove an existing prerequisite from a native WorkItem.
    RemoveWorkItemDependency(WorkItemDependencyTarget),
    /// Print the recorded Evidence references and Workflow Binding as JSON.
    WorkItemEvidence {
        #[arg(long)]
        id: Id,
    },
    /// Assign an Inbox entry to an existing Project without losing its notes.
    TriageInbox {
        #[arg(long)]
        id: Id,
        #[arg(long)]
        project: Id,
    },
    /// Capture a task in an existing project.
    Capture {
        #[arg(long)]
        project: Id,
        #[command(flatten)]
        document: NewDocument,
        #[arg(long, value_enum, default_value = "normal")]
        priority: PriorityArg,
        /// CalendarRecurrence JSON for a recurring Task template.
        #[arg(long)]
        recurrence: Option<String>,
    },
    /// Materialize a recurring Task into independent Markdown occurrences.
    MaterializeTaskOccurrences {
        #[arg(long)]
        template: Id,
        #[arg(long, value_parser = parse_day)]
        from: NaiveDate,
        #[arg(long, value_parser = parse_day)]
        through: NaiveDate,
    },
    /// Complete a work unit whose prerequisites are complete.
    Complete {
        #[arg(long)]
        unit: Id,
        /// Workflow run UUID and zero-based step position (RUN_UUID:STEP). Repeat to attach more.
        #[arg(long, value_parser = parse_evidence, value_name = "RUN_UUID:STEP")]
        evidence: Vec<EvidenceRef>,
    },
    /// Set the date deadline of a project, task or work unit.
    SetDeadline {
        #[arg(long)]
        id: Id,
        #[arg(long, value_parser = parse_day)]
        date: NaiveDate,
    },
    /// Clear the deadline of a project, task or work unit.
    ClearDeadline {
        #[arg(long)]
        id: Id,
    },
    /// Reconcile interrupted completions and export recorded events as JSON Lines.
    CompletionEvents {
        /// Export up to 64 records after this journal-local sequence (0 starts at the beginning).
        #[arg(long, value_parser = clap::value_parser!(i64).range(0..))]
        after: Option<i64>,
        /// Export each fact in a versioned logical event envelope.
        #[arg(long, requires = "after")]
        logical: bool,
    },
    /// Check the completion journal version or explicitly upgrade it offline.
    UpgradeCompletions {
        /// Apply the upgrade. Omit this flag to inspect the current version.
        #[arg(long)]
        apply: bool,
    },
    /// Replay trusted logical completion events from standard input.
    ImportCompletionEvents,
    /// Bind a work unit to a published, immutable workflow revision.
    BindWorkflow {
        #[arg(long)]
        unit: Id,
        #[arg(long)]
        revision: WorkflowRevisionHash,
    },
    /// Append a scheduled time block to a work unit.
    CreateTimeBlock {
        #[arg(long)]
        unit: Id,
        /// Start in RFC 3339 with an offset matching --timezone.
        #[arg(long, value_parser = parse_timestamp)]
        start: DateTime<FixedOffset>,
        /// Exclusive end in RFC 3339 with an offset matching --timezone.
        #[arg(long, value_parser = parse_timestamp)]
        end: DateTime<FixedOffset>,
        #[arg(long, value_enum, default_value = "busy")]
        availability: AvailabilityArg,
    },
    /// Create a project in a new directory.
    CreateProject {
        /// Project directory name. Defaults to the project UUID.
        #[arg(long)]
        slug: Option<String>,
        #[command(flatten)]
        document: NewDocument,
        /// First day of the project activity period (YYYY-MM-DD).
        #[arg(long, value_parser = parse_day, requires = "active_through")]
        active_from: Option<NaiveDate>,
        /// Last day of the project activity period (YYYY-MM-DD, inclusive).
        #[arg(long, value_parser = parse_day, requires = "active_from")]
        active_through: Option<NaiveDate>,
    },
    /// Create a work unit under an existing task and validate its prerequisites.
    CreateWorkUnit {
        #[arg(long)]
        project: Id,
        #[arg(long)]
        task: Id,
        #[command(flatten)]
        document: NewDocument,
        #[arg(long, value_enum, default_value = "normal")]
        priority: PriorityArg,
        #[arg(long)]
        estimated_minutes: Option<u32>,
        /// Prerequisite work unit UUID. Repeat to add multiple prerequisites.
        #[arg(long)]
        depends_on: Vec<Id>,
    },
    /// Create a one-time or recurring reminder from a JSON schedule object.
    CreateReminder {
        #[arg(long)]
        id: Option<Id>,
        #[arg(long)]
        target: Option<Id>,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        /// ReminderSchedule JSON, such as {"kind":"once","at":{"value":"2026-11-20T09:00:00+00:00","timezone":"UTC"}}.
        #[arg(long)]
        schedule: String,
    },
}

#[derive(Args)]
pub(crate) struct NewDocument {
    /// UUID to assign. A random UUID is generated when omitted.
    #[arg(long)]
    id: Option<Id>,
    #[arg(long)]
    title: String,
    /// Markdown content after the title.
    #[arg(long, default_value = "")]
    body: String,
    /// Due date (YYYY-MM-DD).
    #[arg(long, value_parser = parse_day)]
    deadline: Option<NaiveDate>,
    /// Repeat to add multiple tags.
    #[arg(long = "tag")]
    tags: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum PriorityArg {
    Low,
    Normal,
    High,
    Urgent,
}

impl From<PriorityArg> for Priority {
    fn from(value: PriorityArg) -> Self {
        match value {
            PriorityArg::Low => Self::Low,
            PriorityArg::Normal => Self::Normal,
            PriorityArg::High => Self::High,
            PriorityArg::Urgent => Self::Urgent,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum AvailabilityArg {
    Busy,
    Free,
}

#[derive(Args)]
pub(crate) struct WorkItemRevision {
    #[arg(long)]
    id: Id,
    #[arg(long)]
    revision: String,
}

#[derive(Args)]
pub(crate) struct WorkItemDependencyTarget {
    #[command(flatten)]
    target: WorkItemRevision,
    #[arg(long)]
    prerequisite: Id,
}

#[derive(Subcommand)]
pub(crate) enum WorkItemCommand {
    /// Preview v1 migration without writing files. Inspect blocked and issues.
    MigrationPreview {
        #[arg(long)]
        json: bool,
    },
    /// Rehearse a v2 switch and rollback on isolated copies of a stopped Vault.
    MigrationRehearsal {
        /// Check data/.mcbtodo/state from the same stopped workspace backup as --vault.
        #[arg(long, value_name = "DIR")]
        workspace_snapshot: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Preview v1 Task and WorkUnit conversion from a fixed Vault snapshot.
    #[command(name = "reviewed-migration-preview")]
    Preview {
        /// Pretty-print the JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Preview one change on explicit UUIDs from one or more query --json results.
    BatchPreview {
        #[arg(long, required = true)]
        query_page: Vec<PathBuf>,
        #[arg(long, required = true)]
        select: Vec<Id>,
        #[arg(long)]
        change_json: String,
    },
    /// Confirm a reviewed batch by passing the saved preview JSON.
    BatchConfirm {
        #[arg(long)]
        preview: PathBuf,
    },
    /// Apply selected UUIDs from the reviewed-migration-preview JSON.
    #[command(name = "migration-apply")]
    Apply {
        /// Path to the complete reviewed preview JSON.
        #[arg(long)]
        plan: std::path::PathBuf,
        /// UUID of a v1 Task or WorkUnit. Repeat to migrate a batch together.
        #[arg(long, required = true)]
        id: Vec<Id>,
    },
    /// Resume an interrupted transaction, or restore its v1 sources.
    #[command(name = "migration-recover")]
    Recover {
        #[arg(long)]
        transaction: Id,
        #[arg(long)]
        rollback: bool,
    },
}

pub(crate) fn requires_snapshot(command: &Command) -> bool {
    !matches!(
        command,
        Command::ApplyPlan
            | Command::SetDeadline { .. }
            | Command::ClearDeadline { .. }
            | Command::RecoverPlan
            | Command::Coverage { .. }
            | Command::WorkItem { .. }
            | Command::CaptureInbox { .. }
            | Command::CreateWorkItem { .. }
            | Command::ListWorkItems { .. }
            | Command::SetWorkItemStatus { .. }
            | Command::PatchWorkItem { .. }
            | Command::SetWorkItemEstimate { .. }
            | Command::ClearWorkItemEstimate { .. }
            | Command::SetWorkItemPlan { .. }
            | Command::ClearWorkItemPlan { .. }
            | Command::AddWorkItemDependency(_)
            | Command::RemoveWorkItemDependency(_)
            | Command::WorkItemEvidence { .. }
            | Command::CompletionEvents { .. }
            | Command::UpgradeCompletions { .. }
            | Command::ImportCompletionEvents
    )
}

fn print_report(value: &impl serde::Serialize, compact: bool) -> Result<()> {
    let mut out = io::stdout().lock();
    if compact {
        serde_json::to_writer(&mut out, value)?;
    } else {
        serde_json::to_writer_pretty(&mut out, value)?;
    }
    writeln!(out)?;
    Ok(())
}

pub(crate) fn run_without_snapshot(
    command: Command,
    root: &Path,
    timezone: chrono_tz::Tz,
    paths: &WorkspacePaths,
) -> Result<()> {
    let local = LocalMarkdown::new(root, timezone);
    match command {
        Command::SetDeadline { id, date } => {
            let doc = local.set_current_deadline(id, Some(date_deadline(date)))?;
            println!("{} {}", doc.id, doc.path.display());
        }
        Command::ClearDeadline { id } => {
            let doc = local.set_current_deadline(id, None)?;
            println!("{} {}", doc.id, doc.path.display());
        }
        Command::ApplyPlan => {
            let edits =
                serde_json::from_reader(io::stdin().lock()).context("reading plan edits")?;
            let result = local.apply_plan(edits)?;
            let revisions = result
                .documents
                .iter()
                .map(|doc| (doc.id, doc.revision.digest()))
                .collect::<std::collections::BTreeMap<_, _>>();
            print_report(
                &serde_json::json!({"revisions":revisions, "written": result.timings.candidates, "receipt":result.receipt}),
                true,
            )?;
        }
        Command::RecoverPlan => {
            let recovered = local.recover_plan_receipt(paths)?;
            print_report(
                &serde_json::json!({"recovered":recovered.is_some(), "receipt":recovered}),
                true,
            )?;
        }
        Command::Coverage { json } => {
            let report = local.coverage()?;
            print_report(&report, json)?;
            ensure!(report.complete, "incomplete Vault coverage");
        }
        Command::WorkItem {
            command: WorkItemCommand::MigrationPreview { json },
        } => {
            print_report(&local.preview_work_item_migration()?, json)?;
        }
        Command::WorkItem {
            command:
                WorkItemCommand::MigrationRehearsal {
                    json,
                    workspace_snapshot,
                },
        } => {
            let report = local.rehearse_work_item_migration(workspace_snapshot.as_deref())?;
            print_report(&report, json)?;
            ensure!(!report.blocked, "WorkItem rehearsal blocked");
        }
        Command::WorkItem {
            command: WorkItemCommand::Preview { json },
        } => {
            let preview = local.preview_reviewed_work_item_migration()?;
            let mut output = io::stdout().lock();
            if json {
                serde_json::to_writer_pretty(&mut output, &preview)?;
            } else {
                serde_json::to_writer(&mut output, &preview)?;
            }
            writeln!(output)?;
            output.flush()?;
        }
        Command::WorkItem {
            command:
                WorkItemCommand::BatchPreview {
                    query_page,
                    select,
                    change_json,
                },
        } => {
            ensure!(
                change_json.len() <= MAX_CHANGE_BYTES,
                "WorkItem batch change exceeds 4 KiB"
            );
            ensure!(
                (1..=MAX_TARGETS).contains(&query_page.len()),
                "Provide 1–{MAX_TARGETS} query pages"
            );
            let pages: Vec<QueryResult> = query_page
                .iter()
                .map(|path| read_batch_file(path))
                .collect::<Result<_>>()?;
            let page_refs: Vec<&QueryResult> = pages.iter().collect();
            let selection =
                Selection::from_pages(&page_refs, &select, serde_json::from_str(&change_json)?)?;
            let preview = if daemon_client::owns_vault(paths, root)? {
                mcbtodo_local::work_items::preview_work_item_batch(paths, selection)?
            } else {
                local.review_work_item_batch(selection)?
            };
            println!("{}", serde_json::to_string_pretty(&preview)?);
            ensure!(
                preview.review.approval.is_some(),
                "Batch preview rejected · see UUIDs and errors in the report"
            );
        }
        Command::WorkItem {
            command: WorkItemCommand::BatchConfirm { preview },
        } => {
            let preview: Preview = read_batch_file(&preview)?;
            let confirmation = preview.confirm()?;
            let receipt = if daemon_client::owns_vault(paths, root)? {
                mcbtodo_local::work_items::commit_work_item_batch(paths, confirmation)?
            } else {
                local.commit_work_item_batch(confirmation, false)?
            };
            println!("{}", serde_json::to_string_pretty(&receipt)?);
            ensure!(
                receipt.succeeded(),
                "Batch did not finish · inspect the receipt and take a fresh query before retrying"
            );
        }
        Command::WorkItem { command } => {
            crate::migration_cli::run(command, root, timezone, paths)?;
        }
        Command::CaptureInbox { document } => {
            let written = local.capture_inbox_entry(
                InboxEntry {
                    id: document.id.unwrap_or_else(Id::new_v4),
                    filed_work_id: None,
                    captured_at: Utc::now(),
                    project_id: None,
                    tags: document.tags,
                },
                document.title,
                document.body,
            )?;
            println!("{} {}", written.id, written.path.display());
        }
        Command::CreateWorkItem {
            document,
            priority,
            project,
            parent,
        } => {
            let id = document.id.unwrap_or_else(Id::new_v4);
            let placement = project
                .map(WorkItemPlacement::Project)
                .or_else(|| parent.map(WorkItemPlacement::Parent));
            let item = WorkItem {
                priority: priority.into(),
                tags: document.tags,
                ..WorkItem::new(id)
            }
            .with_placement(placement);
            if parent == Some(id) {
                anyhow::bail!("WorkItem {id} cannot parent itself");
            }
            match (daemon_client::owns_vault(paths, root)?, placement) {
                (true, placement) => {
                    let synced = match placement {
                        None => daemon_client::create_work_item(
                            paths,
                            id,
                            document.title,
                            document.body,
                            item.priority,
                            item.tags,
                        ),
                        Some(placement) => {
                            let revision = local.work_item_placement_revision(placement)?;
                            daemon_client::create_scoped_work_item(
                                paths,
                                item,
                                document.title,
                                document.body,
                                placement,
                                revision,
                            )
                        }
                    }
                    .with_context(|| format!("creating WorkItem {id}"))?;
                    if !synced {
                        eprintln!(
                            "WorkItem {id} published but directory sync could not be confirmed"
                        );
                    }
                }
                (false, Some(placement)) => {
                    let revision = local.work_item_placement_revision(placement)?;
                    local.create_work_item_at(item, document.title, document.body, &revision)?;
                }
                (false, None) => {
                    local.create_work_item(item, document.title, document.body)?;
                }
            }
            println!("{id}");
        }
        Command::ListWorkItems { all_schemas, id } => {
            let mut output = io::stdout().lock();
            if let Some(id) = id {
                let row = local
                    .get_work_item(id)?
                    .with_context(|| format!("WorkItem {id} was not found"))?;
                serde_json::to_writer(&mut output, &row)?;
                writeln!(output)?;
            } else {
                for row in local.list_work_items()?.into_iter().filter(|row| {
                    all_schemas
                        || row
                            .work_item
                            .as_ref()
                            .is_some_and(|item| item.source == WorkItemSource::Native)
                }) {
                    serde_json::to_writer(&mut output, &row)?;
                    writeln!(output)?;
                }
            }
        }
        Command::SetWorkItemStatus {
            id,
            revision,
            status,
        } => {
            let (revision, synced) = if daemon_client::owns_vault(paths, root)? {
                daemon_client::set_work_item_status(paths, id, revision, status)?
            } else {
                local.set_work_item_status(id, &revision, status, false)?
            };
            print_publication(id, &revision, synced);
        }
        Command::PatchWorkItem {
            target: WorkItemRevision { id, revision },
            patch_json,
        } => {
            let patch: WorkItemPatch =
                serde_json::from_str(&patch_json).context("invalid WorkItem property patch")?;
            let (revision, synced) = if daemon_client::owns_vault(paths, root)? {
                daemon_client::patch_work_item(paths, id, revision, patch)?
            } else {
                local.patch_work_item(id, &revision, patch, false)?
            };
            print_publication(id, &revision, synced);
        }
        Command::SetWorkItemEstimate { target, minutes } => {
            edit_planning(
                root,
                timezone,
                paths,
                target,
                WorkItemPlanningEdit::SetEstimate { minutes },
            )?;
        }
        Command::ClearWorkItemEstimate { target } => {
            edit_planning(
                root,
                timezone,
                paths,
                target,
                WorkItemPlanningEdit::ClearEstimate,
            )?;
        }
        Command::SetWorkItemPlan { target, start, end } => {
            edit_planning(
                root,
                timezone,
                paths,
                target,
                WorkItemPlanningEdit::SetPlan { start, end },
            )?;
        }
        Command::ClearWorkItemPlan { target } => {
            edit_planning(
                root,
                timezone,
                paths,
                target,
                WorkItemPlanningEdit::ClearPlan,
            )?;
        }
        Command::AddWorkItemDependency(args) => {
            edit_dependency(root, timezone, paths, args, DependencyOperation::Add)?;
        }
        Command::RemoveWorkItemDependency(args) => {
            edit_dependency(root, timezone, paths, args, DependencyOperation::Remove)?;
        }
        Command::WorkItemEvidence { id } => {
            let evidence = if daemon_client::owns_vault(paths, root)? {
                daemon_client::work_item_evidence(paths, id)?
            } else {
                local
                    .work_item_evidence(id)?
                    .with_context(|| format!("WorkItem {id} was not found"))?
            };
            println!("{}", serde_json::to_string(&evidence)?);
        }
        Command::CompletionEvents { after, logical } => {
            let mut output = io::stdout().lock();
            if let Some(after) = after {
                for record in local.completion_page(after)? {
                    if logical {
                        serde_json::to_writer(&mut output, &CompletionEntry::from(record))?;
                    } else {
                        serde_json::to_writer(&mut output, &record)?;
                    }
                    writeln!(output)?;
                }
            } else {
                for event in local.completion_events()? {
                    serde_json::to_writer(&mut output, &event)?;
                    writeln!(output)?;
                }
            }
            output.flush()?;
        }
        Command::UpgradeCompletions { apply } => {
            print_report(&local.upgrade_completion_journal(apply)?, true)?;
        }
        Command::ImportCompletionEvents => {
            let mut applied = 0;
            let mut repeated = 0;
            for (index, raw) in io::stdin().lock().lines().enumerate() {
                let line = index + 1;
                let input =
                    |message| format!("line {line}: {message}. Earlier lines remain committed");
                let raw = raw.with_context(|| input("could not read completion event"))?;
                let entry: CompletionEntry = serde_json::from_str(&raw)
                    .with_context(|| input("invalid logical completion event"))?;
                if local
                    .import_completion(entry)
                    .with_context(|| input("could not import completion event"))?
                {
                    applied += 1;
                } else {
                    repeated += 1;
                }
            }
            println!("Imported {applied}; already recorded {repeated}");
        }
        _ => unreachable!("command requires a Vault snapshot"),
    }
    Ok(())
}

pub(crate) fn run(
    command: Command,
    root: &Path,
    vault: &Vault,
    paths: &WorkspacePaths,
) -> Result<()> {
    let local = LocalMarkdown::new(root, vault.timezone());
    let written = match command {
        Command::ApplyPlan
        | Command::SetDeadline { .. }
        | Command::ClearDeadline { .. }
        | Command::RecoverPlan
        | Command::Coverage { .. }
        | Command::WorkItem { .. }
        | Command::CaptureInbox { .. }
        | Command::CreateWorkItem { .. }
        | Command::ListWorkItems { .. }
        | Command::SetWorkItemStatus { .. }
        | Command::PatchWorkItem { .. }
        | Command::SetWorkItemEstimate { .. }
        | Command::ClearWorkItemEstimate { .. }
        | Command::SetWorkItemPlan { .. }
        | Command::ClearWorkItemPlan { .. }
        | Command::AddWorkItemDependency(_)
        | Command::RemoveWorkItemDependency(_)
        | Command::WorkItemEvidence { .. }
        | Command::CompletionEvents { .. }
        | Command::UpgradeCompletions { .. }
        | Command::ImportCompletionEvents => {
            unreachable!("snapshot-independent command used snapshot path")
        }
        Command::ListInbox => {
            let entries = project_inbox(vault);
            let mut output = io::stdout().lock();
            for entry in entries {
                serde_json::to_writer(&mut output, &entry)?;
                writeln!(output)?;
            }
            output.flush()?;
            return Ok(());
        }
        Command::TriageInbox { id, project } => {
            local.triage_inbox_entry(id, project, revision(vault, id)?)?
        }
        Command::Capture {
            project,
            document,
            priority,
            recurrence,
        } => local.capture_task(
            Task {
                id: document.id.unwrap_or_else(Id::new_v4),
                project_id: project,
                status: Default::default(),
                priority: priority.into(),
                active_period: None,
                deadline: document.deadline.map(date_deadline),
                recurrence: recurrence
                    .map(|value| {
                        serde_json::from_str::<CalendarRecurrence>(&value)
                            .context("invalid task recurrence JSON")
                    })
                    .transpose()?,
                occurrence: None,
                tags: document.tags,
            },
            document.title,
            document.body,
            revision(vault, project)?,
        )?,
        Command::MaterializeTaskOccurrences {
            template,
            from,
            through,
        } => {
            let window = DateSpan::new(from, through)?;
            let ids =
                local.materialize_task_occurrences(template, window, revision(vault, template)?)?;
            println!(
                "{}",
                ids.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            return Ok(());
        }
        Command::Complete { unit, evidence } => {
            local.complete_work_unit(paths, vault, unit, &evidence)?
        }
        Command::BindWorkflow {
            unit,
            revision: workflow_revision,
        } => local.bind_workflow(paths, unit, workflow_revision, revision(vault, unit)?)?,
        Command::CreateTimeBlock {
            unit,
            start,
            end,
            availability,
        } => local.create_time_block(
            unit,
            start,
            end,
            match availability {
                AvailabilityArg::Busy => Availability::Busy,
                AvailabilityArg::Free => Availability::Free,
            },
            revision(vault, unit)?,
        )?,
        Command::CreateProject {
            slug,
            document,
            active_from,
            active_through,
        } => {
            let active_period = active_from
                .zip(active_through)
                .map(|(start, end)| DateSpan::new(start, end).map(Span::DateSpan))
                .transpose()?;
            local.create_project(
                Project {
                    id: document.id.unwrap_or_else(Id::new_v4),
                    status: Default::default(),
                    active_period,
                    deadline: document.deadline.map(date_deadline),
                    tags: document.tags,
                },
                slug,
                document.title,
                document.body,
            )?
        }
        Command::CreateWorkUnit {
            project,
            task,
            document,
            priority,
            estimated_minutes,
            depends_on,
        } => local.create_work_unit(
            WorkUnit {
                id: document.id.unwrap_or_else(Id::new_v4),
                project_id: project,
                parent_task_id: task,
                status: Default::default(),
                priority: priority.into(),
                depends_on,
                estimated_minutes,
                deadline: document.deadline.map(date_deadline),
                time_blocks: Vec::new(),
                workflow_revision: None,
                evidence: Vec::new(),
                tags: document.tags,
            },
            document.title,
            document.body,
            revision(vault, task)?,
        )?,
        Command::CreateReminder {
            id,
            target,
            title,
            body,
            schedule,
        } => {
            let schedule: ReminderSchedule =
                serde_json::from_str(&schedule).context("invalid reminder schedule JSON")?;
            ensure!(
                paths.is_default_vault(root)?,
                "background reminders are only supported for the default Vault ({})",
                paths.vault_root().display()
            );
            local.create_reminder(id.unwrap_or_else(Id::new_v4), target, schedule, title, body)?
        }
    };
    println!("{} {}", written.id, written.path.display());
    Ok(())
}

fn print_publication(id: Id, revision: &str, synced: bool) {
    println!("{id} {revision}");
    if !synced {
        eprintln!("WorkItem {id} published but directory sync could not be confirmed");
    }
}

fn edit_planning(
    root: &Path,
    timezone: chrono_tz::Tz,
    paths: &WorkspacePaths,
    WorkItemRevision { id, revision }: WorkItemRevision,
    edit: WorkItemPlanningEdit,
) -> Result<()> {
    let (revision, synced) = if daemon_client::owns_vault(paths, root)? {
        daemon_client::edit_work_item_planning(paths, id, revision, edit)?
    } else {
        LocalMarkdown::new(root, timezone).edit_work_item_planning(id, &revision, edit, false)?
    };
    print_publication(id, &revision, synced);
    Ok(())
}

fn edit_dependency(
    root: &Path,
    timezone: chrono_tz::Tz,
    paths: &WorkspacePaths,
    args: WorkItemDependencyTarget,
    operation: DependencyOperation,
) -> Result<()> {
    let WorkItemRevision { id, revision } = args.target;
    let edit = WorkItemDependencyEdit {
        operation,
        prerequisite_id: args.prerequisite,
    };
    let (revision, synced) = if daemon_client::owns_vault(paths, root)? {
        daemon_client::edit_work_item_dependency(paths, id, revision, edit)?
    } else {
        LocalMarkdown::new(root, timezone).edit_work_item_dependency(id, &revision, edit, false)?
    };
    print_publication(id, &revision, synced);
    Ok(())
}

fn parse_work_item_status(value: &str) -> Result<WorkItemStatus, serde_json::Error> {
    serde_json::from_value(serde_json::Value::String(value.into()))
}

fn read_batch_file<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    // Allow pretty-printed pages and previews while retaining a hard input cap.
    const LIMIT: u64 = 128 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "WorkItem batch input exceeds 128 KiB"
    );
    serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))
}

fn parse_evidence(value: &str) -> Result<EvidenceRef> {
    let (run, step) = value.split_once(':').context("expected RUN_UUID:STEP")?;
    Ok(EvidenceRef {
        run_id: run.parse().context("invalid workflow run UUID")?,
        step_index: step.parse().context("invalid workflow step position")?,
    })
}

fn revision(vault: &Vault, id: Id) -> Result<Revision> {
    document_revision_in_snapshot(vault, id)
        .with_context(|| format!("no document with ID {id} in the vault"))
}

fn date_deadline(value: NaiveDate) -> Deadline {
    Deadline::Date { value }
}

fn parse_timestamp(value: &str) -> Result<DateTime<FixedOffset>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(value)
}
