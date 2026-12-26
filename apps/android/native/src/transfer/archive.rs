//! Standard uncompressed tar transport around the core's portable backup.
//! No extracted paths are chosen by the document provider. Only regular files
//! and directories under the core's expected layout enter a private scratch dir.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Component,
};
const LIMIT: u64 = 256 * 1024 * 1024;
const ENTRIES: usize = 8192;

fn unpack(file: &mut File, dir: &Path) -> Result<String> {
    let len = file.metadata()?.len();
    ensure!(
        (1536..=LIMIT).contains(&len) && len.is_multiple_of(512),
        "bad archive size"
    );
    file.rewind()?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 32768];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    file.rewind()?;
    let mut archive = tar::Archive::new(&mut *file);
    for (n, entry) in archive.entries()?.raw(true).enumerate() {
        ensure!(n < ENTRIES, "too many files");
        let mut entry = entry?;
        let name = entry.path()?.into_owned();
        ensure!(
            name.components().count() <= 24
                && name.components().all(|c| matches!(c, Component::Normal(_))),
            "invalid path"
        );
        let first = name
            .iter()
            .next()
            .and_then(|s| s.to_str())
            .context("invalid filename")?;
        ensure!(
            matches!(
                first,
                "mcbtodo-workspace.json"
                    | "workspace.sqlite3"
                    | "files.jsonl"
                    | "objects"
                    | "files"
            ),
            "unexpected file"
        );
        let output = dir.join(&name);
        match entry.header().entry_type() {
            tar::EntryType::Directory if entry.size() == 0 => {
                fs::DirBuilder::new().mode(0o700).create(output)?
            }
            tar::EntryType::Regular => {
                let mut dest = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(output)?;
                ensure!(
                    io::copy(&mut entry, &mut dest)? == entry.size(),
                    "truncated entry"
                );
            }
            _ => anyhow::bail!("unsupported entry"),
        }
    }
    // The reader consumes the first zero record. Require a complete second
    // record and reject trailing concatenated content.
    let mut tail = [0u8; 512];
    file.read_exact(&mut tail)?;
    ensure!(
        tail == [0; 512] && file.stream_position()? == len,
        "invalid archive trailer"
    );
    Ok(hex::encode(digest.finalize()))
}
pub(super) fn import(input: &Path, path: &Path) -> Result<String> {
    ensure!(input.symlink_metadata()?.is_file(), "invalid file");
    let scratch = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(path.parent().context("missing parent")?)?;
    let sha = unpack(&mut File::open(input)?, scratch.path())?;
    Workspace::restore(scratch.path(), path)?;
    Ok(sha)
}
pub(super) fn export(db: &Workspace, out: &Path) -> Result<String> {
    let parent = out.parent().context("missing parent")?;
    let dir = tempfile::tempdir_in(parent)?;
    let backup = dir.path().join("backup");
    let snapshot = db.backup(&backup)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut tar = tar::Builder::new(file.as_file_mut());
        tar.follow_symlinks(false);
        tar.append_dir_all("", &backup)?;
        tar.finish()?;
    }
    let check = dir.path().join("extracted");
    fs::DirBuilder::new().mode(0o700).create(&check)?;
    let sha = unpack(file.as_file_mut(), &check)?;
    let restored = Workspace::restore(&check, &dir.path().join("verified"))?;
    ensure!(snapshot == restored.snapshot, "backup verification failed");
    file.as_file().sync_all()?;
    file.persist(out)?;
    Ok(sha)
}
