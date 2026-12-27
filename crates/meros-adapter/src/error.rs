//! Adapter errors and projection v1 diagnostic codes used by the prototype.

use std::fmt;

use meros::{MerosError, relations::ReconcileError};

/// Stable projection contract diagnostic codes returned by this adapter.
pub mod codes {
    pub const UNSUPPORTED_CONTRACT_VERSION: &str = "unsupported_contract_version";
    pub const UNSUPPORTED_KIND: &str = "unsupported_kind";
    pub const INVALID_MANIFEST: &str = "invalid_manifest";
    pub const INVALID_RECORD: &str = "invalid_record";
    pub const DUPLICATE_EXTERNAL_ID: &str = "duplicate_external_id";
    pub const DANGLING_REF: &str = "dangling_ref";
    pub const INVALID_REFERENCE: &str = "invalid_reference";
    pub const SNAPSHOT_DIGEST_MISMATCH: &str = "snapshot_digest_mismatch";

    /// Adapter-local code for a failure reported by Meros.
    pub const MEROS_STORE_ERROR: &str = "meros_store_error";
    /// Consumer-local code for querying before any generation is published.
    pub const NO_GENERATION: &str = "no_generation";
    /// Consumer-local code for a dependency cycle found by the graph query.
    pub const DEPENDENCY_CYCLE: &str = "dependency_cycle";
    /// Consumer-local code for an unknown work-unit business UUID query.
    pub const UNKNOWN_ENTITY: &str = "unknown_entity";
    /// Consumer-local code when one consumer receives a different vault_id.
    pub const VAULT_ID_MISMATCH: &str = "vault_id_mismatch";
    /// Consumer-local code for an injected mid-build failure.
    pub const INJECTED_BUILD_FAILURE: &str = "injected_build_failure";
}

/// Error returned by the prototype adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// A projection contract diagnostic with a stable code.
    Contract {
        code: &'static str,
        message: String,
    },
    /// An error reported by Meros while staging or querying the store.
    Meros(MerosError),
    Relation(ReconcileError),
}

impl AdapterError {
    pub fn contract(code: &'static str, message: impl Into<String>) -> Self {
        Self::Contract {
            code,
            message: message.into(),
        }
    }

    /// Stable diagnostic code for both contract and Meros failures.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Contract { code, .. } => code,
            Self::Relation(
                ReconcileError::DuplicateTarget { .. } | ReconcileError::ParallelEdges { .. },
            ) => codes::INVALID_REFERENCE,
            Self::Meros(_) | Self::Relation(_) => codes::MEROS_STORE_ERROR,
        }
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contract { code, message } => write!(formatter, "{code}: {message}"),
            Self::Relation(error) => write!(formatter, "{}: {error}", self.code()),
            Self::Meros(error) => write!(formatter, "{}: {error}", codes::MEROS_STORE_ERROR),
        }
    }
}

impl std::error::Error for AdapterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Meros(e) => Some(e),
            Self::Relation(e) => Some(e),
            Self::Contract { .. } => None,
        }
    }
}

impl From<MerosError> for AdapterError {
    fn from(error: MerosError) -> Self {
        Self::Meros(error)
    }
}

impl From<ReconcileError> for AdapterError {
    fn from(error: ReconcileError) -> Self {
        match error {
            ReconcileError::Store(error) => error.into(),
            error => Self::Relation(error),
        }
    }
}

/// Result alias used by the adapter public API.
pub type Result<T> = std::result::Result<T, AdapterError>;
