//! Drafts are never interpreted. Enumerate pinned directories rather than
//! following paths from the archive. Compare a freshly computed inventory to
//! the supplied one, including empty directories and non-UTF-8 Unix names.
use super::*;
use std::{
    ffi::{OsStr, OsString},
    fs::Metadata,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::index_name;
#[cfg(unix)]
pub(super) use unix::{create, private_dir, sync_dir};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::index_name;
#[cfg(windows)]
pub(super) use windows::{check_leaf, create, private_dir, sync_dir};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fingerprint {
    pub len: u64,
    pub sha256: String,
}

impl Fingerprint {
    pub fn read(file: File, out: impl Write) -> Result<Self> {
        Self::copy(file, out, false)
    }

    fn copy(mut file: File, mut out: impl Write, draft: bool) -> Result<Self> {
        let stamp = Stamp::of(&file, &file.metadata()?)?;
        let mut remaining = stamp.len;
        let mut digest = Sha256::new();
        let mut buffer = [0; 32768];
        while remaining > 0 {
            let n = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..n])?;
            if draft && stamp.len <= 4096 {
                ensure!(
                    !session_ticket(&buffer[..n]),
                    "move the session ticket outside the workspace before copying"
                );
            }
            out.write_all(&buffer[..n])?;
            digest.update(&buffer[..n]);
            remaining -= n as u64;
        }
        ensure!(
            stamp == Stamp::of(&file, &file.metadata()?)?,
            "file changed during copy"
        );
        Ok(Self {
            len: stamp.len,
            sha256: hex::encode(digest.finalize()),
        })
    }
}

// Tickets have no fixed filename. Check standalone small JSON documents
// fitting the session loader's limit. Never print a credential in an error.
fn session_ticket(bytes: &[u8]) -> bool {
    let Ok(serde_json::Value::Object(record)) = serde_json::from_slice(bytes) else {
        return false;
    };
    record.get("secret").is_some_and(|s| s.is_string())
        && ["id", "scope", "root", "epoch"].iter().all(|key| {
            record
                .get(*key)
                .and_then(|v| v.as_str())
                .is_some_and(|v| Id::parse_str(v).is_ok())
        })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Inventory {
    files: u64,
    directories: u64,
    bytes: u64,
    index: Fingerprint,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    times: [i64; 4],
}

pub(super) struct Directory {
    fd: File,
    backup: bool,
    #[cfg(windows)]
    path: PathBuf,
}

impl Directory {
    pub fn workspace(path: &Path) -> Result<Self> {
        Self::open(path, false)
    }

    pub fn private(path: &Path) -> Result<Self> {
        Self::open(path, true)
    }

    pub fn file(&self, name: &str) -> Result<File> {
        let file = self
            .child(OsStr::new(name))
            .with_context(|| format!("opening {name}"))?;
        ensure!(file.metadata()?.is_file(), "expected regular file {name}");
        Ok(file)
    }

    pub fn dir(&self, name: &str) -> Result<Self> {
        let fd = self
            .child(OsStr::new(name))
            .with_context(|| format!("opening {name}"))?;
        ensure!(fd.metadata()?.is_dir(), "expected directory {name}");
        Ok(self.subdir(OsStr::new(name), fd))
    }

    fn subdir(&self, _name: &OsStr, fd: File) -> Self {
        Self {
            fd,
            backup: self.backup,
            #[cfg(windows)]
            path: self.path.join(_name),
        }
    }

    pub fn expect(&self, names: &[&str]) -> Result<()> {
        let entries = self.entries()?;
        ensure!(
            entries.len() == names.len() && names.iter().all(|n| entries.contains(OsStr::new(n))),
            "missing or unexpected entry in workspace backup"
        );
        Ok(())
    }

    pub fn count(&self) -> Result<usize> {
        Ok(self.entries()?.len())
    }

    /// Never silently drop user files misplaced under the reserved directory.
    /// Well-formed unreferenced objects and interrupted resource writes are
    /// implementation debris and have no entry in the committed history.
    pub fn check_control(&self) -> Result<BTreeSet<OsString>> {
        let entries = self.entries()?;
        for name in &entries {
            ensure!(
                matches!(
                    name.to_str(),
                    Some(
                        "objects"
                            | "manifest.toml"
                            | "confirmed"
                            | DATABASE
                            | "workspace.sqlite3-wal"
                            | "workspace.sqlite3-shm"
                    )
                ) || (cfg!(windows) && name == "owner.lock"),
                "unrecognized control entry .mcb/{}",
                name.display()
            );
        }
        let objects = self.dir("objects")?;
        objects
            .expect(&["sha256"])
            .context("checking .mcb/objects")?;
        let blobs = objects.dir("sha256")?;
        for name in blobs.entries()? {
            ensure!(
                name.to_str().is_some_and(|s| address(s)
                    || s.strip_prefix(".stage-")
                        .is_some_and(|id| Id::parse_str(id).is_ok()))
                    && blobs.regular(&name)?,
                "unrecognized control entry .mcb/objects/sha256/{}",
                name.display()
            );
        }
        Ok(entries)
    }

    pub fn capture(&self, output: &Path, index: &Path) -> Result<Inventory> {
        let mut file = create(index)?;
        let inventory = self.copy(Some(output), &mut file)?;
        file.sync_all()?;
        Ok(inventory)
    }

    pub fn restore(&self, output: Option<&Path>, index: File, expected: &Inventory) -> Result<()> {
        ensure!(
            Fingerprint::read(index, io::sink())? == expected.index
                && self.copy(output, io::sink())? == *expected,
            "backup working files or inventory mismatch"
        );
        Ok(())
    }

    pub(super) fn copy(&self, output: Option<&Path>, mut index: impl Write) -> Result<Inventory> {
        // Capture a metadata baseline while copying, then repeat the walk
        // to detect a concurrent editor. Windows does not expose the Unix
        // change timestamp, so there we also check the saved content hashes.
        #[cfg(windows)]
        let mut hashes = BTreeMap::new();
        let mut before = BTreeMap::new();
        let mut digest = Sha256::new();
        let (mut files, mut directories, mut bytes, mut len) = (0, 0, 0, 0);
        self.visit(
            Path::new(""),
            &mut |path, file, m| {
                if !self.backup {
                    before.insert(path.to_owned(), Stamp::of(&file, m)?);
                }
                if path.as_os_str().is_empty() {
                    return Ok(());
                }
                let dest = output.map(|dir| dir.join(path));
                let fp = if m.is_dir() {
                    directories += 1;
                    if let Some(dir) = dest {
                        private_dir(&dir)?;
                    }
                    None
                } else {
                    files += 1;
                    bytes += m.len();
                    let fp = if let Some(path) = dest {
                        let mut out = create(&path)?;
                        let fp = Fingerprint::copy(file, &mut out, true)?;
                        out.sync_all()?;
                        fp
                    } else {
                        Fingerprint::copy(file, io::sink(), true)?
                    };
                    #[cfg(windows)]
                    if !self.backup {
                        hashes.insert(path.to_owned(), fp.clone());
                    }
                    Some(fp)
                };
                let name = index_name(path)?;
                let mut line = serde_json::to_vec(&(name, fp))?;
                line.push(b'\n');
                index.write_all(&line)?;
                digest.update(&line);
                len += line.len() as u64;
                Ok(())
            },
            output,
        )?;
        if !self.backup {
            self.visit(
                Path::new(""),
                &mut |path, file, m| {
                    ensure!(
                        before.remove(path) == Some(Stamp::of(&file, m)?),
                        "working tree changed during backup"
                    );
                    #[cfg(windows)]
                    if m.is_file() {
                        ensure!(
                            hashes.remove(path) == Some(Fingerprint::read(file, io::sink())?),
                            "working tree changed during backup"
                        );
                    }
                    Ok(())
                },
                None,
            )?;
            ensure!(before.is_empty(), "file disappeared during backup");
        }
        Ok(Inventory {
            files,
            directories,
            bytes,
            index: Fingerprint {
                len,
                sha256: hex::encode(digest.finalize()),
            },
        })
    }

    fn visit(
        &self,
        path: &Path,
        visit: &mut impl FnMut(&Path, File, &Metadata) -> Result<()>,
        output: Option<&Path>,
    ) -> Result<()> {
        ensure!(
            path.components().count() <= 128,
            "working directory nesting exceeds 128 levels at {}",
            path.display()
        );
        if path.as_os_str().is_empty() {
            visit(path, self.fd.try_clone()?, &self.fd.metadata()?)?;
        }
        for name in self.entries()? {
            if !self.backup && path.as_os_str().is_empty() && name == WORKSPACE_DIR {
                continue;
            }
            let relative = path.join(&name);
            ensure!(
                !crate::workspace_marker(&name),
                "nested workspace at {}",
                relative.display()
            );
            let child = self
                .child(&name)
                .with_context(|| format!("opening {}", relative.display()))?;
            let m = child.metadata()?;
            if m.is_dir() {
                visit(&relative, child.try_clone()?, &m)
                    .with_context(|| format!("directory {}", relative.display()))?;
                self.subdir(&name, child).visit(&relative, visit, output)?;
            } else {
                visit(&relative, child, &m)
                    .with_context(|| format!("file {}", relative.display()))?;
            }
        }
        if let Some(dir) = output {
            sync_dir(&dir.join(path))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Simulate an editor changing an already copied file while later files
    // are being inventoried. No sleeps or scheduler assumptions.
    struct Overwrite<'a>(&'a Path);
    impl Write for Overwrite<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            fs::write(self.0, b"edit")?;
            OpenOptions::new()
                .write(true)
                .open(self.0)?
                .set_modified(std::time::UNIX_EPOCH)?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn same_size_edit_after_the_copy_fails_the_second_walk() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("draft");
        fs::write(&path, b"note")?;
        let error = Directory::workspace(temp.path())?
            .copy(None, Overwrite(&path))
            .unwrap_err();
        assert!(format!("{error:#}").contains("working tree changed"));
        assert_eq!(fs::read(path)?, b"edit");
        Ok(())
    }
}
