//! Pin the directory chain while walking an NTFS tree. Only use names read
//! from that directory. Reject aliases before allowing a child into a copy.
use super::*;
use std::os::windows::fs::MetadataExt;

pub fn check_leaf(name: &OsStr) -> Result<()> {
    let name = name.to_str().context("invalid Windows filename")?;
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        base.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    ensure!(
        !name.is_empty()
            && !name.contains([':', '/', '\\'])
            && !name.ends_with(['.', ' '])
            && !reserved,
        "ambiguous Windows filename"
    );
    Ok(())
}

pub(super) fn index_name(path: &Path) -> Result<String> {
    // Use the same byte encoding and path separator as Unix archives.
    let portable = path
        .to_str()
        .context("invalid Windows path")?
        .replace('\\', "/");
    Ok(portable.as_bytes().escape_ascii().to_string())
}

pub fn create(path: &Path) -> Result<File> {
    check_leaf(path.file_name().context("missing output filename")?)?;
    let _pin = private_file::private_directory(path.parent().context("missing output directory")?)?;
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    ensure!(
        private_file::handle_id(&file)? == private_file::file_id(path)?,
        "new file replaced"
    );
    Ok(file)
}

pub fn private_dir(path: &Path) -> Result<()> {
    private_file::create_private_dir(path)
}

pub fn sync_dir(path: &Path) -> Result<()> {
    // Windows does not flush directory handles. Each file is flushed before
    // publication, and MoveFileEx publishes with MOVEFILE_WRITE_THROUGH.
    private_file::private_directory(path)?;
    Ok(())
}

impl Stamp {
    pub(super) fn of(file: &File, m: &Metadata) -> Result<Self> {
        let (dev, ino) = if m.is_dir() {
            private_file::directory_handle_id(file)?
        } else {
            private_file::handle_id(file)?
        };
        Ok(Self {
            dev,
            ino,
            len: m.len(),
            times: [m.creation_time() as i64, m.last_write_time() as i64, 0, 0],
        })
    }
}

impl Directory {
    pub(super) fn open(path: &Path, backup: bool) -> Result<Self> {
        let fd = private_file::pin_local_directory(path, backup)?;
        let dir = Self {
            fd,
            backup,
            path: path.canonicalize()?,
        };
        dir.check()?;
        Ok(dir)
    }

    fn check(&self) -> Result<u64> {
        let id = private_file::directory_handle_id(&self.fd)?;
        ensure!(
            private_file::directory_id(&self.path)? == id,
            "workspace transfer directory replaced"
        );
        Ok(id.0)
    }

    pub(super) fn child(&self, name: &OsStr) -> Result<File> {
        check_leaf(name)?;
        let volume = self.check()?;
        let path = self.path.join(name);
        let child = if path.symlink_metadata()?.is_dir() {
            private_file::pin_local_directory(&path, self.backup)?
        } else if self.backup {
            private_file::read_private_file(&path)?
        } else {
            private_file::read_regular_file(&path)?
        };
        let stamp = Stamp::of(&child, &child.metadata()?)?;
        ensure!(stamp.dev == volume, "nested mount point");
        self.check()?;
        Ok(child)
    }

    pub(super) fn entries(&self) -> Result<BTreeSet<OsString>> {
        self.check()?;
        let names = fs::read_dir(&self.path)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<_>>()?;
        self.check()?;
        Ok(names)
    }

    pub(super) fn regular(&self, name: &OsStr) -> Result<bool> {
        Ok(self.child(name)?.metadata()?.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_uses_portable_names_and_rejects_device_aliases() -> Result<()> {
        for name in [
            "draft:data",
            "draft.",
            "draft ",
            "..",
            "nUL.txt",
            "COM1",
            "LpT².log",
        ] {
            assert!(check_leaf(OsStr::new(name)).is_err());
        }
        check_leaf(OsStr::new("计划.txt"))?;
        let path = Path::new("notes").join("计划.txt");
        assert_eq!(
            index_name(&path)?,
            "notes/计划.txt".as_bytes().escape_ascii().to_string()
        );
        Ok(())
    }
}
