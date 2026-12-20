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
use win_security_identifier::{GetCurrentSid, StackSid};
use windows_permissions::{
    LocalBox, SecurityDescriptor,
    constants::{AceType, SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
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

pub fn directory_id(path: &Path) -> Result<(u64, u64)> {
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    identity(&file, true)
}

fn user() -> Result<String> {
    Ok(StackSid::get_current_user_sid()?.to_string())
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

fn directory(path: &Path, access: u32) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(READ_ATTRIBUTES | READ_CONTROL | access)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    identity(&file, true)?;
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

/// The caller pins the parent. Lock files cannot be removed or replaced
/// while any holder has the file open, including between open and try_lock.
pub fn open_private_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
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
