//! Host implementations of immutable workflow Action contracts.

use anyhow::{Context, Result};
use mcbtodo_application::{VaultCommands, VaultQueries};
use mcbtodo_domain::Task;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::WriteError;
use mcbtodo_workflow::{
    NodeJob, NodeOutcome, Scalar,
    action::{ActionDescriptor, REPORT_CREATE_V1, TASK_CREATE_V1},
};
use serde_json::json;
use uuid::Uuid;

use super::{Artifact, JobResult};

type ExecuteAction = fn(&WorkspacePaths, &NodeJob) -> Result<ActionCompletion>;

/// An `Err` from the handler means no effect was published. Uncertain writes
/// must return `ActionCompletion::OutcomeUnknown`.
pub(super) struct ActionHandler {
    descriptor: ActionDescriptor,
    pub(super) execute: ExecuteAction,
}

/// The existing host result boundary. A write may have crossed into the Vault
/// even when the daemon has no outcome it can commit.
pub(super) enum ActionCompletion {
    Finished(JobResult),
    OutcomeUnknown(&'static str),
}

const HANDLERS: &[ActionHandler] = &[
    ActionHandler {
        descriptor: REPORT_CREATE_V1,
        execute: report_create_v1,
    },
    ActionHandler {
        descriptor: TASK_CREATE_V1,
        execute: task_create_v1,
    },
];

pub(super) fn handler_for(descriptor: &ActionDescriptor) -> Option<&'static ActionHandler> {
    HANDLERS
        .iter()
        .find(|handler| handler.descriptor == *descriptor)
}

fn report_create_v1(_: &WorkspacePaths, job: &NodeJob) -> Result<ActionCompletion> {
    let Some(Scalar::String(summary)) = job.inputs.get("summary") else {
        anyhow::bail!("Invalid report summary");
    };
    Ok(ActionCompletion::Finished(JobResult {
        outcome: NodeOutcome::Succeeded {
            outputs: Default::default(),
        },
        artifact: Some(Artifact {
            media_type: REPORT_CREATE_V1.artifact_media_type,
            bytes: summary.as_bytes().to_vec(),
        }),
    }))
}

fn task_create_v1(paths: &WorkspacePaths, job: &NodeJob) -> Result<ActionCompletion> {
    let (Some(Scalar::String(project_id)), Some(Scalar::String(title))) =
        (job.inputs.get("project_id"), job.inputs.get("title"))
    else {
        anyhow::bail!("Task action requires a project UUID and a title");
    };
    let project_id = project_id.parse().context("Invalid project UUID")?;
    let timezone = paths.load_config()?.timezone;
    let root = paths.vault_root();
    let expected_revision = VaultQueries::new(&root, timezone)
        .project_revision(project_id)?
        .context("Task action project is missing")?;
    let id = Uuid::new_v4();
    let result = VaultCommands::new(&root, timezone).capture_task(
        Task::new(id, project_id),
        title.clone(),
        String::new(),
        expected_revision,
    );
    Ok(match result {
        Ok(_) => ActionCompletion::Finished(JobResult {
            outcome: NodeOutcome::Succeeded {
                outputs: Default::default(),
            },
            artifact: Some(Artifact {
                media_type: TASK_CREATE_V1.artifact_media_type,
                bytes: json!({"task_id": id, "project_id": project_id})
                    .to_string()
                    .into_bytes(),
            }),
        }),
        Err(WriteError::PublishedButNotSynced { .. }) => ActionCompletion::OutcomeUnknown(
            "Vault publication may have completed but durability is uncertain",
        ),
        Err(error) => ActionCompletion::Finished(JobResult {
            outcome: NodeOutcome::Failed {
                message: error.to_string().chars().take(1024).collect(),
            },
            artifact: None,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handlers_require_the_exact_descriptor() {
        for descriptor in [REPORT_CREATE_V1, TASK_CREATE_V1] {
            assert!(handler_for(&descriptor).is_some());
            for mismatched in [
                ActionDescriptor {
                    version: 2,
                    ..descriptor
                },
                ActionDescriptor {
                    implementation: "different",
                    ..descriptor
                },
                ActionDescriptor {
                    inputs: &[],
                    ..descriptor
                },
            ] {
                assert!(handler_for(&mismatched).is_none());
            }
        }
    }
}
