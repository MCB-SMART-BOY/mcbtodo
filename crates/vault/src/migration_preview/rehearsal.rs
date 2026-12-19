//! Offline cutover. The real Vault is never renamed, initialized or opened for writing.
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use mcbtodo_domain::Id;
use mcbtodo_storage_sqlite::workspace_references::{self, WorkspaceAudit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{UNIT_SCHEMA, WorkItemMigrationPreview};
use crate::{
    Vault, coverage, document,
    projection::{VAULT_METADATA_FILE, acquire_existing_read_lock},
};

mod verify;
use verify::Verified;

#[derive(Serialize)]
pub struct WorkItemRehearsal {
    schema: &'static str,
    pub blocked: bool,
    preview: WorkItemMigrationPreview,
    workspace_audit: Option<WorkspaceAudit>,
    /// Present only after successful re-read, switch and rollback.
    verified: Option<Verified>,
    switched: bool,
    rolled_back: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Metadata {
    schema: String,
    vault_id: String,
}

impl Vault {
    /// Run on a stopped Vault and, optionally, an offline device state directory.
    pub fn rehearse_work_item_migration(
        root: &Path,
        timezone: Tz,
        workspace: Option<&Path>,
    ) -> Result<WorkItemRehearsal> {
        Self::rehearse_work_item_migration_with(root, timezone, workspace, |_, _, _| Ok(()))
    }

    /// The host can check device records it owns (for example pending proposals)
    /// against exactly the same v1 documents before switching the scratch copy.
    pub fn rehearse_work_item_migration_with(
        root: &Path,
        timezone: Tz,
        workspace: Option<&Path>,
        check: impl FnOnce(&Vault, &Path, &mut WorkspaceAudit) -> Result<()>,
    ) -> Result<WorkItemRehearsal> {
        let root = root.canonicalize()?;
        let lock = acquire_existing_read_lock(&root)?;
        let original = inventory(&root, None)?;
        let (vault, targets, identity) = coverage::preview_input(&root, timezone)?;
        let preview = vault.migration_preview(&root, targets, identity)?;
        let workspace_audit = if let Some(dir) = workspace {
            let mut audit = workspace_references::audit(
                dir,
                vault.units.values().map(|doc| &doc.data),
                vault
                    .tasks
                    .values()
                    .map(|doc| (doc.data.id, doc.data.project_id)),
                vault.reminders.keys().copied(),
                &preview.completion_journal,
            )?;
            check(&vault, dir, &mut audit)?;
            if audit.proposals.is_none() {
                audit.unverified.push("proposals".into());
            }
            Some(audit)
        } else {
            None
        };
        let blocked = preview.blocked
            || workspace_audit
                .as_ref()
                .is_some_and(|audit| !audit.blockers.is_empty());
        let verified = if blocked {
            None
        } else {
            Some(vault.rehearse(&root, &original, &preview)?)
        };
        ensure!(
            inventory(&root, None)? == original,
            "Vault changed during migration rehearsal"
        );
        crate::projection::verify_read_lock(&root, lock.as_ref())?;
        Ok(WorkItemRehearsal {
            schema: "mcbtodo.work-item-migration-rehearsal/v1",
            blocked,
            preview,
            workspace_audit,
            verified,
            switched: !blocked,
            rolled_back: !blocked,
        })
    }

    fn rehearse(
        &self,
        root: &Path,
        original: &Inventory,
        preview: &WorkItemMigrationPreview,
    ) -> Result<Verified> {
        let scratch = std::env::temp_dir().canonicalize()?;
        ensure!(
            !scratch.starts_with(root),
            "rehearsal scratch directory must be outside the Vault"
        );
        let mut builder = tempfile::Builder::new();
        builder.prefix("mcbtodo-rehearsal-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let temp = builder.tempdir_in(scratch)?;
        let active = temp.path().join("active");
        let staged = temp.path().join("staged");
        ensure!(
            inventory(root, Some(&active))? == *original,
            "Vault changed while copying"
        );
        let mut expected = inventory(&active, Some(&staged))?;
        ensure!(expected == *original, "v1 backup differs from source");
        let metadata = Metadata {
            schema: "mcbtodo.vault/v2".into(),
            vault_id: preview
                .vault_id
                .clone()
                .unwrap_or_else(|| Id::new_v4().to_string()),
        };
        self.build_candidate(root, &staged, preview, &metadata, &mut expected)?;
        let validate = |directory: &Path| {
            ensure!(
                inventory(directory, None)? == expected,
                "candidate file inventory differs"
            );
            self.verify_candidate(root, directory, preview, &metadata)
        };
        validate(&staged).context("validating staged WorkItems")?;
        let result = switch_and_restore(&active, &staged, |directory| {
            validate(directory).context("reopening switched WorkItems")
        });
        ensure!(
            inventory(&active, None)? == *original,
            "v1 rollback changed files"
        );
        let restored = Self::preview_work_item_migration(&active, self.timezone)?;
        ensure!(
            serde_json::to_vec(&restored)? == serde_json::to_vec(preview)?,
            "v1 rollback changed semantics"
        );
        result
    }

    fn build_candidate(
        &self,
        root: &Path,
        staged: &Path,
        preview: &WorkItemMigrationPreview,
        metadata: &Metadata,
        expected: &mut Inventory,
    ) -> Result<()> {
        if !preview.items.is_empty() && !expected.contains_key(Path::new("work-items")) {
            fs::create_dir(staged.join("work-items"))?;
            expected.insert("work-items".into(), None);
        }
        for row in &preview.items {
            let source = self.revisions[&row.id].source_bytes();
            let next = document::migrate_header(
                source,
                row.proposed.schema,
                row.source.schema == UNIT_SCHEMA,
            )?;
            let path = Path::new(&row.proposed.path);
            let mut file = File::create_new(staged.join(path))?;
            io::Write::write_all(&mut file, next.as_bytes())?;
            expected.insert(
                path.to_owned(),
                Some(Sha256::digest(next.as_bytes()).into()),
            );
            fs::remove_file(staged.join(&row.source.path))?;
            expected.remove(Path::new(&row.source.path));
        }
        for (id, schema) in self
            .reminders
            .keys()
            .map(|id| (id, "mcbtodo.reminder/v2"))
            .chain(self.inbox.keys().map(|id| (id, "mcbtodo.inbox-entry/v2")))
        {
            let path = self.source(*id).context("missing source path")?;
            let next = document::migrate_header(self.revisions[id].source_bytes(), schema, false)?;
            let relative = path.strip_prefix(root)?;
            fs::write(staged.join(relative), &next)?;
            expected.insert(
                relative.into(),
                Some(Sha256::digest(next.as_bytes()).into()),
            );
        }
        let bytes = serde_json::to_vec(metadata)?;
        fs::write(staged.join(VAULT_METADATA_FILE), &bytes)?;
        expected.insert(
            VAULT_METADATA_FILE.into(),
            Some(Sha256::digest(&bytes).into()),
        );
        Ok(())
    }
}

// Both directories live in one private temp directory. No writers are admitted.
// Restore the old directory even if publication or the v2 reader fails.
fn switch_and_restore<T>(
    active: &Path,
    staged: &Path,
    verify: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let backup = active.with_file_name("v1");
    fs::rename(active, &backup)?;
    let result = match fs::rename(staged, active) {
        Ok(()) => {
            let result = verify(active);
            fs::rename(active, staged)?;
            result
        }
        Err(error) => Err(error.into()),
    };
    fs::rename(backup, active)?;
    result
}

// Include non-business notes, attachments, empty directories and the original
// SQLite files. Never traverse internal links or import a staged graph update.
type Inventory = BTreeMap<PathBuf, Option<[u8; 32]>>;

fn inventory(root: &Path, copy: Option<&Path>) -> Result<Inventory> {
    let mut entries = BTreeMap::new();
    if let Some(destination) = copy {
        fs::create_dir(destination)?;
    }
    let mut directories = vec![root.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.file_name().is_some_and(crate::workspace_marker) {
                return Err(crate::workspace_boundary(&path));
            }
            let relative = path.strip_prefix(root)?;
            let file_type = entry.file_type()?;
            ensure!(
                file_type.is_dir() || file_type.is_file(),
                "unsupported file {}",
                path.display()
            );
            if file_type.is_dir() {
                ensure!(
                    !(relative.components().count() == 3
                        && relative.starts_with("projects")
                        && entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(crate::GRAPH_STAGE_PREFIX)),
                    "resolve staged graph writes before rehearsal"
                );
                if let Some(destination) = copy {
                    fs::create_dir(destination.join(relative))?;
                }
                entries.insert(relative.to_owned(), None);
                directories.push(path);
            } else {
                let mut file = File::open(&path)?;

                if let Some(destination) = copy {
                    let mut output = File::create_new(destination.join(relative))?;
                    io::copy(&mut file, &mut output)?;
                    file = File::open(destination.join(relative))?;
                }
                let mut hash = Sha256::new();
                let mut buffer = [0; 8192];
                loop {
                    let n = io::Read::read(&mut file, &mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    hash.update(&buffer[..n]);
                }
                entries.insert(relative.to_owned(), Some(hash.finalize().into()));
            }
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_stage_and_failed_reopen_both_restore_the_old_directory() -> Result<()> {
        let scratch = tempfile::tempdir()?;
        let active = scratch.path().join("active");
        let staged = scratch.path().join("staged");
        fs::create_dir(&active)?;
        fs::write(active.join("old"), "original")?;
        assert!(switch_and_restore(&active, &staged, |_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(active.join("old"))?, "original");
        fs::create_dir(&staged)?;
        fs::write(staged.join("new"), "candidate")?;
        let result: Result<()> = switch_and_restore(&active, &staged, |dir| {
            assert_eq!(fs::read_to_string(dir.join("new"))?, "candidate");
            anyhow::bail!("reader failed after switch");
        });
        assert_eq!(
            result.unwrap_err().to_string(),
            "reader failed after switch"
        );
        assert_eq!(fs::read_to_string(active.join("old"))?, "original");
        assert!(!active.join("new").exists());
        Ok(())
    }
}
