//! Built-in Action contracts used by the compiler, publication and host.

use serde::{Deserialize, Serialize};

use crate::{PortType, WorkflowError, definition::Ports};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionCapability {
    RunArtifactWrite,
    ProjectRead,
    TaskWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionEffect {
    RunArtifact,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionIdempotency {
    RunStepCommit,
    NoAutomaticReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionExecutionClass {
    HostResult,
    HostWrite,
}

/// The immutable contract for one implementation of a built-in Action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionDescriptor {
    pub id: &'static str,
    pub version: u32,
    pub implementation: &'static str,
    pub inputs: &'static [(&'static str, PortType)],
    pub outputs: &'static [(&'static str, PortType)],
    pub capabilities: &'static [ActionCapability],
    pub effect: ActionEffect,
    pub idempotency: ActionIdempotency,
    pub execution: ActionExecutionClass,
    pub artifact_media_type: &'static str,
}

impl ActionDescriptor {
    pub(crate) fn input_ports(&self) -> Ports {
        ports(self.inputs)
    }

    pub(crate) fn output_ports(&self) -> Ports {
        ports(self.outputs)
    }

    pub(crate) fn binding(&self) -> ActionBinding {
        ActionBinding {
            id: self.id.to_owned(),
            version: self.version,
            implementation: self.implementation.to_owned(),
            inputs: self.input_ports(),
            outputs: self.output_ports(),
            capabilities: self.capabilities.to_vec(),
            effect: self.effect,
            idempotency: self.idempotency,
            execution: self.execution,
            artifact_media_type: self.artifact_media_type.to_owned(),
        }
    }
}

fn ports(schema: &[(&str, PortType)]) -> Ports {
    schema
        .iter()
        .map(|&(name, kind)| (name.to_owned(), kind))
        .collect()
}

/// Full contract covered by a publication's content hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActionBinding {
    id: String,
    version: u32,
    implementation: String,
    #[serde(deserialize_with = "crate::serde_util::unique_map")]
    inputs: Ports,
    #[serde(deserialize_with = "crate::serde_util::unique_map")]
    outputs: Ports,
    capabilities: Vec<ActionCapability>,
    effect: ActionEffect,
    idempotency: ActionIdempotency,
    execution: ActionExecutionClass,
    artifact_media_type: String,
}

pub const REPORT_CREATE_V1: ActionDescriptor = ActionDescriptor {
    id: "report.create",
    version: 1,
    implementation: "mcbtodo.builtin.report.create.v1",
    inputs: &[("summary", PortType::String)],
    outputs: &[],
    capabilities: &[ActionCapability::RunArtifactWrite],
    effect: ActionEffect::RunArtifact,
    idempotency: ActionIdempotency::RunStepCommit,
    execution: ActionExecutionClass::HostResult,
    artifact_media_type: "text/markdown",
};

pub const TASK_CREATE_V1: ActionDescriptor = ActionDescriptor {
    id: "task.create",
    version: 1,
    implementation: "mcbtodo.builtin.task.create.v1",
    inputs: &[
        ("project_id", PortType::String),
        ("title", PortType::String),
    ],
    outputs: &[],
    capabilities: &[
        ActionCapability::ProjectRead,
        ActionCapability::TaskWrite,
        ActionCapability::RunArtifactWrite,
    ],
    effect: ActionEffect::WorkspaceWrite,
    idempotency: ActionIdempotency::NoAutomaticReplay,
    execution: ActionExecutionClass::HostWrite,
    artifact_media_type: "application/json",
};

// Frozen implicit bindings of mcbtodo.workflow-revision/v1. Adding versions to
// the registry must never change this list or the contracts it references.
const LEGACY_V1: &[ActionDescriptor] = &[REPORT_CREATE_V1, TASK_CREATE_V1];
const REGISTERED: &[ActionDescriptor] = &[REPORT_CREATE_V1, TASK_CREATE_V1];

pub struct ActionRegistry;

impl ActionRegistry {
    pub fn get(id: &str, version: u32) -> Option<&'static ActionDescriptor> {
        REGISTERED
            .iter()
            .find(|descriptor| descriptor.id == id && descriptor.version == version)
    }

    pub(crate) fn resolve(
        id: &str,
        version: Option<u32>,
    ) -> Result<&'static ActionDescriptor, WorkflowError> {
        match version {
            None => LEGACY_V1.iter().find(|descriptor| descriptor.id == id),
            Some(version) => Self::get(id, version),
        }
        .ok_or_else(|| {
            let action = version.map_or_else(|| id.to_owned(), |version| format!("{id}@{version}"));
            WorkflowError::InvalidDefinition(format!("unknown Action `{action}`"))
        })
    }
}
