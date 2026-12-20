//! Workflow authoring and revision-bound completion of local work units.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use mcbtodo_application::{VaultCommands, WorkflowUseCases, work_unit_completion_context};
use mcbtodo_domain::{EvidenceRef, Id, WorkflowRevisionHash};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_workflow::{SimulationTrace, WorkflowRevision};

use super::{LocalMarkdown, PersistedDocument, Revision, Vault};
use mcbtodo_client::daemon_client;

pub fn validate_draft(paths: &WorkspacePaths, graph: impl AsRef<Path>) -> Result<WorkflowRevision> {
    WorkflowUseCases::new(paths.state_dir()).validate_draft(graph)
}

pub fn simulate_draft(
    paths: &WorkspacePaths,
    graph: impl AsRef<Path>,
    fixture: &str,
) -> Result<SimulationTrace> {
    WorkflowUseCases::new(paths.state_dir()).simulate_draft(graph, fixture)
}

pub fn publish_graph(paths: &WorkspacePaths, graph: impl AsRef<Path>) -> Result<WorkflowRevision> {
    WorkflowUseCases::new(paths.state_dir()).publish_graph(graph)
}

pub fn list_revisions(paths: &WorkspacePaths) -> Result<Vec<String>> {
    WorkflowUseCases::new(paths.state_dir()).list_revisions()
}

impl LocalMarkdown<'_> {
    pub fn complete_work_unit(
        self,
        paths: &WorkspacePaths,
        vault: &Vault,
        unit: Id,
        evidence: &[EvidenceRef],
    ) -> Result<PersistedDocument> {
        let context = work_unit_completion_context(vault, unit)
            .with_context(|| format!("no work unit with ID {unit} in the vault"))?;
        let origin = paths.load_or_create_device_identity()?;
        Ok(VaultCommands::new(self.root, self.zone)
            .with_completion_origin(origin)
            .complete_work_unit(context, evidence, |binding, evidence| {
                validate_evidence(paths, binding, evidence)
            })?)
    }

    pub fn bind_workflow(
        self,
        paths: &WorkspacePaths,
        unit: Id,
        workflow_revision: WorkflowRevisionHash,
        expected_revision: Revision,
    ) -> Result<PersistedDocument> {
        WorkflowUseCases::new(paths.state_dir())
            .load_revision(workflow_revision.as_str())
            .with_context(|| format!("loading published workflow revision {workflow_revision}"))?;
        Ok(VaultCommands::new(self.root, self.zone).bind_workflow(
            unit,
            workflow_revision,
            expected_revision,
        )?)
    }
}

fn validate_evidence(
    paths: &WorkspacePaths,
    binding: Option<&WorkflowRevisionHash>,
    references: &[EvidenceRef],
) -> Result<()> {
    for &EvidenceRef { run_id, step_index } in references {
        if let Some(binding) = binding {
            let run = daemon_client::workflow_run(paths, run_id)
                .with_context(|| format!("inspecting workflow run {run_id}"))?;
            ensure!(
                run.revision == binding.as_str(),
                "workflow run {run_id} uses revision {}, but the work unit is bound to {binding}",
                run.revision
            );
        }
        let step = daemon_client::workflow_step(paths, run_id, step_index)
            .with_context(|| format!("checking workflow run {run_id}, step {step_index}"))?;
        ensure!(
            successful_step_evidence(&step),
            "workflow run {run_id}, step {step_index} is not successful evidence"
        );
    }
    Ok(())
}

fn successful_step_evidence(step: &serde_json::Value) -> bool {
    step.pointer("/trace/status")
        .and_then(serde_json::Value::as_str)
        == Some("succeeded")
}

#[cfg(test)]
mod evidence_tests {
    use serde_json::json;

    use super::successful_step_evidence;

    #[test]
    fn completion_evidence_requires_a_well_formed_successful_step_trace() {
        assert!(successful_step_evidence(
            &json!({"trace": {"status": "succeeded"}})
        ));
        assert!(!successful_step_evidence(
            &json!({"trace": {"status": "failed"}})
        ));
        assert!(!successful_step_evidence(
            &json!({"trace": {"status": "skipped"}})
        ));
        assert!(!successful_step_evidence(&json!({"trace": {}})));
        assert!(!successful_step_evidence(&json!({"trace": "succeeded"})));
        assert!(!successful_step_evidence(&json!({})));
    }
}
