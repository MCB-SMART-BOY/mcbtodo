//! The CLI supplies the owner only after the SDK rules out a daemon.
//! The database and its exclusive lock stay here until the pipeline is done.
use anyhow::Result;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_client::workspace::terminal::Execute;
use std::path::Path;

pub(super) fn open(root: &Path) -> Result<Execute> {
    let mut owner = Resident::new(Workspace::open(root)?, 1)?;
    Ok(Box::new(move |operation| {
        let reply = owner.handle(operation);
        (!owner.uncertain()).then_some(reply)
    }))
}
