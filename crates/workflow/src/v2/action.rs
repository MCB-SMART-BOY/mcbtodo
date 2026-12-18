//! Versioned typed Action contracts and publication/execution integration seams for Workflow v2.
//!
//! Kept completely separate from `crate::action` so legacy v1 implicit/explicit
//! Action descriptors and publication digests remain byte-identical.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::v2::{
    codec::{CodecError, encode_canonical},
    types::{SchemaRegistry, Type, TypeError, Value, ValueBudget, validate_value},
};

pub const WORK_QUERY_V1_ID: &str = "work.query";
pub const WORK_QUERY_V1_VERSION: u32 = 1;
pub const WORK_QUERY_V1_IMPLEMENTATION: &str = "mcbtodo.builtin.work.query.v1";
pub const WORK_QUERY_V1_MAX_ITEMS: usize = 50;
pub const WORK_QUERY_V1_MAX_PAGE_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2ActionCapability {
    WorkspaceRead,
    WorkspaceWrite,
    RunArtifactWrite,
    ProcessExecution,
    NetworkRead,
    NetworkWrite,
    UserNotification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2ActionEffect {
    Pure,
    RunArtifactWrite,
    WorkspaceRead,
    WorkspaceWrite,
    ProcessExecution,
    NetworkRead,
    NetworkWrite,
    UserNotification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2ActionIdempotency {
    PureReplay,
    SnapshotReplay,
    RunStepCommit,
    EffectReceipt,
    NoAutomaticReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2ActionExecutionClass {
    HostRead,
    HostResult,
    HostWrite,
}

/// Immutable typed contract for a built-in Workflow v2 Action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ActionDescriptor {
    pub id: String,
    pub version: u32,
    pub implementation: String,
    pub inputs: BTreeMap<String, Type>,
    pub outputs: BTreeMap<String, Type>,
    pub capabilities: Vec<V2ActionCapability>,
    pub effect: V2ActionEffect,
    pub idempotency: V2ActionIdempotency,
    pub execution: V2ActionExecutionClass,
    pub max_items: Option<usize>,
    pub max_page_bytes: Option<usize>,
    pub artifact_media_type: Option<String>,
}

/// Locked publication manifest entry for a v2 Action, including deterministic descriptor
/// and schema closure digests for `task_43ff5085a901` publication envelopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ActionBinding {
    pub descriptor: V2ActionDescriptor,
    pub input_schema_digests: BTreeMap<String, String>,
    pub output_schema_digests: BTreeMap<String, String>,
    pub descriptor_digest: String,
}

/// Validated typed output returned by a v2 Action execution boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V2ActionOutput {
    pub outputs: BTreeMap<String, Value>,
    pub canonical_bytes: BTreeMap<String, Vec<u8>>,
    pub output_digests: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum V2ActionError {
    #[error("unknown v2 Action `{id}@{version}`")]
    UnknownAction { id: String, version: u32 },
    #[error("invalid v2 Action contract `{action}`: {detail}")]
    InvalidContract { action: String, detail: String },
    #[error("Action `{action}` requires capability `{capability:?}` which was not granted")]
    MissingCapability {
        action: String,
        capability: V2ActionCapability,
    },
    #[error("Action `{action}` missing required input port `{port}`")]
    MissingInputPort { action: String, port: String },
    #[error("Action `{action}` received unknown input port `{port}`")]
    UnknownInputPort { action: String, port: String },
    #[error("Action `{action}` missing required output port `{port}`")]
    MissingOutputPort { action: String, port: String },
    #[error("Action `{action}` produced unknown output port `{port}`")]
    UnknownOutputPort { action: String, port: String },
    #[error("Action `{action}` query rejected: {detail}")]
    QueryRejected { action: String, detail: String },
    #[error("Action `{action}` budget exceeded: {detail}")]
    BudgetExceeded { action: String, detail: String },
    #[error("Action `{action}` snapshot mismatch: {detail}")]
    SnapshotMismatch { action: String, detail: String },
    #[error(transparent)]
    Type(#[from] TypeError),
    #[error(transparent)]
    Codec(#[from] CodecError),
}

impl V2ActionDescriptor {
    pub fn key(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    pub fn validate(&self, schemas: &SchemaRegistry) -> Result<(), V2ActionError> {
        let invalid = |detail: &str| V2ActionError::InvalidContract {
            action: self.key(),
            detail: detail.to_owned(),
        };
        if self.id.is_empty() || self.version == 0 || self.implementation.is_empty() {
            return Err(invalid("missing id, version, or implementation"));
        }
        for ty in self.inputs.values().chain(self.outputs.values()) {
            schemas.validate_type(ty)?;
        }
        let compatible = match (self.effect, self.idempotency, self.execution) {
            (
                V2ActionEffect::Pure,
                V2ActionIdempotency::PureReplay | V2ActionIdempotency::RunStepCommit,
                V2ActionExecutionClass::HostResult,
            ) => self.capabilities.is_empty() && self.artifact_media_type.is_none(),
            (
                V2ActionEffect::WorkspaceRead,
                V2ActionIdempotency::SnapshotReplay,
                V2ActionExecutionClass::HostRead,
            ) => {
                self.capabilities == [V2ActionCapability::WorkspaceRead]
                    && self.artifact_media_type.is_none()
            }
            (
                V2ActionEffect::RunArtifactWrite,
                V2ActionIdempotency::RunStepCommit,
                V2ActionExecutionClass::HostResult,
            ) => {
                self.capabilities == [V2ActionCapability::RunArtifactWrite]
                    && self.artifact_media_type.is_some()
            }
            (
                V2ActionEffect::WorkspaceWrite,
                V2ActionIdempotency::EffectReceipt | V2ActionIdempotency::NoAutomaticReplay,
                V2ActionExecutionClass::HostWrite,
            ) => self
                .capabilities
                .contains(&V2ActionCapability::WorkspaceWrite),
            _ => false,
        };
        if !compatible {
            return Err(invalid(
                "incompatible capabilities, effect, idempotency, execution class, or artifact schema",
            ));
        }
        Ok(())
    }

    /// Produces the locked publication manifest binding and its SHA-256 digest.
    pub fn binding(&self, schemas: &SchemaRegistry) -> Result<V2ActionBinding, V2ActionError> {
        self.validate(schemas)?;
        let mut input_schema_digests = BTreeMap::new();
        for (port, ty) in &self.inputs {
            input_schema_digests.insert(port.clone(), schemas.type_closure_digest(ty)?);
        }
        let mut output_schema_digests = BTreeMap::new();
        for (port, ty) in &self.outputs {
            output_schema_digests.insert(port.clone(), schemas.type_closure_digest(ty)?);
        }
        let canonical = serde_json::to_vec(&(self, &input_schema_digests, &output_schema_digests))
            .expect("v2 action binding serializes canonically");
        let descriptor_digest = hex::encode(Sha256::digest(canonical));
        Ok(V2ActionBinding {
            descriptor: self.clone(),
            input_schema_digests,
            output_schema_digests,
            descriptor_digest,
        })
    }

    /// Checks that every required capability is present in the granted capability set.
    pub fn check_capabilities(&self, granted: &[V2ActionCapability]) -> Result<(), V2ActionError> {
        for &required in &self.capabilities {
            if !granted.contains(&required) {
                return Err(V2ActionError::MissingCapability {
                    action: self.key(),
                    capability: required,
                });
            }
        }
        Ok(())
    }

    /// Validates explicit typed inputs at the instance boundary.
    pub fn validate_inputs(
        &self,
        inputs: &BTreeMap<String, Value>,
        schemas: &SchemaRegistry,
        budget: &ValueBudget,
    ) -> Result<(), V2ActionError> {
        for port in inputs.keys() {
            if !self.inputs.contains_key(port) {
                return Err(V2ActionError::UnknownInputPort {
                    action: self.key(),
                    port: port.clone(),
                });
            }
        }
        for (port, expected) in &self.inputs {
            let Some(val) = inputs.get(port) else {
                return Err(V2ActionError::MissingInputPort {
                    action: self.key(),
                    port: port.clone(),
                });
            };
            validate_value(val, expected, schemas, budget)?;
        }
        Ok(())
    }

    /// Validates and canonically encodes typed outputs at the instance boundary.
    pub fn finalize_outputs(
        &self,
        outputs: BTreeMap<String, Value>,
        schemas: &SchemaRegistry,
        budget: &ValueBudget,
    ) -> Result<V2ActionOutput, V2ActionError> {
        for port in outputs.keys() {
            if !self.outputs.contains_key(port) {
                return Err(V2ActionError::UnknownOutputPort {
                    action: self.key(),
                    port: port.clone(),
                });
            }
        }
        let mut canonical_bytes = BTreeMap::new();
        let mut output_digests = BTreeMap::new();
        for (port, expected) in &self.outputs {
            let Some(val) = outputs.get(port) else {
                return Err(V2ActionError::MissingOutputPort {
                    action: self.key(),
                    port: port.clone(),
                });
            };
            let bytes = encode_canonical(val, expected, schemas, budget)?;
            let digest = hex::encode(Sha256::digest(&bytes));
            canonical_bytes.insert(port.clone(), bytes);
            output_digests.insert(port.clone(), digest);
        }
        Ok(V2ActionOutput {
            outputs,
            canonical_bytes,
            output_digests,
        })
    }
}

/// Built-in typed Action registry for Workflow v2.
#[derive(Debug, Clone)]
pub struct V2ActionRegistry {
    descriptors: BTreeMap<(String, u32), V2ActionDescriptor>,
}

impl V2ActionRegistry {
    pub fn builtin(schemas: &SchemaRegistry) -> Self {
        let mut registry = Self {
            descriptors: BTreeMap::new(),
        };
        let work_query = work_query_v1_descriptor();
        work_query
            .validate(schemas)
            .expect("built-in work.query@1 contract must be valid");
        registry
            .descriptors
            .insert((work_query.id.clone(), work_query.version), work_query);
        registry
    }

    pub fn get(&self, id: &str, version: u32) -> Option<&V2ActionDescriptor> {
        self.descriptors.get(&(id.to_owned(), version))
    }

    pub fn resolve(
        &self,
        id: &str,
        version: u32,
        schemas: &SchemaRegistry,
    ) -> Result<&V2ActionDescriptor, V2ActionError> {
        let descriptor = self
            .get(id, version)
            .ok_or_else(|| V2ActionError::UnknownAction {
                id: id.to_owned(),
                version,
            })?;
        descriptor.validate(schemas)?;
        Ok(descriptor)
    }
}

/// Returns the immutable descriptor for `work.query@1`.
pub fn work_query_v1_descriptor() -> V2ActionDescriptor {
    V2ActionDescriptor {
        id: WORK_QUERY_V1_ID.to_owned(),
        version: WORK_QUERY_V1_VERSION,
        implementation: WORK_QUERY_V1_IMPLEMENTATION.to_owned(),
        inputs: BTreeMap::from([
            ("query".to_owned(), Type::record("WorkQuery", 1)),
            ("as_of".to_owned(), Type::Instant),
            ("timezone".to_owned(), Type::String),
        ]),
        outputs: BTreeMap::from([("page".to_owned(), Type::record("QueryPage", 1))]),
        capabilities: vec![V2ActionCapability::WorkspaceRead],
        effect: V2ActionEffect::WorkspaceRead,
        idempotency: V2ActionIdempotency::SnapshotReplay,
        execution: V2ActionExecutionClass::HostRead,
        max_items: Some(WORK_QUERY_V1_MAX_ITEMS),
        max_page_bytes: Some(WORK_QUERY_V1_MAX_PAGE_BYTES),
        artifact_media_type: None,
    }
}
