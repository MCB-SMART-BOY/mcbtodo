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
    Pure,
    RunArtifact,
    WorkspaceRead,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionIdempotency {
    RunStepCommit,
    NoAutomaticReplay,
    EffectReceipt,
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
    pub artifact_media_type: Option<&'static str>,
}

impl ActionDescriptor {
    pub(crate) fn input_ports(&self) -> Ports {
        ports(self.inputs)
    }

    pub(crate) fn output_ports(&self) -> Ports {
        ports(self.outputs)
    }

    fn validate(&self) -> Result<(), WorkflowError> {
        let invalid = |reason| {
            WorkflowError::InvalidDefinition(format!(
                "invalid Action contract `{}@{}`: {reason}",
                self.id, self.version
            ))
        };
        if self.version == 0 || self.implementation.is_empty() {
            return Err(invalid("missing version or implementation identity"));
        }
        if self.input_ports().len() != self.inputs.len()
            || self.output_ports().len() != self.outputs.len()
        {
            return Err(invalid("duplicate input or output port"));
        }
        use ActionCapability::{ProjectRead, RunArtifactWrite, TaskWrite};
        let compatible = match (self.effect, self.idempotency, self.execution) {
            (
                ActionEffect::Pure,
                ActionIdempotency::RunStepCommit,
                ActionExecutionClass::HostResult,
            ) => self.capabilities.is_empty() && self.artifact_media_type.is_none(),
            (
                ActionEffect::WorkspaceRead,
                ActionIdempotency::RunStepCommit,
                ActionExecutionClass::HostResult,
            ) => self.capabilities == [ProjectRead] && self.artifact_media_type.is_none(),
            (
                ActionEffect::RunArtifact,
                ActionIdempotency::RunStepCommit,
                ActionExecutionClass::HostResult,
            ) => self.capabilities == [RunArtifactWrite] && self.artifact_media_type.is_some(),
            (
                ActionEffect::WorkspaceWrite,
                ActionIdempotency::NoAutomaticReplay | ActionIdempotency::EffectReceipt,
                ActionExecutionClass::HostWrite,
            ) => {
                // The v1 approval review understands the project and title
                // of a task creation. Only this write profile is supported.
                self.capabilities == [ProjectRead, TaskWrite, RunArtifactWrite]
                    && self.inputs == TASK_CREATE_V1.inputs
                    && self.artifact_media_type.is_some()
            }
            _ => false,
        };
        if !compatible {
            return Err(invalid(
                "incompatible capabilities, effect, idempotency, execution class or artifact schema",
            ));
        }
        Ok(())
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
            artifact_media_type: self.artifact_media_type.map(str::to_owned),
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
    #[serde(deserialize_with = "Deserialize::deserialize")]
    artifact_media_type: Option<String>,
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
    artifact_media_type: Some("text/markdown"),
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
    artifact_media_type: Some("application/json"),
};

pub const TASK_CREATE_V2: ActionDescriptor = ActionDescriptor {
    version: 2,
    implementation: "mcbtodo.builtin.task.create.v2",
    idempotency: ActionIdempotency::EffectReceipt,
    ..TASK_CREATE_V1
};

pub const TEXT_CONCAT_V1: ActionDescriptor = ActionDescriptor {
    id: "text.concat",
    version: 1,
    implementation: "mcbtodo.builtin.text.concat.v1",
    inputs: &[("left", PortType::String), ("right", PortType::String)],
    outputs: &[("text", PortType::String)],
    capabilities: &[],
    effect: ActionEffect::Pure,
    idempotency: ActionIdempotency::RunStepCommit,
    execution: ActionExecutionClass::HostResult,
    artifact_media_type: None,
};

pub const PROJECT_EXISTS_V1: ActionDescriptor = ActionDescriptor {
    id: "project.exists",
    version: 1,
    implementation: "mcbtodo.builtin.project.exists.v1",
    inputs: &[("project_id", PortType::String)],
    outputs: &[("exists", PortType::Boolean)],
    capabilities: &[ActionCapability::ProjectRead],
    effect: ActionEffect::WorkspaceRead,
    idempotency: ActionIdempotency::RunStepCommit,
    execution: ActionExecutionClass::HostResult,
    artifact_media_type: None,
};

enum ActionVersion {
    Optional,
    Required,
}

// Omitting action_version pins the marked descriptor, never the newest version.
const REGISTERED: &[(ActionDescriptor, ActionVersion)] = &[
    (REPORT_CREATE_V1, ActionVersion::Optional),
    (TASK_CREATE_V1, ActionVersion::Optional),
    (TASK_CREATE_V2, ActionVersion::Required),
    (TEXT_CONCAT_V1, ActionVersion::Required),
    (PROJECT_EXISTS_V1, ActionVersion::Required),
];

pub struct ActionRegistry;

impl ActionRegistry {
    pub fn get(id: &str, version: u32) -> Option<&'static ActionDescriptor> {
        Self::lookup(id, Some(version))
    }

    fn lookup(id: &str, version: Option<u32>) -> Option<&'static ActionDescriptor> {
        REGISTERED.iter().find_map(|(descriptor, requirement)| {
            let matches_version = match version {
                Some(version) => descriptor.version == version,
                None => matches!(requirement, ActionVersion::Optional),
            };
            (descriptor.id == id && matches_version).then_some(descriptor)
        })
    }

    pub(crate) fn resolve(
        id: &str,
        version: Option<u32>,
    ) -> Result<&'static ActionDescriptor, WorkflowError> {
        let descriptor = Self::lookup(id, version).ok_or_else(|| {
            let action = version.map_or_else(|| id.to_owned(), |version| format!("{id}@{version}"));
            WorkflowError::InvalidDefinition(format!("unknown Action `{action}`"))
        })?;
        descriptor.validate()?;
        Ok(descriptor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_action_versions_are_pinned_and_unambiguous() {
        let mut versions = std::collections::BTreeSet::new();
        let mut implicit = std::collections::BTreeSet::new();
        for (descriptor, requirement) in REGISTERED {
            assert!(versions.insert((descriptor.id, descriptor.version)));
            if matches!(requirement, ActionVersion::Optional) {
                assert!(implicit.insert(descriptor.id));
            }
        }
        assert_eq!(
            ActionRegistry::resolve("task.create", None).unwrap(),
            &TASK_CREATE_V1
        );
        assert_eq!(ActionRegistry::get("task.create", 2), Some(&TASK_CREATE_V2));
        assert!(ActionRegistry::resolve("text.concat", None).is_err());
    }

    #[test]
    fn compiler_rejects_inconsistent_registry_contracts() {
        for invalid in [
            ActionDescriptor {
                inputs: &[("title", PortType::String), ("title", PortType::Boolean)],
                ..TASK_CREATE_V1
            },
            ActionDescriptor {
                capabilities: &[ActionCapability::ProjectRead],
                ..TASK_CREATE_V1
            },
            ActionDescriptor {
                effect: ActionEffect::WorkspaceWrite,
                ..REPORT_CREATE_V1
            },
            ActionDescriptor {
                idempotency: ActionIdempotency::RunStepCommit,
                ..TASK_CREATE_V1
            },
            ActionDescriptor {
                execution: ActionExecutionClass::HostResult,
                ..TASK_CREATE_V1
            },
            ActionDescriptor {
                inputs: &[("title", PortType::String)],
                ..TASK_CREATE_V1
            },
            ActionDescriptor {
                artifact_media_type: None,
                ..REPORT_CREATE_V1
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?}");
        }
    }
}
