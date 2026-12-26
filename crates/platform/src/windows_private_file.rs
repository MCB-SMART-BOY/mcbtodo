//! Windows private directories, files and publication. All checks on a leaf
//! inspect the handle opened with FILE_FLAG_OPEN_REPARSE_POINT.
use crate::{WorkspacePaths, workspace::SetupFailure};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use tempfile::NamedTempFile;
use windows_permissions::{
    LocalBox, SecurityDescriptor,
    constants::{AceType, SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    utilities::current_process_sid,
    wrappers::{
        ConvertSecurityDescriptorToStringSecurityDescriptor, GetSecurityInfo, SetSecurityInfo,
    },
};

const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const REPARSE_POINT: u64 = 0x400;
const DIRECTORY: u64 = 0x10;
const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const READ_ATTRIBUTES: u32 = 0x80;
const LIST_DIRECTORY: u32 = 1;
const SHARE_READ_WRITE: u32 = 3;

pub fn metadata_if_present(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("checking {}", path.display())),
    }
}

fn identity(file: &File, directory: bool) -> Result<(u64, u64)> {
    let info = winapi_util::file::information(file)?;
    ensure!(
        winapi_util::file::typ(file)?.is_disk()
            && info.file_attributes() & REPARSE_POINT == 0
            && (info.file_attributes() & DIRECTORY != 0) == directory
            && (directory || info.number_of_links() == 1)
            && info.file_index() != 0,
        "expected an unaliased local filesystem object"
    );
    Ok((info.volume_serial_number(), info.file_index()))
}

pub fn handle_id(file: &File) -> Result<(u64, u64)> {
    identity(file, false)
}

/// A metadata probe must not interfere with SQLite's own open handles.
pub fn file_id(path: &Path) -> Result<(u64, u64)> {
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    handle_id(&file)
}

pub fn directory_handle_id(file: &File) -> Result<(u64, u64)> {
    identity(file, true)
}

pub fn directory_id(path: &Path) -> Result<(u64, u64)> {
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    identity(&file, true)
}

/// SQLite WAL needs local shared memory. The 64-bit NTFS file reference
/// used to detect replacements is not sufficient for ReFS identities.
pub(crate) fn require_local_ntfs(path: &Path, directory: &File) -> Result<()> {
    use winsafe::{GetDriveType, GetVolumeInformation, GetVolumePathName, co::DRIVE};

    let path = path.canonicalize()?;
    ensure!(drive_path(&path), "UNC workspaces are not supported");
    let volume = GetVolumePathName(path.to_str().context("invalid Windows workspace path")?)?;
    ensure!(
        matches!(GetDriveType(Some(&volume)), DRIVE::FIXED | DRIVE::REMOVABLE),
        "expected a local workspace drive"
    );
    let mut fs = String::new();
    let mut serial = 0;
    GetVolumeInformation(
        Some(&volume),
        None,
        Some(&mut serial),
        None,
        None,
        Some(&mut fs),
    )?;
    ensure!(
        fs == "NTFS" && u64::from(serial) == identity(directory, true)?.0,
        "Windows workspaces require local NTFS"
    );
    Ok(())
}

fn drive_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path.is_absolute()
}

fn user() -> Result<String> {
    Ok(current_process_sid()?.to_string())
}

fn check_owner(descriptor: &SecurityDescriptor, user: &str) -> Result<()> {
    let owner = descriptor
        .owner()
        .context("missing Windows file owner")?
        .to_string();
    // Elevated processes can create files owned by BUILTIN\Administrators.
    ensure!(
        owner == user || owner == "S-1-5-32-544",
        "unexpected Windows file owner"
    );
    Ok(())
}

fn check_acl(file: &File) -> Result<()> {
    let descriptor = GetSecurityInfo(file, SE_FILE_OBJECT, Info::Owner | Info::Dacl)?;
    let user = user()?;
    check_owner(&descriptor, &user)?;
    // A null DACL grants everyone full access. The ACL wrapper requires a
    // non-null ACL when the DACL_PRESENT bit is set.
    let text = ConvertSecurityDescriptorToStringSecurityDescriptor(&descriptor, Info::Dacl)?;
    ensure!(
        text.to_string_lossy().contains('('),
        "missing Windows access controls"
    );
    let acl = descriptor
        .dacl()
        .context("missing Windows access controls")?;
    for index in 0..acl.len() {
        let entry = acl.get_ace(index).context("invalid Windows ACL")?;
        if entry.ace_type() == AceType::ACCESS_DENIED_ACE_TYPE {
            continue;
        }
        ensure!(
            entry.ace_type() == AceType::ACCESS_ALLOWED_ACE_TYPE,
            "unsupported private file access rule"
        );
        let sid = entry
            .sid()
            .context("missing Windows ACL principal")?
            .to_string();
        ensure!(
            sid == user || matches!(sid.as_str(), "S-1-5-18" | "S-1-5-32-544"),
            "private data is accessible to another Windows account"
        );
    }
    Ok(())
}

// MoveFileEx can expose the destination name before closing its DELETE
// handle. Wait for that handle without allowing replacement of our own
// directory pin. Retry only opening the directory, never a write or rename.
fn open_during_publication(mut open: impl FnMut() -> io::Result<File>) -> io::Result<File> {
    let sharing = winsafe::co::ERROR::SHARING_VIOLATION.raw() as i32;
    for delay in [1, 2, 4, 8, 16, 32] {
        match open() {
            Err(e) if e.raw_os_error() == Some(sharing) => {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    open()
}

fn directory(path: &Path, access: u32) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        // Metadata-only handles are exempt from sharing checks.
        .access_mode(LIST_DIRECTORY | READ_ATTRIBUTES | READ_CONTROL | access)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS);
    let file = open_during_publication(|| options.open(path))
        .with_context(|| format!("pinning Windows directory {}", path.display()))?;
    identity(&file, true)?;
    Ok(file)
}

/// Pin a local directory without changing its permissions. Working files
/// may be in an ordinary directory. The archive and control data must also
/// pass the private ACL check.
pub fn pin_local_directory(path: &Path, private: bool) -> Result<File> {
    let file = if private {
        private_directory(path)?
    } else {
        directory(path, 0)?
    };
    require_local_ntfs(path, &file)?;
    Ok(file)
}

/// Deny directory replacement until this handle closes.
pub fn private_directory(path: &Path) -> Result<File> {
    let file = directory(path, 0)?;
    check_acl(&file).with_context(|| format!("checking private directory {}", path.display()))?;
    Ok(file)
}

pub(crate) fn private_directory_id(file: &File) -> Result<(u64, u64)> {
    check_acl(file)?;
    identity(file, true)
}

/// Restrict newly created directories before writing any content. Never
/// rewrite the access controls of a pre-existing file or directory.
pub fn create_private_dir(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    restrict_new_directory(path)
}

/// No workspace bytes may enter the staging tree before its ACL is private.
pub fn private_tempdir_in(parent: &Path, prefix: &str) -> Result<tempfile::TempDir> {
    let stage = tempfile::Builder::new().prefix(prefix).tempdir_in(parent)?;
    restrict_new_directory(stage.path())?;
    Ok(stage)
}

fn restrict_new_directory(path: &Path) -> Result<()> {
    let mut file = directory(path, WRITE_DAC)?;
    let user = user()?;
    let current = GetSecurityInfo(&file, SE_FILE_OBJECT, Info::Owner)?;
    check_owner(&current, &user)?;
    // Set inheritable access for the account, SYSTEM and administrators.
    let acl: LocalBox<SecurityDescriptor> =
        format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)").parse()?;
    SetSecurityInfo(
        &mut file,
        SE_FILE_OBJECT,
        Info::Dacl | Info::ProtectedDacl,
        None,
        None,
        Some(acl.dacl().context("missing private DACL")?),
        None,
    )?;
    check_acl(&file)
}

pub fn ensure_private_dir(path: &Path) -> Result<()> {
    if metadata_if_present(path)?.is_none() {
        // Other initializers must never observe an unprotected directory
        // between creation and ACL installation, even under a shared parent.
        let stage = tempfile::tempdir_in(path.parent().context("missing directory parent")?)?;
        restrict_new_directory(stage.path())?;
        let source = stage.keep();
        if let Err(error) = publish(&source, path) {
            fs::remove_dir(source)?;
            if metadata_if_present(path)?.is_none() {
                return Err(error);
            }
        }
    }
    private_directory(path)?;
    Ok(())
}

/// Read only an ordinary, single-link file. A caller requiring a private
/// credential or state file should use read_private_file instead.
pub fn read_regular_file(path: &Path) -> Result<File> {
    check_leaf(path)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    handle_id(&file)?;
    Ok(file)
}

pub fn read_private_file(path: &Path) -> Result<File> {
    let file = read_regular_file(path)?;
    check_acl(&file)?;
    Ok(file)
}

pub fn check_private_file(meta: &Metadata, path: &Path) -> Result<()> {
    ensure!(meta.is_file(), "expected a regular file");
    read_private_file(path)?;
    Ok(())
}

fn check_leaf(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .context("missing Windows filename")?
        .to_string_lossy();
    ensure!(
        !name.contains(':') && !name.ends_with(['.', ' ']),
        "alternate streams and ambiguous Windows filenames are not supported"
    );
    Ok(())
}

/// The caller pins the parent. Lock files cannot be removed or replaced
/// while any holder has the file open, including between open and try_lock.
pub fn open_private_file(path: &Path) -> Result<File> {
    open_lock_file(path, true)
}

pub(crate) fn open_lock_file(path: &Path, create: bool) -> Result<File> {
    check_leaf(path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .custom_flags(OPEN_REPARSE_POINT)
        .share_mode(SHARE_READ_WRITE)
        .open(path)?;
    handle_id(&file)?;
    check_acl(&file)?;
    Ok(file)
}

/// Publish a new directory or file on the same filesystem. MoveFileEx
/// without REPLACE_EXISTING or COPY_ALLOWED preserves no-clobber semantics.
pub fn publish(source: &Path, destination: &Path) -> Result<()> {
    use winsafe::{MoveFileEx, co::MOVEFILE};
    let source = source.to_str().context("invalid Windows source path")?;
    let destination = destination
        .to_str()
        .context("invalid Windows destination path")?;
    ensure!(
        !source.contains('\0') && !destination.contains('\0'),
        "invalid Windows path"
    );
    MoveFileEx(source, Some(destination), MOVEFILE::WRITE_THROUGH)
        .map_err(|e| io::Error::from_raw_os_error(e.raw() as i32))?;
    Ok(())
}

/// Flush both the complete staged bytes and the published handle. A
/// directory handle cannot be flushed like a Unix directory descriptor.
pub fn persist(temporary: NamedTempFile, path: &Path) -> Result<()> {
    check_leaf(path)?;
    let _parent = private_directory(path.parent().context("missing state parent")?)?;
    ensure!(
        temporary.path().parent() == path.parent(),
        "different staging directory"
    );
    if let Some(info) = metadata_if_present(path)? {
        check_private_file(&info, path)?;
    }
    let id = handle_id(temporary.as_file())?;
    check_acl(temporary.as_file())?;
    temporary.as_file().sync_all()?;
    let file = temporary
        .persist(path)
        .with_context(|| format!("publishing {}", path.display()))?;
    file.sync_all()?;
    ensure!(file_id(path)? == id, "published file was replaced");
    Ok(())
}

impl WorkspacePaths {
    pub(crate) fn state_guards(&self) -> Result<(File, File)> {
        Ok((
            private_directory(&self.data_dir())?,
            private_directory(&self.state_dir())?,
        ))
    }

    pub fn lock_daemon_state(&self) -> Result<File> {
        let _guards = self.state_guards()?;
        let lock = open_private_file(&self.daemon_lock_path())?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(anyhow::Error::msg(SetupFailure::OwnerBusy)),
            Err(TryLockError::Error(error)) => Err(error).context("taking the daemon state lock"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{owner_lock::OwnerLock, workspace::manifest};
    use uuid::Uuid;

    #[test]
    fn publication_waits_only_for_transient_sharing_violations() -> Result<()> {
        let home = tempfile::tempdir()?;
        // Model MoveFileEx retaining DELETE access after publishing the
        // name. Release the handle after the first failed open, without
        // depending on thread scheduling.
        let mut publisher = Some(
            OpenOptions::new()
                .access_mode(0x0001_0000) // DELETE
                .share_mode(7)
                .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
                .open(home.path())?,
        );
        let mut attempts = 0;
        let file = open_during_publication(|| {
            attempts += 1;
            let opened = OpenOptions::new()
                .access_mode(LIST_DIRECTORY)
                .share_mode(SHARE_READ_WRITE)
                .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
                .open(home.path());
            drop(publisher.take());
            opened
        })?;
        assert_eq!(attempts, 2);
        assert_eq!(identity(&file, true)?, directory_id(home.path())?);
        for (code, limit) in [(5, 1), (32, 7)] {
            let mut count = 0;
            let error = open_during_publication(|| {
                count += 1;
                Err(io::Error::from_raw_os_error(code))
            })
            .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(code));
            assert_eq!(count, limit);
        }
        Ok(())
    }

    #[test]
    fn windows_volume_checks_accept_canonical_drive_paths_and_reject_unc() {
        assert!(drive_path(Path::new(r"C:\Users\用户\.mcb")));
        assert!(drive_path(Path::new(r"\\?\D:\用户\.mcb")));
        assert!(!drive_path(Path::new(r"\\server\share\.mcb")));
        assert!(!drive_path(Path::new(r"\\?\UNC\server\share\.mcb")));
        assert!(!drive_path(Path::new(r"D:relative")));
    }

    #[test]
    fn transfer_never_creates_a_lock_or_rewrites_source_permissions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stage = private_tempdir_in(tmp.path(), ".mcb-transfer-")?;
        let source = stage.path();
        let held = pin_local_directory(source, true)?;
        assert_eq!(directory_handle_id(&held)?, directory_id(source)?);
        assert!(OwnerLock::acquire_existing(source).is_err());
        assert_eq!(fs::read_dir(source)?.count(), 0);
        let first = OwnerLock::acquire(source)?;
        assert!(OwnerLock::acquire_existing(source).is_err());
        drop(first);
        let lock = source.join("owner.lock");
        let id = file_id(&lock)?;
        OwnerLock::acquire_existing(source)?.check(source)?;
        assert_eq!(file_id(&lock)?, id);
        assert_eq!(fs::metadata(lock)?.len(), 0);
        Ok(())
    }

    #[test]
    fn workspace_lock_and_manifest_survive_publication() -> Result<()> {
        let home = tempfile::tempdir()?;
        let stage = home.path().join(".mcb-init");
        let target = home.path().join(".mcb");
        create_private_dir(&stage)?;
        let id = directory_id(&stage)?;
        let owner = OwnerLock::acquire(&stage)?;
        assert!(matches!(
            OwnerLock::acquire(&stage)
                .err()
                .and_then(|e| e.downcast::<SetupFailure>().ok()),
            Some(SetupFailure::OwnerBusy)
        ));
        assert!(fs::remove_file(stage.join("owner.lock")).is_err());
        owner.check(&stage)?;
        let root_id = Uuid::new_v4();
        fs::write(
            stage.join("manifest.toml"),
            manifest::manifest_for(root_id, manifest::CURRENT_CONTRACT),
        )?;
        owner.sync_all()?;
        drop(owner);
        publish(&stage, &target)?;
        assert_eq!(directory_id(&target)?, id);
        let owner = OwnerLock::acquire(&target)?;
        owner.check(&target)?;
        assert_eq!(manifest::workspace_id(home.path())?, root_id);
        fs::hard_link(target.join("manifest.toml"), home.path().join("alias"))?;
        assert!(manifest::workspace_id(home.path()).is_err());
        Ok(())
    }

    #[test]
    fn broad_acl_is_rejected_without_changing_it() -> Result<()> {
        let home = tempfile::tempdir()?;
        let path = home.path().join("test");
        create_private_dir(&path)?;
        let mut file = directory(&path, WRITE_DAC)?;
        let acl: LocalBox<SecurityDescriptor> =
            format!("D:P(A;;FA;;;{})(A;;GR;;;WD)", user()?).parse()?;
        SetSecurityInfo(
            &mut file,
            SE_FILE_OBJECT,
            Info::Dacl | Info::ProtectedDacl,
            None,
            None,
            acl.dacl(),
            None,
        )?;
        assert!(ensure_private_dir(&path).is_err());
        assert!(check_acl(&file).is_err());
        Ok(())
    }

    #[test]
    fn published_file_cannot_be_clobbered_or_aliased() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        paths.prepare_state()?;
        let lock = paths.lock_daemon_state()?;
        assert!(paths.lock_daemon_state().is_err());
        drop(lock);
        paths.lock_daemon_state()?;
        let source = paths.state_dir().join("new");
        let target = paths.last_view_path();
        fs::write(&source, b"replacement")?;
        paths.write_state_file(&target, b"original")?;
        for leaf in ["last-view:alternate", "last-view.", "last-view "] {
            let alias = paths.state_dir().join(leaf);
            assert!(paths.write_state_file(&alias, b"unexpected").is_err());
            assert!(paths.read_state_file(&alias).is_err());
        }
        assert!(publish(&source, &target).is_err());
        let alias = paths.state_dir().join("alias");
        fs::hard_link(&target, &alias)?;
        assert!(paths.write_state_file(&target, b"unexpected").is_err());
        assert_eq!(fs::read(target)?, b"original");
        assert_eq!(fs::read(source)?, b"replacement");
        Ok(())
    }
}
