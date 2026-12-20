//! The CLI supplies the owner only after the SDK rules out a daemon.
//! The database and its exclusive lock stay here until the pipeline is done.
use anyhow::Result;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_client::workspace::LocalOwner;
use mcbtodo_domain::workspace::service::{Command, Reply};
use std::path::Path;

struct Owner(Resident);

pub(super) fn open(root: &Path) -> Result<Box<dyn LocalOwner>> {
    Ok(Box::new(Owner(Resident::new(Workspace::open(root)?, 1)?)))
}

impl LocalOwner for Owner {
    fn handle(&mut self, operation: Command) -> Result<Reply> {
        self.0.handle(operation)
    }
    fn uncertain(&self) -> bool {
        self.0.uncertain()
    }
}
