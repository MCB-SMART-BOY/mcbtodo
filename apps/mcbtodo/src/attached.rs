//! Same pinned workspace, projections, caller checks and durable decisions as
//! the Linux service. Only the verified desktop has the other pipe endpoints.
use anyhow::{Result, ensure};
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::workspace::service::{FailureCode, FailureReason};
use std::path::Path;

pub(super) fn run(root: &Path) -> Result<()> {
    ensure!(
        std::env::var_os("MCB_SESSION").is_none() && root.is_absolute(),
        "workspace owner required"
    );
    let root = root.canonicalize()?;
    let workspace = Workspace::open(&root)?;
    let identity = (workspace.head().root, workspace.head().epoch);
    let mut resident = Resident::new(workspace, 64)?;
    mcbtodo_client::serve_attached(&root, identity, |caller, operation| {
        let result = resident.handle_as(caller, operation);
        if resident.uncertain() {
            return None;
        }
        Some(result.map_err(|e| {
            (
                e.downcast_ref::<FailureCode>().copied(),
                e.downcast_ref::<FailureReason>().copied(),
            )
        }))
    })?;
    Ok(())
}
