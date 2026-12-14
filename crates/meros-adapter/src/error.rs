//! Adapter errors and projection v1 diagnostic codes used by the prototype.

use std::fmt;

use meros_core::MerosError;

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

    /// Adapter-local code for a failure reported by meros-core.
    pub const MEROS_STORE_ERROR: &str = "meros_store_error";
}

/// Error returned by the prototype adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// A projection contract diagnostic with a stable code.
    Contract { code: &'static str, message: String },
    /// An error reported by meros-core while staging or querying the store.
    Meros(MerosError),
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
            Self::Meros(_) => codes::MEROS_STORE_ERROR,
        }
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contract { code, message } => write!(formatter, "{code}: {message}"),
            Self::Meros(error) => write!(formatter, "{}: {error}", codes::MEROS_STORE_ERROR),
        }
    }
}

impl std::error::Error for AdapterError {}

impl From<MerosError> for AdapterError {
    fn from(error: MerosError) -> Self {
        Self::Meros(error)
    }
}

/// Result alias used by the adapter public API.
pub type Result<T> = std::result::Result<T, AdapterError>;
