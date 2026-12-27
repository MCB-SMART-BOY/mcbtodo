//! Proposal review, decisions and the lifecycle of review-bound writes.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Availability, Id, Task,
    recurrence::ReminderSchedule,
    time::{DateTimeSpan, Deadline},
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::{Revision, WriteError};
use mcbtodo_workflow::WorkflowDraft;
use serde::{Deserialize, Serialize};

/// Persistence was attempted. Reconcile the same proposal before any new write.
#[derive(Debug, thiserror::Error)]
#[error("proposal {0} may have been saved. Check its status")]
pub struct SubmissionUnknown(pub Id);

use crate::{
    CompleteWorkUnitError, TargetAction, TargetSummary, VaultCommands, VaultQueries,
    WorkUnitCompletionContext, WorkUnitGraphReview, WorkflowUseCases, graph_diff,
    validate_markdown,
};

const VERSION: u8 = 1;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    CaptureTask {
        project_id: Id,
        title: String,
        #[serde(default)]
        body: String,
    },
    TriageInbox {
        inbox_id: Id,
        project_id: Id,
        expected_revision: String,
    },
    CompleteWorkUnit {
        work_unit_id: Id,
    },
    CreateTimeBlock {
        work_unit_id: Id,
        expected_revision: String,
        start: DateTime<FixedOffset>,
        end: DateTime<FixedOffset>,
        #[serde(default)]
        availability: Availability,
    },
    SetDeadline {
        target_id: Id,
        expected_revision: String,
        date: NaiveDate,
    },
    ClearDeadline {
        target_id: Id,
        expected_revision: String,
    },
    CreateReminder {
        target_id: Id,
        expected_revision: String,
        schedule: ReminderSchedule,
        title: String,
        #[serde(default)]
        body: String,
    },
    WorkUnitGraphDiff(graph_diff::Draft),
    PublishWorkflow {
        draft: WorkflowDraft,
    },
}

impl Operation {
    /// Validate before opening the queue, so invalid submissions create no state.
    pub fn prepare(self, timezone: Tz) -> Result<PreparedOperation> {
        self.validate(timezone)?;
        Ok(PreparedOperation {
            operation: self,
            timezone,
        })
    }

    fn target(&self) -> Id {
        match self {
            Self::CaptureTask { project_id, .. } => *project_id,
            Self::TriageInbox { inbox_id, .. } => *inbox_id,
            Self::CompleteWorkUnit { work_unit_id }
            | Self::CreateTimeBlock { work_unit_id, .. } => *work_unit_id,
            Self::SetDeadline { target_id, .. }
            | Self::ClearDeadline { target_id, .. }
            | Self::CreateReminder { target_id, .. } => *target_id,
            Self::WorkUnitGraphDiff(draft) => draft.task_id,
            Self::PublishWorkflow { .. } => Id::nil(),
        }
    }

    fn expected_revision(&self) -> Option<&str> {
        match self {
            Self::TriageInbox {
                expected_revision, ..
            }
            | Self::CreateTimeBlock {
                expected_revision, ..
            }
            | Self::SetDeadline {
                expected_revision, ..
            }
            | Self::ClearDeadline {
                expected_revision, ..
            }
            | Self::CreateReminder {
                expected_revision, ..
            } => Some(expected_revision),
            Self::CaptureTask { .. }
            | Self::CompleteWorkUnit { .. }
            | Self::WorkUnitGraphDiff(_)
            | Self::PublishWorkflow { .. } => None,
        }
    }

    fn target_action(&self) -> Option<TargetAction> {
        match self {
            Self::CaptureTask { .. } => Some(TargetAction::CaptureTask),
            Self::TriageInbox { project_id, .. } => Some(TargetAction::TriageInbox {
                project_id: *project_id,
            }),
            Self::CompleteWorkUnit { .. } => Some(TargetAction::CompleteWorkUnit),
            Self::CreateTimeBlock { .. } => Some(TargetAction::CreateTimeBlock),
            Self::SetDeadline { .. } | Self::ClearDeadline { .. } => {
                Some(TargetAction::SetDeadline)
            }
            Self::CreateReminder { .. } => Some(TargetAction::CreateReminder),
            Self::WorkUnitGraphDiff(_) => Some(TargetAction::EditWorkUnitGraph),
            Self::PublishWorkflow { .. } => None,
        }
    }

    fn validate(&self, timezone: Tz) -> Result<()> {
        match self {
            Self::CaptureTask { title, body, .. } => validate_markdown(title, body),
            Self::TriageInbox {
                expected_revision, ..
            } => {
                ensure!(valid_digest(expected_revision), "invalid revision digest");
                Ok(())
            }
            Self::CompleteWorkUnit { .. } => Ok(()),
            Self::CreateTimeBlock {
                expected_revision,
                start,
                end,
                ..
            } => {
                ensure!(valid_digest(expected_revision), "invalid revision digest");
                DateTimeSpan::new(*start, *end, timezone)?;
                Ok(())
            }
            Self::SetDeadline {
                expected_revision, ..
            }
            | Self::ClearDeadline {
                expected_revision, ..
            }
            | Self::CreateReminder {
                expected_revision, ..
            } => {
                ensure!(valid_digest(expected_revision), "invalid revision digest");
                Ok(())
            }
            Self::WorkUnitGraphDiff(draft) => draft.validate(),
            Self::PublishWorkflow { draft } => draft.validate().map_err(Into::into),
        }?;
        if let Self::CreateReminder { title, body, .. } = self {
            validate_markdown(title, body)?;
        }
        Ok(())
    }
}

pub struct PreparedOperation {
    operation: Operation,
    timezone: Tz,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Applying,
    Applied,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Binding {
    Default,
    External { path: PathBuf },
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    version: u8,
    pub id: Id,
    vault: Binding,
    timezone: Tz,
    pub target_title: String,
    expected_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    workflow_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graph: Option<GraphReview>,
    pub operation: Operation,
    pub status: Status,
}

impl Proposal {
    pub fn is_default_bound(&self) -> bool {
        self.vault == Binding::Default
    }

    /// Check a staged proposal against the Vault before changing WorkItem identities.
    pub fn audit_work_item_migration(
        &self,
        vault: &mcbtodo_vault::Vault,
        blockers: &mut Vec<String>,
    ) {
        let id = self.id;
        // A terminal decision is immutable. In particular the digest of an
        // applied write will usually differ from the current target.
        if matches!(self.status, Status::Applied | Status::Rejected) {
            return;
        }
        if self.status == Status::Applying {
            blockers.push(format!("proposal {id} has an unresolved apply attempt"));
            return;
        }
        let Some(action) = self.operation.target_action() else {
            return; // Publishing an immutable Workflow has no Vault target.
        };
        let target = self.operation.target();
        match crate::validate_target_in_snapshot(
            vault,
            action,
            target,
            Some(&self.expected_revision),
        ) {
            Err(error) => blockers.push(format!("proposal {id} has an invalid target: {error}")),
            Ok(summary)
                if action == TargetAction::SetDeadline
                    && summary.kind == crate::TargetKind::Project => {}
            Ok(_) => blockers.push(format!(
                "proposal {id} for {target} requires a new review after migration"
            )),
        }
        if let Some(graph) = &self.graph {
            for (&related, digest) in &graph.expected_revisions {
                if vault
                    .revision(related)
                    .is_none_or(|r| r.digest() != *digest)
                {
                    blockers.push(format!(
                        "proposal {id} has a stale graph reference {related}"
                    ));
                }
            }
        }
    }

    /// Check a migration against an outstanding review in the same Vault,
    /// regardless of the timezone in which the proposal was submitted.
    pub fn check_work_item_migration(
        &self,
        binding: &Binding,
        selected: &std::collections::BTreeSet<Id>,
    ) -> Result<()> {
        if &self.vault != binding || !matches!(self.status, Status::Pending | Status::Applying) {
            return Ok(());
        }
        let target = self.operation.target();
        let affected = selected.contains(&target)
            || self.graph.as_ref().is_some_and(|graph| {
                graph
                    .expected_revisions
                    .keys()
                    .any(|id| selected.contains(id))
                    || graph
                        .diff
                        .added_nodes
                        .iter()
                        .any(|node| selected.contains(&node.id))
            });
        ensure!(
            !affected,
            "WorkItem migration conflicts with {:?} proposal {} targeting {target}; resolve the review before migrating",
            self.status,
            self.id
        );
        Ok(())
    }

    pub fn graph_diff(&self) -> Option<&graph_diff::GraphDiff> {
        self.graph.as_ref().map(|graph| &graph.diff)
    }

    fn result_ids(&self) -> Vec<Id> {
        if let Some(graph) = &self.graph {
            graph.diff.added_nodes.iter().map(|node| node.id).collect()
        } else {
            self.result_id.into_iter().collect()
        }
    }

    pub fn workflow_revision(&self) -> Option<&str> {
        self.workflow_revision.as_deref()
    }

    /// Whether applying this record needs a fresh approval from the caller.
    pub fn requires_approval(&self) -> Result<bool> {
        match (&self.operation, self.status) {
            (_, Status::Applied) => Ok(false),
            (Operation::PublishWorkflow { .. }, Status::Applying) => Ok(true),
            (_, status) => {
                ensure_pending(status)?;
                Ok(true)
            }
        }
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct GraphReview {
    diff: graph_diff::GraphDiff,
    expected_revisions: BTreeMap<Id, String>,
}

impl GraphReview {
    fn from_application(review: WorkUnitGraphReview) -> (TargetSummary, Self) {
        (
            review.target,
            Self {
                diff: review.diff,
                expected_revisions: review.expected_revisions,
            },
        )
    }

    fn related_ids(diff: &graph_diff::GraphDiff) -> impl Iterator<Item = Id> {
        std::iter::once(diff.project_id).chain(diff.existing_dependencies())
    }

    fn validate(&self, draft: &graph_diff::Draft) -> Result<()> {
        self.diff.validate_against(draft)?;
        ensure!(
            self.expected_revisions.len() == Self::related_ids(&self.diff).count()
                && Self::related_ids(&self.diff)
                    .all(|id| self.expected_revisions.contains_key(&id))
                && self
                    .expected_revisions
                    .values()
                    .all(|revision| valid_digest(revision)),
            "graph diff has inconsistent revision expectations"
        );
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Submission {
    pub proposal_id: Id,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    graph_diff: Option<graph_diff::GraphDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workflow_revision: Option<String>,
}

impl From<Proposal> for Submission {
    fn from(record: Proposal) -> Self {
        Self {
            proposal_id: record.id,
            status: "queued",
            graph_diff: record.graph.map(|graph| graph.diff),
            workflow_revision: record.workflow_revision,
        }
    }
}

impl Proposal {
    /// Check the identity and invariants of a deserialized queue record.
    pub fn validate_record(&self, id: Id) -> Result<()> {
        ensure!(
            self.version == VERSION && self.id == id,
            "invalid proposal identity or version for {id}"
        );
        ensure!(
            valid_digest(&self.expected_revision),
            "invalid revision digest for proposal {id}"
        );
        match (&self.operation, &self.workflow_revision) {
            (Operation::PublishWorkflow { draft }, Some(hash)) => {
                draft.validate()?;
                ensure!(
                    valid_digest(hash) && hash == &draft.hash()?,
                    "invalid workflow snapshot hash for proposal {id}"
                );
                ensure!(
                    self.expected_revision == *hash
                        && self.result_id.is_none()
                        && self.graph.is_none(),
                    "invalid workflow proposal metadata for {id}"
                );
            }
            (Operation::PublishWorkflow { .. }, None) | (_, Some(_)) => {
                bail!("invalid workflow revision metadata for proposal {id}")
            }
            _ => {}
        }
        if let Binding::External { path } = &self.vault {
            ensure!(path.is_absolute(), "invalid Vault path for proposal {id}");
        }
        self.operation.validate(self.timezone)?;
        match (&self.operation, self.result_id, &self.graph) {
            (Operation::CaptureTask { .. }, Some(_), None) => {}
            (
                Operation::TriageInbox {
                    inbox_id,
                    expected_revision,
                    ..
                },
                Some(result_id),
                None,
            ) if *inbox_id == result_id && *expected_revision == self.expected_revision => {}
            (Operation::CompleteWorkUnit { work_unit_id }, Some(result_id), None)
                if *work_unit_id == result_id => {}
            (
                Operation::CreateTimeBlock {
                    work_unit_id,
                    expected_revision,
                    ..
                },
                Some(result_id),
                None,
            ) if *work_unit_id == result_id && *expected_revision == self.expected_revision => {}
            (
                Operation::SetDeadline {
                    target_id,
                    expected_revision,
                    ..
                }
                | Operation::ClearDeadline {
                    target_id,
                    expected_revision,
                },
                Some(result_id),
                None,
            ) if *target_id == result_id && *expected_revision == self.expected_revision => {}
            (
                Operation::CreateReminder {
                    expected_revision, ..
                },
                Some(_),
                None,
            ) if *expected_revision == self.expected_revision => {}
            (Operation::WorkUnitGraphDiff(draft), None, Some(graph)) => graph.validate(draft)?,
            (Operation::PublishWorkflow { .. }, None, None) => {}
            _ => bail!("invalid result for proposal {id}"),
        }
        Ok(())
    }
}

/// The proposal no longer matches the record displayed for review.
#[derive(Debug)]
pub struct ReviewConflict;

impl std::fmt::Display for ReviewConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("proposal changed during review")
    }
}

impl std::error::Error for ReviewConflict {}

/// Durable storage for one workspace's proposal records. Reads return
/// validated records. A writer serializes mutations across all scopes that
/// share the queue and stays alive across the decision check and Vault apply.
pub trait ProposalStore {
    type Writer<'a>: ProposalWriter
    where
        Self: 'a;

    fn read(&self, id: Id) -> Result<Option<Proposal>>;
    fn list(&self) -> Result<Vec<Proposal>>;
    fn lock(&self) -> Result<Self::Writer<'_>>;
}

#[derive(Clone, Copy)]
pub enum ProposalWrite {
    Insert,
    Replace,
}

pub trait ProposalWriter {
    /// Durably publish the record. Insert must never overwrite an existing ID.
    fn persist(&mut self, proposal: &Proposal, write: ProposalWrite) -> Result<()>;
    /// Confirm the durability of a previously published receipt.
    fn sync(&mut self) -> Result<()>;
}

pub struct ProposalCore<'a, S> {
    root: &'a Path,
    paths: &'a WorkspacePaths,
    binding: &'a Binding,
    timezone: Tz,
    store: S,
}

impl<'a, S: ProposalStore> ProposalCore<'a, S> {
    /// The adapter supplies the resolved Vault and its binding for this queue.
    pub fn new(
        root: &'a Path,
        paths: &'a WorkspacePaths,
        binding: &'a Binding,
        timezone: Tz,
        store: S,
    ) -> Self {
        Self {
            root,
            paths,
            binding,
            timezone,
            store,
        }
    }

    /// Reusing a request ID and operation preserves the original review and receipt.
    pub fn submit(
        &self,
        prepared: PreparedOperation,
        request_id: Option<Id>,
    ) -> Result<Submission> {
        ensure!(
            prepared.timezone == self.timezone,
            "proposal was prepared for a different timezone"
        );
        let operation = prepared.operation;
        ensure!(
            !matches!(&operation, Operation::CreateReminder { .. })
                || *self.binding == Binding::Default,
            "background reminders are only supported for the default Vault"
        );
        let mut writer = self.store.lock()?;
        let id = request_id.unwrap_or_else(Id::new_v4);
        if let Some(existing) = self.store.read(id)? {
            ensure!(
                request_id.is_some() && self.matches(&existing) && existing.operation == operation,
                "request ID already belongs to a different proposal"
            );
            writer.sync().context(SubmissionUnknown(id))?;
            return Ok(existing.into());
        }
        if let Operation::PublishWorkflow { draft } = &operation {
            let workflow_revision = draft.hash()?;
            let record = Proposal {
                version: VERSION,
                id,
                vault: self.binding.clone(),
                timezone: self.timezone,
                target_title: format!("Workflow · {}", &workflow_revision[..12]),
                expected_revision: workflow_revision.clone(),
                workflow_revision: Some(workflow_revision),
                result_id: None,
                graph: None,
                operation,
                status: Status::Pending,
            };
            writer
                .persist(&record, ProposalWrite::Insert)
                .context(SubmissionUnknown(id))?;
            return Ok(record.into());
        }
        let target = operation.target();
        let (target_info, graph) = if let Operation::WorkUnitGraphDiff(draft) = &operation {
            let review =
                VaultQueries::new(self.root, self.timezone).review_work_unit_graph_diff(draft)?;
            let (target_info, graph) = GraphReview::from_application(review);
            (target_info, Some(graph))
        } else {
            let action = operation
                .target_action()
                .expect("handled operations have a Vault target action");
            (
                VaultQueries::new(self.root, self.timezone).validate_target(
                    action,
                    target,
                    operation.expected_revision(),
                )?,
                None,
            )
        };
        let target_title = target_info.title;
        let revision = target_info.revision;
        let record = Proposal {
            version: VERSION,
            id,
            vault: self.binding.clone(),
            timezone: self.timezone,
            target_title,
            expected_revision: revision,
            workflow_revision: None,
            result_id: match operation {
                Operation::CaptureTask { .. } => Some(Id::new_v4()),
                Operation::TriageInbox { inbox_id, .. } => Some(inbox_id),
                Operation::CompleteWorkUnit { work_unit_id }
                | Operation::CreateTimeBlock { work_unit_id, .. } => Some(work_unit_id),
                Operation::SetDeadline { target_id, .. }
                | Operation::ClearDeadline { target_id, .. } => Some(target_id),
                Operation::CreateReminder { .. } => Some(Id::new_v4()),
                Operation::WorkUnitGraphDiff(_) | Operation::PublishWorkflow { .. } => None,
            },
            graph,
            operation,
            status: Status::Pending,
        };
        writer
            .persist(&record, ProposalWrite::Insert)
            .context(SubmissionUnknown(id))?;
        Ok(record.into())
    }

    pub fn list(&self) -> Result<Vec<Proposal>> {
        let mut proposals = self.store.list()?;
        proposals.retain(|proposal| self.matches(proposal));
        proposals.sort_unstable_by_key(|proposal| proposal.id);
        Ok(proposals)
    }

    pub fn review(&self, id: Id) -> Result<Proposal> {
        self.store
            .read(id)?
            .filter(|proposal| self.matches(proposal))
            .with_context(|| {
                format!("proposal {id} was not found for the configured Vault and timezone")
            })
    }

    fn matches(&self, proposal: &Proposal) -> bool {
        *self.binding == proposal.vault && self.timezone == proposal.timezone
    }

    pub fn reject(&self, id: Id) -> Result<()> {
        let mut writer = self.store.lock()?;
        Self::commit_rejection(&mut writer, self.review(id)?)
    }

    /// Reject only the exact record displayed by the caller.
    pub fn reject_reviewed(&self, reviewed: &Proposal) -> Result<()> {
        let mut writer = self.store.lock()?;
        Self::commit_rejection(&mut writer, self.review_for_decision(reviewed)?)
    }

    fn commit_rejection(writer: &mut impl ProposalWriter, mut record: Proposal) -> Result<()> {
        if record.status == Status::Rejected {
            return writer.sync();
        }
        ensure_pending(record.status)?;
        record.status = Status::Rejected;
        writer.persist(&record, ProposalWrite::Replace)
    }

    /// Commit the exact record approved by the caller, or replay an existing receipt.
    pub fn apply(&self, reviewed: &Proposal) -> Result<Vec<Id>> {
        let mut writer = self.store.lock()?;
        let record = self.review(reviewed.id)?;
        if !record.requires_approval()? {
            writer.sync()?;
            return Ok(record.result_ids());
        }
        ensure!(&record == reviewed, "proposal changed during review");
        self.commit_approval(&mut writer, record)
    }

    /// Commit only the exact record displayed and approved by the caller.
    pub fn apply_reviewed(&self, reviewed: &Proposal) -> Result<Vec<Id>> {
        let mut writer = self.store.lock()?;
        let record = self.review_for_decision(reviewed)?;
        ensure!(record.requires_approval()?, "proposal is already applied");
        self.commit_approval(&mut writer, record)
    }

    // Decision callers hold the queue lock across the read and commit.
    fn review_for_decision(&self, reviewed: &Proposal) -> Result<Proposal> {
        self.store
            .read(reviewed.id)?
            .filter(|record| self.matches(record) && record == reviewed)
            .ok_or_else(|| ReviewConflict.into())
    }

    fn commit_approval(
        &self,
        writer: &mut impl ProposalWriter,
        mut record: Proposal,
    ) -> Result<Vec<Id>> {
        record.operation.validate(record.timezone)?;

        if let Operation::PublishWorkflow { draft } = &record.operation {
            record.status = Status::Applying;
            writer.persist(&record, ProposalWrite::Replace)?;
            let revision = WorkflowUseCases::new(self.paths.state_dir())
                .publish_snapshot(draft)
                .context("publishing the reviewed workflow snapshot")?;
            ensure!(
                Some(revision.hash()) == record.workflow_revision.as_deref(),
                "published workflow hash differs from the reviewed snapshot"
            );
            record.status = Status::Applied;
            writer
                .persist(&record, ProposalWrite::Replace)
                .context("workflow published but saving its proposal receipt failed")?;
            return Ok(Vec::new());
        }

        let target = record.operation.target();
        let related_expected = record
            .graph
            .as_ref()
            .map(|graph| &graph.expected_revisions)
            .cloned()
            .unwrap_or_default();
        let revisions = VaultQueries::new(self.root, self.timezone).validate_revision_set(
            record
                .operation
                .target_action()
                .expect("Vault proposals have a target action"),
            target,
            &record.expected_revision,
            &related_expected,
        )?;
        let completion_context = match &record.operation {
            Operation::CompleteWorkUnit { work_unit_id } => Some(
                VaultQueries::new(self.root, self.timezone)
                    .work_unit_completion_context(*work_unit_id)?
                    .context("completion target is no longer a WorkUnit")?,
            ),
            _ => None,
        };
        if matches!(&record.operation, Operation::CreateReminder { .. }) {
            ensure!(
                self.paths.is_default_vault(self.root)?,
                "background reminders are only supported for the default Vault"
            );
        }

        let mut commands = VaultCommands::new(self.root, self.timezone);
        if completion_context.is_some() {
            commands =
                commands.with_completion_origin(self.paths.load_or_create_device_identity()?);
        }

        // An interruption can leave a committed Vault write with no queue receipt.
        // Persist intent before calling Vault and never replay an uncertain write.
        record.status = Status::Applying;
        writer.persist(&record, ProposalWrite::Replace)?;
        match apply_operation(
            &commands,
            &record,
            revisions.target,
            revisions.related,
            completion_context,
        ) {
            Ok(()) => {
                record.status = Status::Applied;
                writer
                    .persist(&record, ProposalWrite::Replace)
                    .context("Vault apply succeeded but saving its receipt failed")?;
                Ok(record.result_ids())
            }
            Err(
                error @ (WriteError::PublishedButNotSynced { .. }
                | WriteError::GraphPublicationUncertain { .. }
                | WriteError::SchedulePublicationUncertain { .. }),
            ) => Err(error).context(
                "proposal outcome is uncertain. Inspect the Vault before submitting a replacement",
            ),
            Err(error) => {
                // Vault guarantees that these errors precede publication.
                record.status = Status::Pending;
                writer
                    .persist(&record, ProposalWrite::Replace)
                    .with_context(|| {
                        format!("{error:#}. Could not return the proposal to pending")
                    })?;
                Err(error.into())
            }
        }
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
}

fn apply_operation(
    commands: &VaultCommands,
    record: &Proposal,
    revision: Revision,
    related_revisions: BTreeMap<Id, Revision>,
    completion_context: Option<WorkUnitCompletionContext>,
) -> Result<(), WriteError> {
    match &record.operation {
        Operation::CaptureTask {
            project_id,
            title,
            body,
        } => {
            commands.capture_task(
                Task {
                    id: record.result_id.expect("validated task proposal"),
                    project_id: *project_id,
                    status: Default::default(),
                    priority: Default::default(),
                    active_period: None,
                    deadline: None,
                    recurrence: None,
                    occurrence: None,
                    tags: Vec::new(),
                },
                title.clone(),
                body.clone(),
                revision,
            )?;
        }
        Operation::TriageInbox {
            inbox_id,
            project_id,
            ..
        } => {
            commands.triage_inbox_entry(*inbox_id, *project_id, revision)?;
        }
        Operation::CompleteWorkUnit { work_unit_id } => {
            let context = completion_context.ok_or_else(|| {
                WriteError::InvalidDocument(anyhow::anyhow!("missing WorkUnit completion context"))
            })?;
            if context.id() != *work_unit_id || context.revision() != &revision {
                return Err(WriteError::InvalidDocument(anyhow::anyhow!(
                    "completion context no longer matches the reviewed WorkUnit"
                )));
            }
            commands
                .complete_work_unit(context, &[], |_, _| Ok(()))
                .map_err(|error| match error {
                    CompleteWorkUnitError::Write(error) => error,
                    CompleteWorkUnitError::InvalidEvidence(error) => {
                        WriteError::InvalidDocument(error)
                    }
                })?;
        }
        Operation::CreateTimeBlock {
            work_unit_id,
            start,
            end,
            availability,
            ..
        } => {
            commands.create_time_block(*work_unit_id, *start, *end, *availability, revision)?;
        }
        Operation::SetDeadline {
            target_id, date, ..
        } => {
            commands.set_deadline(*target_id, Some(Deadline::Date { value: *date }), revision)?;
        }
        Operation::ClearDeadline { target_id, .. } => {
            commands.set_deadline(*target_id, None, revision)?;
        }
        Operation::CreateReminder {
            target_id,
            schedule,
            title,
            body,
            ..
        } => {
            commands.create_reminder(
                record.result_id.expect("validated reminder proposal"),
                Some(*target_id),
                *schedule,
                title.clone(),
                body.clone(),
            )?;
        }
        Operation::WorkUnitGraphDiff(draft) => {
            let diff = record
                .graph
                .as_ref()
                .expect("validated graph review")
                .diff
                .clone();
            commands.apply_work_unit_graph_diff(draft, diff, revision, related_revisions)?;
        }
        Operation::PublishWorkflow { .. } => unreachable!("published before Vault apply"),
    }
    Ok(())
}

fn ensure_pending(status: Status) -> Result<()> {
    match status {
        Status::Pending => Ok(()),
        Status::Applying => {
            bail!(
                "a prior apply has an uncertain outcome. Inspect the Vault before submitting a replacement"
            )
        }
        Status::Applied => bail!("the proposal has already been applied"),
        Status::Rejected => bail!("the proposal has been rejected"),
    }
}
