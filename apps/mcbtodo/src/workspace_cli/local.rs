//! The CLI supplies the owner only after the SDK rules out a daemon.
//! The database and its exclusive lock stay here until the pipeline is done.
use anyhow::Result;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_client::workspace::terminal::Execute;
use std::path::Path;

pub(super) fn open(root: &Path) -> Result<Execute> {
    let workspace = Workspace::open(root).map_err(|error| {
        if error.is::<mcbtodo_platform::workspace::manifest::UnknownContract>() {
            error.context(mcbtodo_client::ClientError::Incompatible)
        } else {
            error
        }
    })?;
    let mut owner = Resident::new(workspace, 1)?;
    Ok(Box::new(move |operation| {
        let reply = owner.handle(operation);
        (!owner.uncertain()).then_some(reply)
    }))
}
