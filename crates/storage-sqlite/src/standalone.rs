//! Standalone SQLite copies for offline workspace transfer. No owner files
//! or process-specific shared-memory indexes belong in a backup.
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::{fs::File, io::Read, path::Path};

pub(crate) fn capture_from(from: &Connection, destination: &Path) -> Result<()> {
    let mut to = open(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    ensure!(
        Backup::new(from, &mut to)?.step(-1)? == StepResult::Done,
        "SQLite snapshot could not acquire its locks"
    );
    to.pragma_update(None, "journal_mode", "DELETE")?;
    to.close().map_err(|(_, error)| error)?;
    // Windows requires write access for FlushFileBuffers.
    File::options().write(true).open(destination)?.sync_all()?;
    Ok(())
}

pub(crate) fn check_standalone(path: &Path) -> Result<()> {
    ensure!(
        path.is_file(),
        "expected database file at {}",
        path.display()
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        match std::fs::symlink_metadata(&sidecar) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => anyhow::bail!("unexpected SQLite sidecar {sidecar:?}"),
        }
    }
    // SQLite may create WAL and shared-memory files even on read-only open.
    // Its write and read versions at offsets 18 and 19 must both be 1.
    let mut header = [0; 20];
    File::open(path)?.read_exact(&mut header)?;
    ensure!(
        &header[..16] == b"SQLite format 3\0",
        "invalid SQLite snapshot header"
    );
    ensure!(header[18..] == [1, 1], "SQLite snapshot is not standalone");
    Ok(())
}

pub(crate) fn open(path: &Path, access: OpenFlags) -> Result<Connection> {
    let db = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .with_context(|| format!("opening SQLite database {}", path.display()))?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}
