//! A backup has no writable root marker. SQLite carries the only inventory
//! of accepted revisions. User files have a separate, inert inventory.
mod files;
mod upgrade;
pub use upgrade::Upgraded;

use super::*;
use files::{Directory, Fingerprint, Inventory, create, private_dir, sync_dir};
use mcbtodo_platform::workspace::manifest::supports_backup_upgrade;
use serde::Deserialize;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use tempfile::Builder;

const DATABASE: &str = "workspace.sqlite3";
const INVENTORY: &str = "files.jsonl";
const FORMAT: &str = "mcbtodo.workspace.backup";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupInfo {
    format: String,
    contract: String,
    pub cursor: Cursor,
    /// Includes accepted no-op decisions that do not advance the cursor.
    pub seal: String,
    database: Fingerprint,
    pub revisions: usize,
    pub objects: usize,
    pub object_bytes: u64,
    files: Inventory,
}

#[derive(Debug, Serialize)]
pub struct Restored {
    pub snapshot: BackupInfo,
    pub head: Cursor,
}

/// Reuse the opening pass over unique history objects. No temporary copy of
/// a complete revision is held in memory, even for a large resource.
struct Capture<'a> {
    output: &'a Path,
    objects: usize,
    bytes: u64,
}

impl<'a> Capture<'a> {
    fn new(output: &'a Path) -> Result<Self> {
        content::initialize(output)?;
        Ok(Self {
            output,
            objects: 0,
            bytes: 0,
        })
    }

    fn copy(&mut self, control: &Path, hash: &str, len: u64) -> Result<()> {
        ensure!(address(hash), "invalid resource address");
        let mut out = create(&self.output.join("objects/sha256").join(hash))?;
        content::load(control, hash, len, &mut out)?;
        out.sync_all()?;
        self.objects += 1;
        self.bytes += len;
        Ok(())
    }

    fn finish(self, ws: &Workspace) -> Result<BackupInfo> {
        let root = ws.control.parent().context("missing workspace root")?;
        Directory::private(&ws.control)?.check_control()?;
        sync_dir(&self.output.join("objects/sha256"))?;
        let db = self.output.join(DATABASE);
        ws.store.snapshot(&db)?;
        let database =
            Fingerprint::read(Directory::private(self.output)?.file(DATABASE)?, io::sink())?;
        let drafts = self.output.join("files");
        private_dir(&drafts)?;
        let files = Directory::workspace(root)?.capture(&drafts, &self.output.join(INVENTORY))?;
        ws.check()?;
        let info = BackupInfo {
            format: FORMAT.into(),
            contract: contract().into(),
            cursor: ws.head().clone(),
            seal: ws.store.seal().to_owned(),
            database,
            revisions: ws.revisions.len(),
            objects: self.objects,
            object_bytes: self.bytes,
            files,
        };
        write_file(
            &self.output.join(BACKUP_MANIFEST),
            &serde_json::to_vec(&info)?,
        )?;
        Ok(info)
    }
}

fn address(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Workspace {
    /// Preferred offline entry point. Fold copying into the normal verification
    /// of immutable resources instead of hashing all history twice.
    pub fn backup_root(root: &Path, destination: &Path) -> Result<BackupInfo> {
        let source = root.canonicalize()?;
        stage(&source, Some(destination), |output| {
            let mut capture = Capture::new(output)?;
            let (ws, _) = Self::open_with(&source, |dir, hash, len| capture.copy(dir, hash, len))?;
            capture.finish(&ws)
        })
    }

    /// A running owner has already loaded the history. Read the bytes anew
    /// because a cached digest cannot establish that a blob is still present.
    pub fn backup(&self, destination: &Path) -> Result<BackupInfo> {
        self.check()?;
        ensure!(!self.content_fault.get(), "repair and reopen before backup");
        let root = self.control.parent().context("missing workspace root")?;
        stage(root, Some(destination), |output| {
            let mut capture = Capture::new(output)?;
            let mut copied = BTreeSet::new();
            for revision in self.revisions.values() {
                if copied.insert(&revision.hash) {
                    capture.copy(&self.control, &revision.hash, revision.len)?;
                }
            }
            capture.finish(self)
        })
    }

    /// Exercise the same database recovery and epoch transition on a private
    /// copy. Verify immutable bytes without duplicating the user's payload.
    pub fn verify_backup(source: &Path) -> Result<BackupInfo> {
        Ok(restore(source, None, None)?.snapshot)
    }

    /// Restore to a new path. Never reopen the backup itself through SQLite.
    pub fn restore(source: &Path, destination: &Path) -> Result<Restored> {
        restore(source, Some(destination), None)
    }
    pub fn restore_as(source: &Path, destination: &Path, manager: Id) -> Result<Restored> {
        restore(source, Some(destination), Some(manager))
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut output = create(path)?;
    output.write_all(bytes)?;
    output.sync_all()?;
    Ok(())
}

fn restore(source: &Path, destination: Option<&Path>, manager: Option<Id>) -> Result<Restored> {
    let archive = Directory::private(source)?;
    archive.expect(&[BACKUP_MANIFEST, DATABASE, "objects", "files", INVENTORY])?;
    let mut bytes = Vec::new();
    archive
        .file(BACKUP_MANIFEST)?
        .take(4097)
        .read_to_end(&mut bytes)?;
    let info: BackupInfo = serde_json::from_slice(&bytes).context("reading workspace backup")?;
    let convert = supports_backup_upgrade(&info.contract);
    ensure!(
        info.format == FORMAT
            && (info.contract == contract() || convert)
            && bytes == serde_json::to_vec(&info)?,
        "unexpected workspace backup format or contract"
    );
    let objects = archive.dir("objects")?;
    objects.expect(&["sha256"])?;
    let blobs = objects.dir("sha256")?;
    let drafts = archive.dir("files")?;
    stage(source, destination, |root| {
        // This directory has a reserved, unpublished name until the original
        // epoch and session credentials have been retired transactionally.
        let control = root.with_file_name("candidate");
        private_dir(&control)?;
        let owner = OwnerLock::acquire(&control)?;
        let mut db = create(&control.join(DATABASE))?;
        ensure!(
            Fingerprint::read(archive.file(DATABASE)?, &mut db)? == info.database,
            "workspace backup database digest mismatch"
        );
        db.sync_all()?;
        drop(db);
        let (expected, seal) = if convert {
            Store::upgrade_backup(&control, &owner, &info.contract, &info.cursor, &info.seal)?
        } else {
            Store::install_snapshot(&control, &owner, &info.cursor, &info.seal)?;
            (info.cursor.clone(), info.seal.clone())
        };
        write_file(
            &control.join("manifest.toml"),
            manifest(info.cursor.root).as_bytes(),
        )?;
        content::initialize(&control)?;
        let mut object_count = 0;
        let mut object_bytes = 0;
        let (mut ws, _) =
            Workspace::load_with(control.clone(), owner, Instant::now(), |dir, hash, len| {
                ensure!(address(hash), "invalid resource address");
                let mut file = destination
                    .map(|_| create(&dir.join("objects/sha256").join(hash)))
                    .transpose()?;
                let actual = match file.as_mut() {
                    Some(out) => Fingerprint::read(blobs.file(hash)?, out)?,
                    None => Fingerprint::read(blobs.file(hash)?, io::sink())?,
                };
                ensure!(
                    actual.len == len && actual.sha256 == hash,
                    "backup resource mismatch for {hash}"
                );
                if let Some(file) = file {
                    file.sync_all()?;
                }
                object_count += 1;
                object_bytes += len;
                Ok(())
            })?;
        ensure!(
            ws.head() == &expected
                && ws.store.seal() == seal
                && ws.revisions.len() == info.revisions
                && object_count == info.objects
                && object_bytes == info.object_bytes
                && blobs.count()? == object_count,
            "workspace backup does not match its decision or resource inventory"
        );
        drafts.restore(
            destination.map(|_| root),
            archive.file(INVENTORY)?,
            &info.files,
        )?;
        sync_dir(&control.join("objects/sha256"))?;
        // Trial verification never publishes a binding.
        let selected = if destination.is_none() {
            ws.state
                .users()
                .find(|user| ws.state.is_manager(user.id))
                .map(|user| user.id)
        } else {
            manager
        };
        ws.begin_restored_epoch(selected)?;
        let head = ws.head().clone();
        drop(ws);
        sync_dir(&control)?;
        if destination.is_some() {
            publish_new(&control, &root.join(WORKSPACE_DIR))?;
            ensure!(
                Workspace::open(root)?.head() == &head,
                "restored workspace failed to reopen"
            );
        }
        Ok(Restored {
            snapshot: info,
            head,
        })
    })
}

// A sibling staging directory keeps the final rename on one filesystem. Even
// on abrupt exit the caller can retry at the same, still absent destination.
fn stage<T>(
    source: &Path,
    destination: Option<&Path>,
    build: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let source = source.canonicalize()?;
    let destination = destination.map(|path| -> Result<PathBuf> {
        check_destination(path)?;
        let name = path.file_name().context("expected a new directory name")?;
        #[cfg(windows)]
        files::check_leaf(name)?;
        let parent = path.parent().filter(|s| !s.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let path = parent.canonicalize()?.join(name);
        ensure!(
            matches!(fs::symlink_metadata(&path), Err(e) if e.kind() == io::ErrorKind::NotFound),
            "destination must not exist: {}", path.display()
        );
        Ok(path)
    }).transpose()?;
    let parent = destination
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_owned))
        .unwrap_or_else(std::env::temp_dir)
        .canonicalize()?;
    ensure!(
        !parent.starts_with(&source),
        "destination must be outside {}",
        source.display()
    );
    for ancestor in parent.ancestors() {
        ensure!(
            !crate::is_workspace(ancestor)?,
            "nested destination inside {}",
            ancestor.display()
        );
    }
    #[cfg(unix)]
    let temp = Builder::new()
        .prefix(".mcb-transfer-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&parent)?;
    #[cfg(windows)]
    let _parent_pin = private_file::pin_local_directory(&parent, false)?;
    #[cfg(windows)]
    let temp = private_file::private_tempdir_in(&parent, ".mcb-transfer-")?;
    #[cfg(windows)]
    let _stage_pin = private_file::private_directory(temp.path())?;
    let root = temp.path().join("result");
    private_dir(&root)?;
    let result = build(&root)?;
    if let Some(path) = destination {
        sync_dir(&root)?;
        sync_dir(temp.path())?;
        #[cfg(test)]
        super::tests::interrupt("portable");
        publish_new(&root, &path)?;
        #[cfg(test)]
        super::tests::interrupt("published");
        #[cfg(unix)]
        File::open(&parent)?
            .sync_all()
            .context("destination installed but parent sync failed")?;
    }
    Ok(result)
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn publish_new(from: &Path, to: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)
        .with_context(|| format!("publishing {}", to.display()))
}

#[cfg(windows)]
fn publish_new(from: &Path, to: &Path) -> Result<()> {
    // All workspace handles have been closed. MoveFileEx performs a
    // write-through rename on one local volume and never replaces a target.
    let id = private_file::directory_id(from)?;
    private_file::publish(from, to).with_context(|| format!("publishing {}", to.display()))?;
    let installed = private_file::private_directory(to)?;
    ensure!(
        private_file::directory_handle_id(&installed)? == id,
        "published directory replaced"
    );
    Ok(())
}

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple"
)))]
fn publish_new(_: &Path, _: &Path) -> Result<()> {
    anyhow::bail!("atomic no-replace backup unsupported on this platform")
}

#[cfg(all(
    test,
    any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple"
    )
))]
mod tests;
