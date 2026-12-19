//! The caller owns the workspace lock. Publish immutable bytes before SQLite
//! can refer to them. A failed commit may leave an unreferenced object.
use anyhow::{Context, Result, ensure};
use rustix::{
    fs::{self, AtFlags, Mode, OFlags},
    io::Errno,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};

/// Open each component relative to its pinned parent. No resource names or
/// working-copy paths take part in locating a blob.
fn directory(control: &Path, create: bool) -> Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut parent = File::from(fs::open(control, flags, Mode::empty())?);
    for name in ["objects", "sha256"] {
        if create {
            fs::mkdirat(&parent, name, Mode::RWXU)?;
            parent.sync_all()?;
        }
        let child = File::from(fs::openat(&parent, name, flags, Mode::empty())?);
        let meta = child.metadata()?;
        ensure!(
            meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0,
            "expected private resource directory {name}"
        );
        parent = child;
    }
    Ok(parent)
}

pub(super) fn initialize(control: &Path) -> Result<()> {
    directory(control, true).context("creating resource store")?;
    Ok(())
}

fn open_blob(dir: &File, hash: &str) -> rustix::io::Result<File> {
    fs::openat(
        dir,
        hash,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map(File::from)
}

fn check_blob(file: &File, len: u64) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.uid() == rustix::process::geteuid().as_raw(),
        "expected a private regular resource file with one link"
    );
    ensure!(meta.len() == len, "resource length mismatch");
    Ok(())
}

fn stream(mut file: &File, len: u64, mut consume: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    check_blob(file, len)?;
    let mut remaining = len;
    let mut buf = [0; 16384];
    while remaining > 0 {
        let amount = remaining.min(buf.len() as u64) as usize;
        let chunk = &mut buf[..amount];
        file.read_exact(chunk)?;
        consume(chunk)?;
        remaining -= amount as u64;
    }
    check_blob(file, len)
}

pub(super) fn load(control: &Path, hash: &str, len: u64, mut output: impl Write) -> Result<()> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "invalid resource digest"
    );
    let dir = directory(control, false).context("opening resource store")?;
    let file = open_blob(&dir, hash).with_context(|| format!("opening resource {hash}"))?;
    let mut digest = Sha256::new();
    stream(&file, len, |chunk| {
        digest.update(chunk);
        output.write_all(chunk)?;
        Ok(())
    })?;
    ensure!(
        hex::encode(digest.finalize()) == hash,
        "resource digest mismatch for {hash}"
    );
    Ok(())
}

pub(super) fn read(control: &Path, hash: &str, len: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    load(control, hash, len, &mut bytes)?;
    Ok(bytes)
}

pub(super) fn verify(control: &Path, hash: &str, len: u64) -> Result<()> {
    load(control, hash, len, io::sink())
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn publish(dir: &File, name: &str, hash: &str) -> Result<()> {
    fs::renameat_with(dir, name, dir, hash, fs::RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn publish(_: &File, _: &str, _: &str) -> Result<()> {
    anyhow::bail!("atomic no-replace resource publication unsupported on this platform")
}

pub(super) fn address(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

// Synchronize the directory once per decision, also when reusing a file left
// by a process that died between rename and directory sync.
pub(super) fn stage<'a>(
    control: &Path,
    objects: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<()> {
    let dir = directory(control, false).context("opening resource store")?;
    for (hash, bytes) in objects {
        write_object(&dir, hash, bytes)?;
    }
    dir.sync_all().context("syncing published resources")?;
    Ok(())
}

fn write_object(dir: &File, hash: &str, bytes: &[u8]) -> Result<()> {
    match open_blob(dir, hash) {
        Ok(file) => {
            // Compare with the exact input rather than hashing it a second time.
            let mut rest = bytes;
            stream(&file, bytes.len() as u64, |chunk| {
                rest = rest
                    .strip_prefix(chunk)
                    .with_context(|| format!("resource digest mismatch for {hash}"))?;
                Ok(())
            })?;
            file.sync_all()?;
            return Ok(());
        }
        Err(Errno::NOENT) => {}
        Err(error) => return Err(error).context("checking existing resource"),
    }

    let name = format!(".stage-{}", uuid::Uuid::new_v4());
    let mut tmp = File::from(fs::openat(
        dir,
        name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    let result = (|| {
        tmp.write_all(bytes)?;
        check_blob(&tmp, bytes.len() as u64)?;
        tmp.sync_all()?;
        #[cfg(test)]
        super::tests::interrupt("file");
        publish(dir, &name, hash)
    })();
    if let Err(error) = result {
        let _ = fs::unlinkat(dir, name.as_str(), AtFlags::empty());
        return Err(error).context("staging resource");
    }
    #[cfg(test)]
    super::tests::interrupt("rename");
    Ok(())
}

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "android", target_vendor = "apple")
))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn stage(root: &Path, bytes: &[u8]) -> Result<String> {
        let hash = address(bytes);
        super::stage(root, [(hash.as_str(), bytes)])?;
        Ok(hash)
    }

    const BYTES: &[u8] = b"A\r\n\0\xff";
    // sha256sum on these five bytes, independent of the store's encoder.
    const HASH: &str = "1386acc7fda611cb4c325e3e14f53d06899e12e6c4fcdf3a0ef6b069c2eaa3d5";

    #[test]
    fn occupied_destination_prevents_publication_even_after_staging() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        initialize(root)?;
        let dir = root.join("objects/sha256");
        fs::write(dir.join(".stage-test"), BYTES)?;
        fs::write(dir.join(HASH), b"other")?;
        let error = publish(&directory(root, false)?, ".stage-test", HASH).unwrap_err();
        assert_eq!(error.downcast_ref::<Errno>(), Some(&Errno::EXIST));
        assert_eq!(fs::read(dir.join(HASH))?, b"other");
        Ok(())
    }

    #[test]
    fn binary_content_is_shared_and_previous_revisions_stay_readable() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        initialize(root)?;
        let dir = root.join("objects/sha256");
        assert_eq!(stage(root, BYTES)?, HASH);
        let inode = dir.join(HASH).metadata()?.ino();
        assert_eq!(stage(root, BYTES)?, HASH);
        assert_eq!(dir.join(HASH).metadata()?.ino(), inode);
        for bytes in [vec![], vec![7; 65537]] {
            let hash = stage(root, &bytes)?;
            assert_eq!(stage(root, &bytes)?, hash);
            verify(root, &hash, bytes.len() as u64)?;
            assert_eq!(read(root, &hash, bytes.len() as u64)?, bytes);
        }
        assert_eq!(fs::read_dir(dir)?.count(), 3);
        assert_eq!(read(root, HASH, 5)?, BYTES);
        Ok(())
    }

    #[test]
    fn corrupt_object_is_never_repaired_by_overwrite() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        initialize(root)?;
        let path = root.join("objects/sha256").join(HASH);
        fs::write(&path, b"wrong")?;
        for result in [
            verify(root, HASH, 5),
            read(root, HASH, 5).map(drop),
            stage(root, BYTES).map(drop),
        ] {
            assert!(result.unwrap_err().to_string().contains("digest mismatch"));
        }
        assert_eq!(fs::read(&path)?, b"wrong");
        assert!(
            verify(root, HASH, u64::MAX)
                .unwrap_err()
                .to_string()
                .contains("length")
        );
        fs::remove_file(path)?;
        assert!(read(root, HASH, 5).is_err());
        Ok(())
    }

    #[test]
    fn links_and_invalid_addresses_cannot_redirect_reads_or_publication() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        initialize(root)?;
        let dir = root.join("objects/sha256");
        let real = root.join("source");
        fs::write(&real, BYTES)?;
        for bad in ["../source", &HASH.to_uppercase(), &HASH[1..]] {
            assert!(
                read(root, bad, 5)
                    .unwrap_err()
                    .to_string()
                    .contains("invalid resource digest")
            );
        }
        let alias = dir.join(HASH);
        symlink(&real, &alias)?;
        assert!(stage(root, BYTES).is_err());
        assert!(verify(root, HASH, 5).is_err());
        fs::remove_file(&alias)?;
        fs::hard_link(&real, &alias)?;
        assert!(stage(root, BYTES).is_err());
        assert!(read(root, HASH, 5).is_err());
        fs::remove_file(&alias)?;
        fs::remove_dir(&dir)?;
        symlink(root, &dir)?;
        assert!(stage(root, BYTES).is_err());
        assert!(!root.join(HASH).exists());
        assert_eq!(fs::read(real)?, BYTES);
        Ok(())
    }
}
