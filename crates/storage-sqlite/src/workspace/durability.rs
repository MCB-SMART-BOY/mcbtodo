//! The receipt chain is the sole decision history. Acknowledgments leave a
//! fixed-size lower bound outside SQLite so loss of a WAL tail is detectable.
//! Neither slot contains user data or an independently replayable transaction.
use super::*;
use std::io::{Read, Seek, SeekFrom, Write};

const CONFIRMED: &str = "confirmed";
const STRIDE: u64 = 4096;
const SIZE: usize = 8 + 32 + 32;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Point {
    position: u64,
    seal: [u8; 32],
}

impl Point {
    fn new(position: u64, seal: &str) -> Result<Self> {
        let mut value = Self {
            position,
            seal: [0; 32],
        };
        hex::decode_to_slice(seal, &mut value.seal)?;
        Ok(value)
    }

    fn offset(self) -> u64 {
        (self.position % 2) * STRIDE
    }

    fn encode(self) -> [u8; SIZE] {
        let mut record = [0; SIZE];
        record[..8].copy_from_slice(&self.position.to_le_bytes());
        record[8..40].copy_from_slice(&self.seal);
        let sum = Sha256::digest(&record[..40]);
        record[40..].copy_from_slice(&sum);
        record
    }

    fn read(file: &mut File, offset: u64) -> Result<Option<Self>> {
        let mut bytes = [0; SIZE];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes)?;
        let value = Self {
            position: u64::from_le_bytes(bytes[..8].try_into()?),
            seal: bytes[8..40].try_into()?,
        };
        Ok(
            ((value.position == 0 || value.offset() == offset) && value.encode() == bytes)
                .then_some(value),
        )
    }
}

pub(super) struct Confirmation {
    file: File,
    inode: (u64, u64),
    latest: Point,
    other: Option<Point>,
}

impl Confirmation {
    pub fn read(control: &Path) -> Result<Self> {
        let path = control.join(CONFIRMED);
        let inode = identity(&path)
            .context("missing or invalid workspace confirmation, restore a verified backup")?;
        let mut file = private_options().read(true).write(true).open(&path)?;
        let opened = FileStamp::opened(&path, &file)?;
        ensure!(
            opened.id == inode && opened.len == STRIDE * 2,
            "invalid workspace confirmation"
        );
        let a = Point::read(&mut file, 0)?;
        let b = Point::read(&mut file, STRIDE)?;
        let (latest, other) = match (a, b) {
            (Some(a), Some(b)) if a.position > b.position => (a, Some(b)),
            (Some(a), None) => (a, None),
            (a, Some(b)) => (b, a),
            (None, None) => anyhow::bail!("unreadable workspace confirmation"),
        };
        Ok(Self {
            file,
            inode,
            latest,
            other,
        })
    }

    pub fn check(&self, control: &Path) -> Result<()> {
        let path = control.join(CONFIRMED);
        let stamp = FileStamp::path(&path)?;
        ensure!(
            stamp.id == self.inode && stamp.len == STRIDE * 2,
            "workspace confirmation replaced"
        );
        Ok(())
    }

    pub fn install(control: &Path, owner: &OwnerLock, position: u64, seal: &str) -> Result<()> {
        let path = control.join(CONFIRMED);
        let mut file = private_options().create_new(true).write(true).open(&path)?;
        file.set_len(STRIDE * 2)?;
        let point = Point::new(position, seal)?;
        // Both records are valid from installation, including on imported
        // snapshots. The initial spare uses a reserved zero position.
        let spare = Point {
            position: 0,
            seal: [0; 32],
        };
        file.seek(SeekFrom::Start(STRIDE - point.offset()))?;
        file.write_all(&spare.encode())?;
        file.seek(SeekFrom::Start(point.offset()))?;
        file.write_all(&point.encode())?;
        file.sync_all()?;
        owner.sync_all()?;
        Ok(())
    }

    pub fn advance(&mut self, control: &Path, owner: &OwnerLock, seal: &str) -> Result<()> {
        owner.check(control)?;
        self.check(control)?;
        ensure!(
            Point::read(&mut self.file, self.latest.offset())? == Some(self.latest),
            "workspace confirmation changed"
        );
        let next = Point::new(self.latest.position + 1, seal)?;
        self.file.seek(SeekFrom::Start(next.offset()))?;
        self.file.write_all(&next.encode())?;
        #[cfg(test)]
        tests::stop("written");
        self.file.sync_data()?;
        #[cfg(test)]
        tests::stop("synced");
        self.other = Some(self.latest);
        self.latest = next;
        self.check(control)
    }

    pub fn recover(
        &mut self,
        control: &Path,
        owner: &OwnerLock,
        position: u64,
        previous: &str,
        seal: &str,
    ) -> Result<()> {
        if self.latest == Point::new(position, seal)? {
            // A torn in-flight update can only target the slot *after*
            // the last synced decision. Do not silently fall back if the
            // database is also missing that update.
            ensure!(self.other.is_some_and(|p| p.position==0 || p.position.checked_add(1)==Some(position)),
                "damaged workspace confirmation");
        } else {
            ensure!(
                position > 1 && self.latest == Point::new(position - 1, previous)?,
                "workspace lost or diverged from confirmed decisions, preserve files and restore a verified backup"
            );
            self.advance(control, owner, seal)?;
        }
        Ok(())
    }
}
impl Store {
    pub fn seal(&self) -> &str {
        &self.seal
    }

    /// Capture via the resident connection so committed WAL frames are included.
    pub fn snapshot(&self, destination: &Path) -> Result<()> {
        self.check()?;
        #[cfg(windows)]
        let _directory = mcbtodo_platform::private_file::private_directory(
            destination.parent().context("missing snapshot directory")?,
        )?;
        private_options()
            .create_new(true)
            .write(true)
            .open(destination)?;
        crate::standalone::capture_from(&self.db, destination)?;
        self.check()?;
        crate::standalone::check_standalone(destination)?;
        let db = Connection::open_with_flags(
            destination,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.pragma_update(None, "trusted_schema", false)?;
        let (head, seal) = history::inspect(&db)?;
        ensure!(
            head == self.head && seal == self.seal,
            "snapshot decision mismatch"
        );
        Ok(())
    }

    /// On an unpublished copy only. A live root must never regenerate a
    /// missing confirmation from a possibly rolled-back database.
    pub fn install_snapshot(
        control: &Path,
        owner: &OwnerLock,
        cursor: &Cursor,
        seal: &str,
    ) -> Result<()> {
        owner.check(control)?;
        let path = control.join("workspace.sqlite3");
        identity(&path)?;
        crate::standalone::check_standalone(&path)?;
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
        let position =
            u64::try_from(db.query_row("SELECT max(position) FROM receipts", [], |r| {
                r.get::<_, i64>(0)
            })?)?;
        let (head, found) = history::inspect(&db)?;
        ensure!(
            &head == cursor && found == seal,
            "backup cursor or decision mismatch"
        );
        let mode: String = db.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        ensure!(mode == "wal", "cannot initialize recovered database");
        db.close().map_err(|(_, e)| e)?;
        private_options().write(true).open(path)?.sync_all()?;
        Confirmation::install(control, owner, position, seal)?;
        Ok(())
    }
}
