//! Offline exchange of selected native Markdown records. The package supplies
//! UUIDs and revisions; the Vault alone resolves paths and validates writes.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use mcbtodo_domain::{Id, WorkItem};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Kind, Revision, Vault, VaultStore,
    document::{self, Metadata},
    entries,
    persistence::{open_directory, sync_directory, try_lock},
};

const SCHEMA: &str = "mcbtodo.logical-sync/v1";
const MAX_ITEMS: usize = 128;
pub const MAX_PACKAGE_BYTES: usize = 8 * 1024 * 1024;
/// Inactive staging and displaced directories are excluded from backup.
pub const STAGE_PREFIX: &str = ".mcbtodo-logical-sync-";

/// A validated logical package, constructed only by decoding or exporting.
pub struct Package(PackageV1);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageV1 {
    schema: String,
    /// The recipient resolves these UUIDs against its own Project documents.
    project_refs: Vec<Id>,
    work_items: Vec<WorkItemRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkItemRecord {
    id: Id,
    /// None authorizes creation only. An exact match to `revision` is a no-op.
    base_revision: Option<String>,
    revision: String,
    markdown: String,
}

impl Package {
    /// Decode a bounded v1 package and validate its incoming Markdown and closure.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_PACKAGE_BYTES,
            "logical sync package exceeds 8 MiB"
        );
        #[derive(Deserialize)]
        struct Header {
            schema: String,
        }
        let header: Header =
            serde_json::from_slice(bytes).context("reading logical sync package version")?;
        ensure!(
            header.schema == SCHEMA,
            "unsupported logical sync schema {}",
            header.schema
        );
        let package: PackageV1 =
            serde_json::from_slice(bytes).context("decoding logical sync package")?;
        package.validate()?;
        Ok(Self(package))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(&self.0)?;
        bytes.push(b'\n');
        ensure!(
            bytes.len() <= MAX_PACKAGE_BYTES,
            "logical sync package exceeds 8 MiB"
        );
        Ok(bytes)
    }

    pub fn export(
        root: &Path,
        timezone: Tz,
        selected: &BTreeSet<Id>,
        base: Option<&Self>,
    ) -> Result<Self> {
        ensure!(
            (1..=MAX_ITEMS).contains(&selected.len()),
            "select 1–{MAX_ITEMS} native WorkItem UUIDs"
        );
        let vault = Vault::load(root, timezone)?;
        let baseline: BTreeMap<_, _> = base
            .into_iter()
            .flat_map(|base| &base.0.work_items)
            .map(|row| (row.id, &row.revision))
            .collect();
        let mut work_items = Vec::new();
        let mut project_refs = BTreeSet::new();
        let mut source_bytes = 0;
        for &id in selected {
            let item = vault.work_item(id).with_context(|| {
                if vault.revision(id).is_some() {
                    format!("unsupported logical sync object {id}; only native WorkItems can be selected")
                } else {
                    format!("unknown WorkItem {id}")
                }
            })?;
            for required in work_item_refs(&item.data) {
                ensure!(
                    vault.work_item(required).is_some(),
                    "WorkItem {id} has an unsupported non-native reference {required}"
                );
                ensure!(
                    selected.contains(&required),
                    "WorkItem {id} requires explicitly selecting native reference {required}"
                );
            }
            project_refs.extend(item.data.project_id);
            let revision = vault.revision(id).expect("loaded WorkItem revision");
            source_bytes += revision.source_bytes().len();
            ensure!(
                source_bytes <= MAX_PACKAGE_BYTES,
                "logical sync package exceeds 8 MiB"
            );
            work_items.push(WorkItemRecord {
                id,
                base_revision: baseline.get(&id).map(|&revision| revision.clone()),
                revision: revision.digest(),
                markdown: revision.source_bytes().to_owned(),
            });
        }
        let package = PackageV1 {
            schema: SCHEMA.to_owned(),
            project_refs: project_refs.into_iter().collect(),
            work_items,
        };
        package.validate()?;
        Ok(Self(package))
    }
}

impl PackageV1 {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == SCHEMA,
            "unsupported logical sync schema {}",
            self.schema
        );
        ensure!(
            (1..=MAX_ITEMS).contains(&self.work_items.len()),
            "logical sync package must contain 1–{MAX_ITEMS} WorkItems"
        );
        ensure!(
            self.work_items
                .windows(2)
                .all(|pair| pair[0].id < pair[1].id),
            "logical sync WorkItems must have unique UUIDs in ascending order"
        );
        let ids: BTreeSet<_> = self.work_items.iter().map(|row| row.id).collect();
        let mut projects = BTreeSet::new();
        for row in &self.work_items {
            ensure!(
                row.base_revision.as_deref().is_none_or(is_revision)
                    && digest(row.markdown.as_bytes()) == row.revision,
                "invalid revision for logical sync WorkItem {}",
                row.id
            );
            let (_, metadata) = document::parse(&row.markdown)
                .with_context(|| format!("parsing logical sync WorkItem {}", row.id))?;
            let Metadata::WorkItem(item) = metadata else {
                bail!(
                    "unsupported Markdown schema for logical sync WorkItem {}",
                    row.id
                );
            };
            ensure!(
                item.id == row.id,
                "logical sync Markdown UUID mismatch for {}",
                row.id
            );
            ensure!(
                is_supported(&item),
                "WorkItem {} has unsupported Workflow Binding or Evidence",
                row.id
            );
            for required in work_item_refs(&item) {
                ensure!(
                    ids.contains(&required),
                    "WorkItem {} has missing native reference {required}",
                    row.id
                );
            }
            projects.extend(item.project_id);
        }
        ensure!(
            projects.iter().eq(&self.project_refs)
                && self.project_refs.iter().all(|id| !ids.contains(id)),
            "Project references must exactly match the WorkItems' distinct Project UUIDs in ascending order"
        );
        Ok(())
    }
}

fn is_supported(item: &WorkItem) -> bool {
    item.workflow_revision.is_none() && item.evidence.is_empty()
}

fn work_item_refs(item: &WorkItem) -> impl Iterator<Item = Id> + '_ {
    item.parent_id
        .into_iter()
        .chain(item.depends_on.iter().copied())
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn is_revision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Serialize)]
pub struct Preview {
    schema: &'static str,
    package_digest: String,
    projects: Vec<ProjectCheck>,
    work_items: Vec<WorkItemCheck>,
    problems: Vec<String>,
    /// Authorizes convergence to exactly this package against the reviewed
    /// Project revisions. Each WorkItem must still be at base or desired.
    confirmation: Option<String>,
}

impl Preview {
    pub fn confirmation(&self) -> Option<&str> {
        self.confirmation.as_deref()
    }
}

#[derive(Serialize)]
struct ProjectCheck {
    id: Id,
    revision: Option<String>,
}

#[derive(Serialize)]
struct WorkItemCheck {
    id: Id,
    base_revision: Option<String>,
    revision: String,
    observed_revision: Option<String>,
    disposition: Disposition,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    Create,
    Update,
    Unchanged,
    StaleRevision,
    UuidCollision,
    DestinationOccupied,
    UnsupportedDestination,
}

impl Disposition {
    fn changes(self) -> bool {
        matches!(self, Self::Create | Self::Update)
    }
}

struct Plan<'a> {
    preview: Preview,
    writes: Vec<Write<'a>>,
}

impl Plan<'_> {
    fn confirm(&self, confirmation: &str) -> Result<()> {
        if self.preview.confirmation() != Some(confirmation) {
            bail!(
                "logical sync confirmation is stale, mismatched or blocked; review a new preview\n{}",
                serde_json::to_string(&self.preview)?
            );
        }
        Ok(())
    }
}

#[cfg_attr(not(unix), allow(dead_code))] // unsupported publication uses only the count
struct Write<'a> {
    /// Existing paths come from the validated Vault, new paths from the UUID.
    name: OsString,
    record: &'a WorkItemRecord,
    replace: bool,
}

fn build_plan<'a>(root: &Path, vault: &Vault, package: &'a Package) -> Result<Plan<'a>> {
    let Package(package) = package;
    let dir = root.join("work-items");
    let paths = entries(&dir)?;
    let package_digest = digest(&serde_json::to_vec(package)?);
    let mut problems = Vec::new();
    let mut overlay = BTreeMap::new();
    let mut writes = Vec::new();
    let projects: Vec<_> = package
        .project_refs
        .iter()
        .map(|&id| {
            let revision = vault
                .projects
                .get(&id)
                .and_then(|_| vault.revision(id))
                .map(Revision::digest);
            if revision.is_none() {
                problems.push(format!(
                    "missing Project reference {id} (a local Project with this UUID is required)"
                ));
            }
            ProjectCheck { id, revision }
        })
        .collect();
    let mut work_items = Vec::new();
    let mut conflicts = false;
    for row in &package.work_items {
        let observed = vault.revision(row.id).map(Revision::digest);
        let native = vault.work_item(row.id);
        let name = native.map_or_else(
            || OsString::from(format!("{}.md", row.id)),
            |doc| {
                doc.path
                    .file_name()
                    .expect("loaded WorkItem filename")
                    .into()
            },
        );
        let occupied = paths.iter().any(|entry| {
            entry.file_name().is_some_and(|entry| {
                entry.eq_ignore_ascii_case(&name) && (entry != name || native.is_none())
            })
        });
        let disposition = match (observed.as_deref(), native) {
            (Some(_), None) => Disposition::UuidCollision,
            (_, Some(doc))
                if doc.path.parent() != Some(dir.as_path()) || !is_supported(&doc.data) =>
            {
                Disposition::UnsupportedDestination
            }
            _ if occupied => Disposition::DestinationOccupied,
            (Some(observed), _) if observed == row.revision => Disposition::Unchanged,
            (Some(observed), _) if Some(observed) == row.base_revision.as_deref() => {
                Disposition::Update
            }
            (None, _) if row.base_revision.is_none() => Disposition::Create,
            _ => Disposition::StaleRevision,
        };
        if disposition.changes() {
            overlay.insert(
                dir.join(&name),
                (Kind::WorkItem, Some(row.markdown.clone())),
            );
            writes.push(Write {
                name,
                record: row,
                replace: disposition == Disposition::Update,
            });
        } else if disposition != Disposition::Unchanged {
            conflicts = true;
        }
        work_items.push(WorkItemCheck {
            id: row.id,
            base_revision: row.base_revision.clone(),
            revision: row.revision.clone(),
            observed_revision: observed,
            disposition,
        });
    }
    if !writes.is_empty() {
        for path in &paths {
            if !fs::symlink_metadata(path)?.is_file() {
                problems.push(format!("unsupported non-regular entry {}", path.display()));
            }
        }
        if !conflicts
            && problems.is_empty()
            && let Err(error) = Vault::load_documents(root, &overlay)
                .and_then(|(docs, _)| docs.build(vault.timezone(), vault.vault_id.clone()))
        {
            problems.push(format!("invalid projected Vault: {error:#}"));
        }
    }
    let confirmation = if !conflicts && problems.is_empty() {
        Some(digest(&serde_json::to_vec(&(
            "mcbtodo.logical-sync-confirmation/v1",
            root,
            vault.timezone(),
            &package_digest,
            &projects,
        ))?))
    } else {
        None
    };
    Ok(Plan {
        preview: Preview {
            schema: "mcbtodo.logical-sync-preview/v1",
            package_digest,
            projects,
            work_items,
            problems,
            confirmation,
        },
        writes,
    })
}

#[derive(Serialize)]
pub struct Applied {
    schema: &'static str,
    package_digest: String,
    published: usize,
    unchanged: usize,
}

impl VaultStore {
    /// Inspect and validate the destination without taking a writer lock or
    /// opening any local runtime database.
    pub fn preview_logical_sync(&self, package: &Package) -> Result<Preview> {
        let root = self.root.canonicalize()?;
        let vault = Vault::load(&root, self.timezone)?;
        Ok(build_plan(&root, &vault, package)?.preview)
    }

    pub fn apply_logical_sync(&self, package: &Package, confirmation: &str) -> Result<Applied> {
        self.apply_logical_sync_with(package, confirmation, |_| Ok(()))
    }

    fn apply_logical_sync_with(
        &self,
        package: &Package,
        confirmation: &str,
        mut checkpoint: impl FnMut(Checkpoint) -> Result<()>,
    ) -> Result<Applied> {
        ensure!(
            is_revision(confirmation),
            "provide the confirmation digest from the logical sync preview"
        );
        // Reject an unconfirmed plan without creating the lock file. The second
        // check under lock is authoritative and may see a newer snapshot.
        {
            let root = self.root.canonicalize()?;
            let vault = Vault::load(&root, self.timezone)?;
            build_plan(&root, &vault, package)?.confirm(confirmation)?;
        }
        checkpoint(Checkpoint::Reviewed)?;
        let (root, _lock) = self.lock_canonical_root(try_lock)?;
        let vault = crate::coverage::load(&root, self.timezone)?;
        let plan = build_plan(&root, &vault, package)?;
        plan.confirm(confirmation)?;
        if plan.writes.is_empty() {
            // Also settles a retry after an exchange whose final sync failed.
            sync_directory(open_directory(&root)?)?;
        } else {
            publish(&root, &plan.writes, &mut checkpoint, || {
                let current = crate::coverage::load(&root, self.timezone)?;
                ensure!(
                    current.has_same_documents(&vault),
                    "Vault documents changed while staging logical sync; review a new preview"
                );
                Ok(())
            })?;
        }
        Ok(Applied {
            schema: "mcbtodo.logical-sync-applied/v1",
            package_digest: plan.preview.package_digest,
            published: plan.writes.len(),
            unchanged: package.0.work_items.len() - plan.writes.len(),
        })
    }
}

#[derive(PartialEq, Eq)]
enum Checkpoint {
    Reviewed,
    #[cfg(unix)]
    Staged,
    #[cfg(unix)]
    Exchanged,
}

#[cfg(unix)]
#[derive(PartialEq, Eq)]
struct FlatDirectory {
    identity: (u64, u64),
    mode: u32,
    files: BTreeMap<std::ffi::OsString, (u64, u64)>,
}

#[cfg(unix)]
impl FlatDirectory {
    fn read(dir: &Path) -> Result<Option<Self>> {
        use std::os::unix::fs::MetadataExt;

        let Some(metadata) = directory_metadata(dir)? else {
            return Ok(None);
        };
        let mut files = BTreeMap::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file = fs::symlink_metadata(entry.path())?;
            ensure!(
                file.is_file(),
                "expected regular file at {}",
                entry.path().display()
            );
            files.insert(entry.file_name(), (file.dev(), file.ino()));
        }
        Ok(Some(Self {
            identity: (metadata.dev(), metadata.ino()),
            mode: metadata.mode(),
            files,
        }))
    }
}

#[cfg(unix)]
fn publish(
    root: &Path,
    writes: &[Write<'_>],
    checkpoint: &mut impl FnMut(Checkpoint) -> Result<()>,
    verify: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    use crate::persistence::{exchange_directories, rename_directory_noclobber, stage};

    let destination = root.join("work-items");
    let root_dir = open_directory(root)?;
    let before = FlatDirectory::read(&destination)?;
    let staging = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempdir_in(root)?;
    let mut retained = BTreeMap::new();
    let changes: BTreeSet<_> = writes.iter().map(|write| write.name.as_os_str()).collect();
    if let Some(before) = &before {
        for (name, identity) in &before.files {
            if !changes.contains(name.as_os_str()) {
                fs::hard_link(destination.join(name), staging.path().join(name))?;
                retained.insert(name.clone(), *identity);
            }
        }
    }
    for write in writes {
        let permissions = if write.replace {
            Some(fs::symlink_metadata(destination.join(&write.name))?.permissions())
        } else {
            None
        };
        stage(staging.path(), &write.record.markdown, permissions)?
            .persist_noclobber(staging.path().join(&write.name))?;
    }
    let staged =
        FlatDirectory::read(staging.path())?.context("missing logical sync staging directory")?;
    ensure!(
        retained
            .iter()
            .all(|(name, identity)| staged.files.get(name) == Some(identity)),
        "WorkItem directory changed while staging logical sync"
    );
    if let Some(before) = &before {
        fs::set_permissions(staging.path(), fs::Permissions::from_mode(before.mode))?;
    }
    sync_directory(open_directory(staging.path())?)?;
    checkpoint(Checkpoint::Staged)?;
    verify()?;
    ensure!(
        FlatDirectory::read(&destination)? == before,
        "WorkItem directory changed while staging logical sync"
    );
    if before.is_some() {
        exchange_directories(staging.path(), &destination)
    } else {
        rename_directory_noclobber(staging.path(), &destination)
    }
    .context("publishing logical sync WorkItem directory")?;

    let finish = (|| {
        checkpoint(Checkpoint::Exchanged)?;
        sync_directory(root_dir)?;
        ensure!(
            FlatDirectory::read(staging.path())? == before,
            "displaced WorkItem directory changed during publication"
        );
        Ok(())
    })();
    if let Err(error) = finish {
        let mut message =
            "logical sync publication unconfirmed; retry the same package and confirmation"
                .to_owned();
        if before.is_some() {
            message.push_str(&format!(
                ", displaced directory retained at {}",
                staging.keep().display()
            ));
        }
        return Err(error).context(message);
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::process::Command;

    use super::*;

    const ITEMS: [Id; 2] = [Id::from_u128(1), Id::from_u128(2)];

    fn fixture(root: &Path) -> Result<(VaultStore, Package)> {
        for id in ITEMS {
            let dir = root.join("work-items");
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join(format!("{id}.md")),
                document::render(
                    "mcbtodo.work-item/v2",
                    &WorkItem::new(id),
                    "Synthetic source",
                    "Text\n",
                )?
                .0,
            )?;
        }
        let zone = chrono_tz::Asia::Shanghai;
        Ok((
            VaultStore::new(root, zone),
            Package::export(root, zone, &ITEMS.into(), None)?,
        ))
    }

    fn assert_rows(root: &Path, package: &Package, present: bool) -> Result<()> {
        let vault = Vault::load(root, chrono_tz::Asia::Shanghai)?;
        let rows: Vec<_> = package
            .0
            .work_items
            .iter()
            .map(|row| vault.revision(row.id).map(Revision::digest))
            .collect();
        eprintln!("restart {} revisions={rows:?}", root.display());
        for (observed, record) in rows.iter().zip(&package.0.work_items) {
            assert_eq!(observed.as_ref(), present.then_some(&record.revision));
        }
        Ok(())
    }

    #[test]
    fn under_lock_recheck_rejects_an_intervening_writer() -> Result<()> {
        let source = tempfile::tempdir()?;
        let (_, package) = fixture(source.path())?;
        let target = tempfile::tempdir()?;
        let root = target.path();
        let store = VaultStore::new(root, chrono_tz::Asia::Shanghai);
        let preview = store.preview_logical_sync(&package)?;
        let confirmation = preview.confirmation().unwrap();
        let held = try_lock(root)?;
        let error = store
            .apply_logical_sync(&package, confirmation)
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("locking"));
        assert!(Vault::load(root, chrono_tz::Asia::Shanghai).is_err());
        drop(held);
        assert_rows(root, &package, false)?;

        let first = root.join(format!("work-items/{}.md", ITEMS[0]));
        let (alternate, _) = document::render(
            "mcbtodo.work-item/v2",
            &WorkItem::new(ITEMS[0]),
            "Intervening writer",
            "Other text\n",
        )?;
        let error = store
            .apply_logical_sync_with(&package, confirmation, |point| {
                assert!(point == Checkpoint::Reviewed);
                let _writer = try_lock(root)?;
                fs::create_dir(root.join("work-items"))?;
                fs::write(&first, &alternate)?;
                Ok(())
            })
            .err()
            .unwrap();
        let error = format!("{error:#}");
        eprintln!("{error}");
        assert!(error.contains("stale_revision"));
        assert_eq!(fs::read_to_string(first)?, alternate);
        assert!(!root.join(format!("work-items/{}.md", ITEMS[1])).exists());
        Ok(())
    }

    #[test]
    fn crash_child() -> Result<()> {
        let (Some(control), Some(target)) = (
            std::env::var_os("MCBTODO_SYNC_FAULT_CONTROL"),
            std::env::var_os("MCBTODO_SYNC_FAULT_TARGET"),
        ) else {
            return Ok(());
        };
        let control = Path::new(&control);
        let package = Package::decode(&fs::read(control.join("package.json"))?)?;
        let confirm = fs::read_to_string(control.join("confirm"))?;
        let phase = fs::read_to_string(control.join("phase"))?;
        let store = VaultStore::new(Path::new(&target), chrono_tz::Asia::Shanghai);
        store.apply_logical_sync_with(&package, &confirm, |point| {
            if (phase == "staged" && point == Checkpoint::Staged)
                || (phase == "exchanged" && point == Checkpoint::Exchanged)
            {
                // Process exit skips destructors, so the parent sees real
                // filesystem state with the stage/displaced directory intact.
                std::process::exit(97);
            }
            Ok(())
        })?;
        bail!("requested fault checkpoint was not reached")
    }

    #[test]
    fn interrupted_publication_is_all_or_none_on_restart() -> Result<()> {
        let source = tempfile::tempdir()?;
        let (_, package) = fixture(source.path())?;
        let control = tempfile::tempdir()?;
        let bytes = package.encode()?;
        eprintln!(
            "crash package bytes={} sha256={}",
            bytes.len(),
            digest(&bytes)
        );
        fs::write(control.path().join("package.json"), bytes)?;
        for (phase, present) in [("staged", false), ("exchanged", true)] {
            let target = tempfile::tempdir()?;
            let root = target.path();
            let dir = root.join("work-items");
            fs::create_dir(&dir)?;
            fs::write(dir.join("keep.txt"), "Retained\n")?;
            let generation = DirectoryGeneration::open(&dir)?;
            let store = VaultStore::new(root, chrono_tz::Asia::Shanghai);
            let preview = store.preview_logical_sync(&package)?;
            let confirmation = preview.confirmation().unwrap();
            fs::write(control.path().join("confirm"), confirmation)?;
            fs::write(control.path().join("phase"), phase)?;

            let mut child = Command::new(std::env::current_exe()?);
            child
                .args(["--exact", "logical_sync::tests::crash_child", "--nocapture"])
                .env("MCBTODO_SYNC_FAULT_CONTROL", control.path())
                .env("MCBTODO_SYNC_FAULT_TARGET", root);
            let output = child.output()?;
            eprintln!(
                "{child:?}\nphase={phase} exit={:?} stderr={}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.status.code(), Some(97));
            assert_eq!(generation.is_current(&dir)?, !present);
            assert_rows(root, &package, present)?;
            assert_eq!(fs::read(dir.join("keep.txt"))?, b"Retained\n");
            assert!(fs::read_dir(root)?.any(|entry| {
                entry.is_ok_and(|e| e.file_name().to_string_lossy().starts_with(STAGE_PREFIX))
            }));

            let retry = store.apply_logical_sync(&package, confirmation)?;
            eprintln!("retry {}", serde_json::to_string(&retry)?);
            assert_eq!(retry.published, if present { 0 } else { ITEMS.len() });
            assert_rows(root, &package, true)?;
        }
        Ok(())
    }
}

#[cfg(not(unix))]
fn publish(
    _root: &Path,
    _writes: &[Write<'_>],
    _checkpoint: &mut impl FnMut(Checkpoint) -> Result<()>,
    _verify: impl FnOnce() -> Result<()>,
) -> Result<()> {
    bail!("atomic logical sync publication is unsupported on this platform")
}

#[cfg(unix)]
fn directory_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("examining {}", path.display())),
    };
    ensure!(
        metadata.is_dir(),
        "expected directory at {}",
        path.display()
    );
    Ok(Some(metadata))
}

/// Pin the directory inode while the normal loader reads its paths. An
/// exchange during the load forces a retry instead of returning mixed rows.
pub(super) struct DirectoryGeneration {
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    original: Option<fs::File>,
}

impl DirectoryGeneration {
    pub(super) fn open(path: &Path) -> Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        {
            use rustix::{
                fs::{Mode, OFlags, open},
                io::Errno,
            };
            let original = match open(
                path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => Some(fs::File::from(fd)),
                Err(Errno::NOENT) => None,
                Err(error) => {
                    return Err(error).with_context(|| format!("opening {}", path.display()));
                }
            };
            Ok(Self { original })
        }
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        {
            let _ = path;
            Ok(Self {})
        }
    }

    pub(super) fn is_current(&self, path: &Path) -> Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        {
            use std::os::unix::fs::MetadataExt;

            let previous = self.original.as_ref().map(fs::File::metadata).transpose()?;
            let identity = |metadata: fs::Metadata| (metadata.dev(), metadata.ino());
            Ok(previous.map(identity) == directory_metadata(path)?.map(identity))
        }
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        {
            let _ = path;
            Ok(true)
        }
    }
}
