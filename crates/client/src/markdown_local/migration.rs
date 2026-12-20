use std::path::Path;

use anyhow::Result;
use mcbtodo_application::VaultQueries;
use mcbtodo_vault::{
    ReviewedMigrationPreview, VaultCoverage, WorkItemMigrationPreview, WorkItemRehearsal,
};

use super::{LocalMarkdown, Vault};

impl LocalMarkdown<'_> {
    pub fn coverage(self) -> Result<VaultCoverage> {
        Vault::coverage(self.root, self.zone)
    }

    pub fn preview_work_item_migration(self) -> Result<WorkItemMigrationPreview> {
        Vault::preview_work_item_migration(self.root, self.zone)
    }

    pub fn rehearse_work_item_migration(
        self,
        workspace: Option<&Path>,
    ) -> Result<WorkItemRehearsal> {
        Vault::rehearse_work_item_migration_with(
            self.root,
            self.zone,
            workspace,
            |vault, state, audit| {
                #[cfg(unix)]
                {
                    audit.proposals = crate::proposal::audit_work_item_migration(
                        state,
                        vault,
                        &mut audit.blockers,
                    )?;
                }
                #[cfg(not(unix))]
                let _ = (vault, state, audit);
                Ok(())
            },
        )
    }

    pub fn preview_reviewed_work_item_migration(self) -> Result<ReviewedMigrationPreview> {
        VaultQueries::new(self.root, self.zone).preview_reviewed_work_item_migration()
    }
}

#[cfg(unix)]
mod write {
    use std::{collections::BTreeSet, fs::File, path::Path};

    use anyhow::{Context, Result};
    use mcbtodo_application::{VaultCommands, WorkflowUseCases};
    use mcbtodo_domain::{Id, WorkItem};
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_vault::{MigrationResult, ReviewedWorkItemMigration, migration_revisions};

    use super::LocalMarkdown;
    use crate::proposal::{ProposalSnapshot, lock_for_snapshot};

    // Acquire in the same order as backup. Keep both guards until publication
    // (or recovery) has completed, including after the validation callback.
    struct MigrationGuard<'a> {
        paths: &'a WorkspacePaths,
        proposals: ProposalSnapshot,
        _owner: File,
    }

    impl<'a> MigrationGuard<'a> {
        fn lock(paths: &'a WorkspacePaths) -> Result<Self> {
            let owner = paths.lock_daemon_state()?;
            Ok(Self {
                paths,
                proposals: lock_for_snapshot(paths)?,
                _owner: owner,
            })
        }

        fn verify(&self, root: &Path, items: &[WorkItem]) -> Result<()> {
            let default = self.paths.is_default_vault(root)?;
            self.proposals.check_work_item_migration(
                root,
                default,
                &items.iter().map(|item| item.id).collect(),
            )?;
            let store = WorkflowUseCases::new(self.paths.state_dir());
            for hash in migration_revisions(self.paths, default, items)? {
                store
                    .load_revision(&hash)
                    .with_context(|| format!("verifying published Workflow revision {hash}"))?;
            }
            Ok(())
        }
    }

    impl LocalMarkdown<'_> {
        pub fn apply_work_item_migration(
            self,
            paths: &WorkspacePaths,
            reviewed: ReviewedWorkItemMigration,
            selected: &BTreeSet<Id>,
        ) -> Result<MigrationResult> {
            let guard = MigrationGuard::lock(paths)?;
            VaultCommands::new(self.root, self.zone).apply_work_item_migration(
                reviewed,
                selected,
                |root, items| guard.verify(root, items),
            )
        }

        pub fn recover_work_item_migration(
            self,
            paths: &WorkspacePaths,
            transaction: Id,
            rollback: bool,
        ) -> Result<MigrationResult> {
            let guard = MigrationGuard::lock(paths)?;
            VaultCommands::new(self.root, self.zone).recover_work_item_migration(
                transaction,
                rollback,
                |root, items| guard.verify(root, items),
            )
        }
    }
}
