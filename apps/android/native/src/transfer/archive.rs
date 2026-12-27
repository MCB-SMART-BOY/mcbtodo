//! Standard uncompressed tar transport around the core's portable backup.
//! No extracted paths are chosen by the document provider. Only regular files
//! and directories under the core's expected layout enter a private scratch dir.
use super::*;
use crate::handoff::Failure;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Component,
};
const LIMIT: u64 = 256 * 1024 * 1024;
const ENTRIES: usize = 8192;

const HANDOFF: &str = "android-handoff.json";
const MAX_RECORD: u64 = 4 * 1024 * 1024;

fn unpack(file: &mut File, dir: &Path) -> Result<(String, Option<Vec<u8>>)> {
    let mut note = None;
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
        if name == Path::new(HANDOFF) {
            ensure!(
                n == 0
                    && entry.header().entry_type() == tar::EntryType::Regular
                    && entry.size() <= MAX_RECORD,
                "invalid handoff"
            );
            let mut bytes = vec![];
            entry.read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 == entry.size(), "truncated handoff");
            note = Some(bytes);
            continue;
        }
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
    Ok((hex::encode(digest.finalize()), note))
}
pub(super) fn import(input: &Path, path: &Path) -> Result<String> {
    let (digest, note, _) = restore(input, path, false)?;
    ensure!(note.is_none(), "unexpected handoff");
    Ok(digest)
}

pub(crate) fn restore(
    input: &Path,
    path: &Path,
    bundle: bool,
) -> Result<(String, Option<Vec<u8>>, Cursor)> {
    ensure!(input.symlink_metadata()?.is_file(), "invalid file");
    let scratch = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(path.parent().context("missing parent")?)?;
    let (sha, note) = unpack(&mut File::open(input)?, scratch.path())?;
    ensure!(note.is_some() == bundle, "different archive kind");
    let original = Workspace::restore(scratch.path(), path)?.snapshot.cursor;
    Ok((sha, note, original))
}
pub(super) fn export(db: &Workspace, out: &Path) -> Result<String> {
    export_with(db, out, None)
}

pub(crate) fn export_with(db: &Workspace, out: &Path, note: Option<&[u8]>) -> Result<String> {
    let parent = out.parent().context("missing parent")?;
    let dir = tempfile::tempdir_in(parent).context(Failure::Archive)?;
    let backup = dir.path().join("backup");
    let snapshot = db.backup(&backup).context(Failure::Snapshot)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).context(Failure::Archive)?;
    let check = dir.path().join("extracted");
    let sha = pack(&backup, file.as_file_mut(), note, &check)?;
    let restored =
        Workspace::restore(&check, &dir.path().join("verified")).context(Failure::Verification)?;
    ensure!(snapshot == restored.snapshot, Failure::Verification);
    file.as_file().sync_all().context(Failure::Publish)?;
    file.persist(out).context(Failure::Publish)?;
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .context(Failure::Sync)?;
    Ok(sha)
}

/// Reopen the exact bytes destined for the document picker. The caller
/// checks restoration of the extracted workspace before publishing the file.
pub(crate) fn pack(
    backup: &Path,
    file: &mut File,
    note: Option<&[u8]>,
    check: &Path,
) -> Result<String> {
    write_archive(backup, file, note).context(Failure::Archive)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(check)
        .context(Failure::Verification)?;
    let (sha, read_back) = unpack(file, check).context(Failure::Verification)?;
    ensure!(read_back.as_deref() == note, Failure::Verification);
    Ok(sha)
}

fn write_archive(backup: &Path, file: &mut File, note: Option<&[u8]>) -> Result<()> {
    let mut tar = tar::Builder::new(file);
    tar.follow_symlinks(false);
    if let Some(bytes) = note {
        ensure!(bytes.len() as u64 <= MAX_RECORD, "handoff too large");
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o600);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, HANDOFF, bytes)?;
    }
    tar.append_dir_all("", backup)?;
    tar.finish()?;
    Ok(())
}
