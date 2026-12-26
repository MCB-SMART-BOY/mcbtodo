//! Content-addressed objects in a private, local NTFS workspace.
//! Flush a new file before a write-through, non-replacing rename. Never open
//! a reparse point, an alias or an object with a user-supplied filename.
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::private_file;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

struct Directory<'a> {
    control: &'a Path,
    path: PathBuf,
    identities: [(u64, u64); 3],
    _pins: Vec<fs::File>,
}

impl<'a> Directory<'a> {
    fn open(control: &'a Path) -> Result<Self> {
        let objects = control.join("objects");
        let path = objects.join("sha256");
        let mut identities = [(0, 0); 3];
        let mut pins = Vec::with_capacity(3);
        for (slot, dir) in identities.iter_mut().zip([control, &objects, &path]) {
            pins.push(private_file::private_directory(dir)?);
            *slot = private_file::directory_id(dir)?;
        }
        Ok(Self {
            control,
            path,
            identities,
            _pins: pins,
        })
    }

    fn check(&self) -> Result<()> {
        ensure!(
            Self::open(self.control)?.identities == self.identities,
            "resource store replaced"
        );
        Ok(())
    }
}

pub(super) fn initialize(control: &Path) -> Result<()> {
    let objects = control.join("objects");
    private_file::create_private_dir(&objects)?;
    private_file::create_private_dir(&objects.join("sha256"))?;
    Directory::open(control)?.check()
}

pub(super) fn address(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn load(control: &Path, hash: &str, len: u64, mut output: impl Write) -> Result<()> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')),
        "invalid resource digest"
    );
    let dir = Directory::open(control)?;
    let path = dir.path.join(hash);
    let mut file = private_file::read_private_file(&path)?;
    let id = private_file::handle_id(&file)?;
    ensure!(file.metadata()?.len() == len, "resource length mismatch");
    let mut digest = Sha256::new();
    let mut buf = [0u8; 16384];
    let mut remaining = len;
    while remaining > 0 {
        let size = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..size])?;
        output.write_all(&buf[..size])?;
        digest.update(&buf[..size]);
        remaining -= size as u64;
    }
    ensure!(
        hex::encode(digest.finalize()) == hash
            && file.metadata()?.len() == len
            && private_file::file_id(&path)? == id,
        "resource digest or file identity mismatch"
    );
    dir.check()
}

pub(super) fn read(control: &Path, hash: &str, len: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    load(control, hash, len, &mut bytes)?;
    Ok(bytes)
}

pub(super) fn verify(control: &Path, hash: &str, len: u64) -> Result<()> {
    load(control, hash, len, io::sink())
}

pub(super) fn stage<'a>(
    control: &Path,
    objects: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<()> {
    let dir = Directory::open(control)?;
    for (hash, bytes) in objects {
        ensure!(address(bytes) == hash, "invalid resource address");
        dir.check()?;
        let destination = dir.path.join(hash);
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                verify(control, hash, bytes.len() as u64)?;
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let tmp = dir.path.join(format!(".stage-{}", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        #[cfg(test)]
        super::tests::interrupt("file");
        let id = private_file::handle_id(&file)?;
        drop(file);
        dir.check()?;
        private_file::publish(&tmp, &destination).context("publishing resource")?;
        #[cfg(test)]
        super::tests::interrupt("rename");
        ensure!(
            private_file::file_id(&destination)? == id,
            "resource replaced during publication"
        );
        verify(control, hash, bytes.len() as u64)?;
    }
    dir.check()
}
