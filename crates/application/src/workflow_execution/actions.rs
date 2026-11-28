//! Application handlers for built-in workflow Action contracts.

use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono_tz::Tz;
use mcbtodo_domain::Task;
use mcbtodo_vault::WriteError;
use mcbtodo_workflow::{
    NodeJob, NodeOutcome, Scalar,
    action::{
        ActionDescriptor, PROJECT_EXISTS_V1, REPORT_CREATE_V1, TASK_CREATE_V1, TASK_CREATE_V2,
        TEXT_CONCAT_V1,
    },
};
use serde_json::json;
use uuid::Uuid;

use super::{Artifact, JobResult};
use crate::{VaultCommands, VaultQueries};

pub(super) type ResolveVault<'a> = dyn Fn() -> Result<(PathBuf, Tz)> + 'a;
type ExecuteAction = fn(&ResolveVault<'_>, &NodeJob) -> Result<ActionCompletion>;

struct ActionHandler {
    descriptor: ActionDescriptor,
    implementation: ActionImplementation,
}

#[derive(Clone, Copy)]
pub(super) enum ActionImplementation {
    Direct(ExecuteAction),
    TaskEffect,
}

/// An error from a handler means it did not publish an effect. Uncertain
/// writes have their own completion state.
pub(super) enum ActionCompletion {
    Finished(JobResult),
    OutcomeUnknown(&'static str),
}

const HANDLERS: &[ActionHandler] = &[
    ActionHandler {
        descriptor: REPORT_CREATE_V1,
        implementation: ActionImplementation::Direct(report_create_v1),
    },
    ActionHandler {
        descriptor: TASK_CREATE_V1,
        implementation: ActionImplementation::Direct(task_create_v1),
    },
    ActionHandler {
        descriptor: TASK_CREATE_V2,
        implementation: ActionImplementation::TaskEffect,
    },
    ActionHandler {
        descriptor: TEXT_CONCAT_V1,
        implementation: ActionImplementation::Direct(text_concat_v1),
    },
    ActionHandler {
        descriptor: PROJECT_EXISTS_V1,
        implementation: ActionImplementation::Direct(project_exists_v1),
    },
];

pub(super) fn handler_for(descriptor: &ActionDescriptor) -> Option<ActionImplementation> {
    HANDLERS
        .iter()
        .find(|handler| handler.descriptor == *descriptor)
        .map(|handler| handler.implementation)
}

fn report_create_v1(_: &ResolveVault<'_>, job: &NodeJob) -> Result<ActionCompletion> {
    let Some(Scalar::String(summary)) = job.inputs.get("summary") else {
        anyhow::bail!("Invalid report summary");
    };
    Ok(ActionCompletion::Finished(JobResult {
        outcome: NodeOutcome::Succeeded {
            outputs: Default::default(),
        },
        artifact: Some(Artifact {
            media_type: REPORT_CREATE_V1
                .artifact_media_type
                .expect("report publishes an artifact"),
            bytes: summary.as_bytes().to_vec(),
        }),
    }))
}

fn task_create_v1(vault: &ResolveVault<'_>, job: &NodeJob) -> Result<ActionCompletion> {
    let (Some(Scalar::String(project_id)), Some(Scalar::String(title))) =
        (job.inputs.get("project_id"), job.inputs.get("title"))
    else {
        anyhow::bail!("Task action requires a project UUID and a title");
    };
    let project_id = project_id.parse().context("Invalid project UUID")?;
    let (root, timezone) = vault()?;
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
                media_type: TASK_CREATE_V1
                    .artifact_media_type
                    .expect("task creation publishes an artifact"),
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

fn text_concat_v1(_: &ResolveVault<'_>, job: &NodeJob) -> Result<ActionCompletion> {
    let (Some(Scalar::String(left)), Some(Scalar::String(right))) =
        (job.inputs.get("left"), job.inputs.get("right"))
    else {
        anyhow::bail!("Text action requires two strings");
    };
    Ok(ActionCompletion::Finished(JobResult {
        outcome: NodeOutcome::Succeeded {
            outputs: [("text".to_owned(), Scalar::String(format!("{left}{right}")))].into(),
        },
        artifact: None,
    }))
}

fn project_exists_v1(vault: &ResolveVault<'_>, job: &NodeJob) -> Result<ActionCompletion> {
    let Some(Scalar::String(project_id)) = job.inputs.get("project_id") else {
        anyhow::bail!("Project action requires a project UUID");
    };
    let project_id = project_id.parse().context("Invalid project UUID")?;
    let (root, timezone) = vault()?;
    let exists = VaultQueries::new(&root, timezone)
        .project_revision(project_id)?
        .is_some();
    Ok(ActionCompletion::Finished(JobResult {
        outcome: NodeOutcome::Succeeded {
            outputs: [("exists".to_owned(), Scalar::Boolean(exists))].into(),
        },
        artifact: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handlers_require_the_exact_descriptor() {
        for handler in HANDLERS {
            let descriptor = handler.descriptor;
            assert!(handler_for(&descriptor).is_some());
            for mismatched in [
                ActionDescriptor {
                    version: 99,
                    ..descriptor
                },
                ActionDescriptor {
                    implementation: "different",
                    ..descriptor
                },
                ActionDescriptor {
                    inputs: &[("unexpected", mcbtodo_workflow::PortType::Boolean)],
                    ..descriptor
                },
            ] {
                assert!(handler_for(&mismatched).is_none());
            }
        }
    }
}
