//! Unix traversal uses directory-relative opens without following links.
use super::*;
use rustix::fs::{self as sys, AtFlags, Dir, FileType, Mode, OFlags};
use std::os::unix::ffi::OsStrExt;

pub fn sync_dir(path: &Path) -> Result<()> {
    Ok(File::open(path)?.sync_all()?)
}

pub(super) fn index_name(path: &Path) -> Result<String> {
    Ok(path.as_os_str().as_bytes().escape_ascii().to_string())
}

pub fn create(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}

pub fn private_dir(path: &Path) -> Result<()> {
    Ok(DirBuilder::new().mode(0o700).create(path)?)
}

impl Stamp {
    pub(super) fn of(_file: &File, m: &Metadata) -> Result<Self> {
        Ok(Self {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            times: [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()],
        })
    }
}

impl Directory {
    pub(super) fn open(path: &Path, backup: bool) -> Result<Self> {
        let fd = File::from(sys::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = fd.metadata()?;
        if backup {
            private(&meta)?;
        }
        Ok(Self { fd, backup })
    }

    pub(super) fn child(&self, name: &OsStr) -> Result<File> {
        let stat = sys::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let kind = FileType::from_raw_mode(stat.st_mode);
        ensure!(kind.is_file() || kind.is_dir(), "unsupported file or link");
        let file = File::from(sys::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let m = file.metadata()?;
        ensure!(m.dev() == self.fd.metadata()?.dev(), "nested mount point");
        ensure!(
            m.is_dir() || m.is_file() && m.nlink() == 1,
            "unexpected type or hard link"
        );
        if self.backup {
            private(&m)?;
        }
        Ok(file)
    }

    pub(super) fn entries(&self) -> Result<BTreeSet<OsString>> {
        let mut names = BTreeSet::new();
        for entry in Dir::read_from(&self.fd)? {
            let entry = entry?;
            let bytes = entry.file_name().to_bytes();
            if !matches!(bytes, b"." | b"..") {
                names.insert(OsStr::from_bytes(bytes).to_owned());
            }
        }
        Ok(names)
    }

    pub(super) fn regular(&self, name: &OsStr) -> Result<bool> {
        Ok(
            FileType::from_raw_mode(
                sys::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode,
            )
            .is_file(),
        )
    }
}

fn private(m: &Metadata) -> Result<()> {
    ensure!(
        m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0,
        "expected private backup owned by this user"
    );
    Ok(())
}
