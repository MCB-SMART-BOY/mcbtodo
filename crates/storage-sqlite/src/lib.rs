//! SQLite adapters for mcbtodo.
//!
//! Connections remain private to their stores. The daemon owns the workflow,
//! focus and notification stores. Vault owns the completion journal and its lock.

pub mod completion_journal;
#[cfg(unix)]
pub mod focus;
mod new_database;
#[cfg(unix)]
pub mod run_store;
#[cfg(unix)]
mod schema_version;
#[cfg(any(unix, windows))]
mod standalone;
pub mod workspace_references;
#[cfg(unix)]
pub mod workspace_snapshot;

#[cfg(any(unix, windows))]
pub mod workspace;
