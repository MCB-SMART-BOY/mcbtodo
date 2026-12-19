//! One durable file contains a baseline and whole transaction groups. The
//! optional checkpoint only saves decoding/replaying its verified prefix.
//! All methods run under the authority's exclusive lock.
use super::*;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use tempfile::NamedTempFile;

pub(super) const LOG: &str = "authority.log";
pub(super) const CACHE: &str = "authority.checkpoint";
const BASE: &[u8; 8] = b"MCBBASE1";
const GROUP: &[u8; 8] = b"MCBTXNS1";
const SNAP: &[u8; 8] = b"MCBSNAP1";
const HEADER: usize = 56;
const MAX_BODY: u64 = 256 * 1024 * 1024;

// The directory lock is cooperative. Catch same-size rewrites visible in
// the file timestamps between operations without reading the entire log.
#[derive(PartialEq, Eq)]
struct Stamp {
    modified: (i64, i64),
    changed: (i64, i64),
}

fn stamp(dir: &Path, handle: &File, length: u64) -> Result<Stamp> {
    let file = handle.metadata()?;
    let path = fs::symlink_metadata(dir.join(LOG))?;
    ensure!(
        path.is_file() && file.len() == length && path.len() == length,
        "authority log length changed"
    );
    let at = |meta: &fs::Metadata| Stamp {
        modified: (meta.mtime(), meta.mtime_nsec()),
        changed: (meta.ctime(), meta.ctime_nsec()),
    };
    ensure!(
        file.nlink() == 1
            && file.ino() == path.ino()
            && file.dev() == path.dev()
            && at(&file) == at(&path),
        "authority log replaced or changed"
    );
    Ok(at(&file))
}

pub(super) struct Log {
    stamp: Stamp,
    dir: PathBuf,
    file: File,
    offset: u64,
    prefix: blake3::Hasher,
    baseline: [u8; 32],
    floor: u64,
    // (exclusive previous version, frame offset), one entry per group.
    index: Vec<(u64, u64)>,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint<S, I> {
    state: S,
    index: I,
    offset: u64,
    baseline: [u8; 32],
    prefix: [u8; 32],
}
type Cached = Checkpoint<State, Vec<(u64, u64)>>;

fn frame(kind: &[u8; 8], body: &impl Serialize) -> Result<Vec<u8>> {
    let mut data = vec![0; HEADER];
    serde_json::to_writer(&mut data, body)?;
    seal(kind, data)
}

// Compact JSON escapes newlines in strings. A single group checksum covers
// every row; a paged reader only decodes the ones it actually returns.
fn group(commits: &[Commit]) -> Result<Vec<u8>> {
    let mut data = vec![0; HEADER];
    for (i, commit) in commits.iter().enumerate() {
        if i > 0 {
            data.push(b'\n');
        }
        serde_json::to_writer(&mut data, commit)?;
    }
    seal(GROUP, data)
}

fn seal(kind: &[u8; 8], mut data: Vec<u8>) -> Result<Vec<u8>> {
    let len = (data.len() - HEADER) as u64;
    ensure!(len <= MAX_BODY, "oversized authority frame");
    let hash = blake3::hash(&data[HEADER..]);
    data[..8].copy_from_slice(kind);
    data[8..16].copy_from_slice(&len.to_le_bytes());
    data[16..24].copy_from_slice(&(!len).to_le_bytes());
    data[24..HEADER].copy_from_slice(hash.as_bytes());
    Ok(data)
}

// None is reserved for a physically short final frame. Complete frames
// with a bad header, digest, JSON or commit chain are never repairable.
fn read_frame(
    input: &mut impl Read,
    remaining: u64,
    kind: &[u8; 8],
    data: &mut Vec<u8>,
) -> Result<Option<()>> {
    let header_len = remaining.min(HEADER as u64) as usize;
    data.resize(header_len, 0);
    input.read_exact(data)?;
    let magic = header_len.min(8);
    ensure!(
        data[..magic] == kind[..magic],
        "invalid authority frame type"
    );
    if header_len < HEADER {
        return Ok(None);
    }
    let len = u64::from_le_bytes(data[8..16].try_into()?);
    ensure!(
        len > 0 && len <= MAX_BODY && data[16..24] == (!len).to_le_bytes(),
        "bad authority frame length"
    );
    if len > remaining - HEADER as u64 {
        return Ok(None);
    }
    data.resize(HEADER + len as usize, 0);
    input.read_exact(&mut data[HEADER..])?;
    ensure!(
        data[24..HEADER] == *blake3::hash(&data[HEADER..]).as_bytes(),
        "authority frame checksum mismatch"
    );
    Ok(Some(()))
}

// Re-check the actual bytes on disk before trusting a cached prefix or
// discarding history. This costs a sequential scan without decoding records.
fn verify_prefix(
    prefix: &mut blake3::Hasher,
    input: impl Read,
    bytes: u64,
    expected: [u8; 32],
) -> Result<()> {
    let mut bounded = input.take(bytes);
    prefix.update_reader(&mut bounded)?;
    ensure!(
        bounded.limit() == 0 && *prefix.finalize().as_bytes() == expected,
        "authority log prefix mismatch"
    );
    Ok(())
}

fn regular(path: &Path, writer: bool) -> Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(metadata.is_file(), "expected regular authority file");
    let mut options = File::options();
    options.read(true).append(writer);
    ensure!(metadata.nlink() == 1, "aliased authority file");
    options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    Ok(options.open(path)?)
}

fn staged(dir: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

fn cache(dir: &Path) -> Result<Cached> {
    let mut file = regular(&dir.join(CACHE), false)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    read_frame(&mut file, size, SNAP, &mut data)?.context("incomplete checkpoint")?;
    ensure!(size == data.len() as u64, "trailing checkpoint bytes");
    Ok(serde_json::from_slice(&data[HEADER..])?)
}

impl Log {
    pub(super) fn create(dir: &Path, initial: &State) -> Result<Self> {
        Self::install(dir, initial, false)
    }

    fn install(dir: &Path, state: &State, replacing: bool) -> Result<Self> {
        // A new nonce makes every compaction distinguishable from the
        // previous physical log even if the logical state did not change.
        let data = frame(BASE, &(Id::new_v4(), state))?;
        let temp = staged(dir, &data)?;
        let path = dir.join(LOG);
        if replacing {
            interrupt("log-compact-staged");
            temp.persist(&path)?;
            interrupt("log-compact-installed");
        } else {
            temp.persist_noclobber(&path)?;
        }
        File::open(dir)?.sync_all()?;
        if replacing {
            interrupt("log-compact-synced");
        }
        let file = regular(&path, true)?;
        Ok(Self {
            stamp: stamp(dir, &file, data.len() as u64)?,
            dir: dir.to_owned(),
            file,
            offset: data.len() as u64,
            prefix: blake3::Hasher::new().update(&data).clone(),
            baseline: data[24..HEADER].try_into()?,
            floor: state.head.version,
            index: Vec::new(),
        })
    }

    pub(super) fn open(
        dir: &Path,
        repair: Option<&Cursor>,
        manifest: &Manifest,
    ) -> Result<(Self, State, u64)> {
        let mut file = regular(&dir.join(LOG), true)?;
        let size = file.metadata()?.len();
        let mut times = stamp(dir, &file, size)?;
        let mut reader = BufReader::with_capacity(64 * 1024, &mut file);
        let mut data = Vec::new();
        read_frame(&mut reader, size, BASE, &mut data)?.context("incomplete authority baseline")?;
        let baseline = data[24..HEADER].try_into()?;
        let mut prefix = blake3::Hasher::new();
        prefix.update(&data);
        let mut offset = data.len() as u64;
        let mut index = Vec::new();
        let mut state = if let Ok(cached) = cache(dir)
            && cached.baseline == baseline
        {
            ensure!(
                (offset..=size).contains(&cached.offset),
                "authority log shorter than checkpoint"
            );
            verify_prefix(
                &mut prefix,
                &mut reader,
                cached.offset - offset,
                cached.prefix,
            )?;
            offset = cached.offset;
            index = cached.index;
            cached.state
        } else {
            serde_json::from_slice::<(Id, State)>(&data[HEADER..])?.1
        };
        let floor = index.first().map_or(state.head.version, |&(v, _)| v);
        while offset < size {
            if read_frame(&mut reader, size - offset, GROUP, &mut data)?.is_none() {
                ensure!(
                    repair == Some(&state.head),
                    "incomplete final transaction, verify prefix before explicit repair"
                );
                state.validate_manifest(manifest)?;
                drop(reader);
                ensure!(
                    stamp(dir, &file, size)? == times,
                    "authority log changed during replay"
                );
                quarantine(dir, &mut file, offset)?;
                times = stamp(dir, &file, offset)?;
                break;
            }
            index.push((state.head.version, offset));
            for row in data[HEADER..].split(|b| *b == b'\n') {
                state.replay(&serde_json::from_slice(row)?)?;
            }
            prefix.update(&data);
            offset += data.len() as u64;
        }
        // A previous owner may have exited between writing the frame and
        // syncing it, or between renaming a compacted log and syncing the dir.
        file.sync_all()?;
        File::open(dir)?.sync_all()?;
        let log = Self {
            stamp: times,
            dir: dir.to_owned(),
            file,
            offset,
            prefix,
            baseline,
            floor,
            index,
        };
        log.check_file()?;
        Ok((log, state, floor))
    }

    fn check_file(&self) -> Result<()> {
        ensure!(
            stamp(&self.dir, &self.file, self.offset)? == self.stamp,
            "authority log changed outside the owner"
        );
        Ok(())
    }

    pub(super) fn append(&mut self, commits: &[Commit]) -> Result<()> {
        let first = commits.first().context("empty transaction")?;
        let data = group(commits)?;
        self.check_file()?;
        if INTERRUPT.get().is_some_and(|point| point == "log-partial") {
            self.file
                .write_all(&data[..HEADER + (data.len() - HEADER) / 2])?;
            std::process::exit(73);
        }
        self.file.write_all(&data)?;
        interrupt("log-written");
        self.file.sync_all()?;
        interrupt("log-synced");
        self.index.push((first.request.parent.version, self.offset));
        self.offset += data.len() as u64;
        self.stamp = stamp(&self.dir, &self.file, self.offset)?;
        self.prefix.update(&data);
        Ok(())
    }

    pub(super) fn read(&mut self, after: u64, limit: usize) -> Result<Vec<Commit>> {
        self.check_file()?;
        ensure!(after >= self.floor, "cursor before log floor");
        let Some(i) = self
            .index
            .partition_point(|&(v, _)| v <= after)
            .checked_sub(1)
        else {
            return Ok(Vec::new());
        };
        let (mut previous, mut offset) = self.index[i];
        self.file.seek(SeekFrom::Start(offset))?;
        let mut input = BufReader::with_capacity(64 * 1024, &self.file);
        let mut data = Vec::new();
        let mut out = Vec::with_capacity(limit.min(1024));
        while offset < self.offset && out.len() < limit {
            read_frame(&mut input, self.offset - offset, GROUP, &mut data)?
                .context("incomplete group")?;
            for row in data[HEADER..].split(|b| *b == b'\n') {
                if previous >= after {
                    out.push(serde_json::from_slice(row)?);
                    if out.len() == limit {
                        break;
                    }
                }
                previous += 1;
            }
            offset += data.len() as u64;
        }
        Ok(out)
    }

    pub(super) fn checkpoint(&mut self, state: &State) -> Result<()> {
        self.check_file()?;
        let data = frame(
            SNAP,
            &Checkpoint {
                state,
                index: &self.index,
                offset: self.offset,
                baseline: self.baseline,
                prefix: *self.prefix.finalize().as_bytes(),
            },
        )?;
        let temp = staged(&self.dir, &data)?;
        interrupt("log-checkpoint-staged");
        temp.persist(self.dir.join(CACHE))?;
        interrupt("log-checkpoint-installed");
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }

    pub(super) fn compact(&mut self, state: &State) -> Result<()> {
        self.check_file()?;
        self.file.rewind()?;
        verify_prefix(
            &mut blake3::Hasher::new(),
            &mut self.file,
            self.offset,
            *self.prefix.finalize().as_bytes(),
        )?;
        self.check_file()?;
        *self = Self::install(&self.dir, state, true)?;
        match fs::remove_file(self.dir.join(CACHE)) {
            Ok(()) => File::open(&self.dir)?.sync_all()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }
}

// Caller supplies an independently known cursor. Preserve every discarded
// byte durably before changing the log, even when repair itself is interrupted.
fn quarantine(dir: &Path, file: &mut File, offset: u64) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    let mut saved = NamedTempFile::new_in(dir)?;
    io::copy(file, &mut saved)?;
    saved.as_file().sync_all()?;
    saved.persist_noclobber(dir.join(format!("authority.torn.{}", Id::new_v4())))?;
    File::open(dir)?.sync_all()?;
    interrupt("log-tail-preserved");
    file.set_len(offset)?;
    interrupt("log-tail-truncated");
    file.sync_all()?;
    Ok(())
}

mod tests {
    use super::*;

    fn initial() -> Result<State> {
        State::initial(
            Identity {
                workspace: Id::new_v4(),
                epoch: Id::new_v4(),
                mode: Mode::Open,
            },
            vec![],
            BTreeMap::new(),
            &[],
        )
    }

    fn manifest(state: &State) -> Manifest {
        Manifest {
            format: 1,
            engine: Engine::Log,
            initial: state.head.clone(),
            prior_events: vec![],
        }
    }

    #[test]
    fn explicit_repair_preserves_only_a_physical_short_tail() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(LOG);
        let state = initial()?;
        let metadata = manifest(&state);
        drop(Log::create(dir.path(), &state)?);
        let original = fs::read(&path)?;
        let mut tail = frame(GROUP, &"invalid commit")?;
        let append = |bytes: &[u8]| File::options().append(true).open(&path)?.write_all(bytes);
        append(&tail)?;
        // A whole, checksummed frame with the wrong payload is corruption.
        assert!(Log::open(dir.path(), Some(&state.head), &metadata).is_err());
        assert_eq!(fs::read(&path)?, [&original[..], &tail[..]].concat());
        fs::write(&path, &original)?;
        tail.pop();
        append(&tail)?;
        assert!(Log::open(dir.path(), None, &metadata).is_err());
        assert!(Log::open(dir.path(), Some(&initial()?.head), &metadata).is_err());
        assert_eq!(fs::read(&path)?, [&original[..], &tail[..]].concat());
        let mut wrong = manifest(&state);
        wrong.initial.digest = hash(b"wrong genesis");
        assert!(Log::open(dir.path(), Some(&state.head), &wrong).is_err());
        assert_eq!(fs::read(&path)?, [&original[..], &tail[..]].concat());
        let (_, recovered, floor) = Log::open(dir.path(), Some(&state.head), &metadata)?;
        assert_eq!(recovered, state);
        assert_eq!(floor, 0);
        assert_eq!(fs::read(&path)?, original);
        let saved = fs::read_dir(dir.path())?
            .collect::<io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("authority.torn.")
            })
            .collect::<Vec<_>>();
        assert_eq!(saved.len(), 1);
        assert_eq!(fs::read(saved[0].path())?, tail);
        assert_eq!(Log::open(dir.path(), None, &metadata)?.1, state);
        Ok(())
    }

    #[test]
    fn incomplete_frame_and_corrupt_frame_are_distinct() -> Result<()> {
        let data = frame(GROUP, &"row")?;
        let mut buffer = vec![];
        for cut in 1..data.len() {
            assert!(read_frame(&mut &data[..cut], cut as u64, GROUP, &mut buffer)?.is_none());
        }
        for pos in [0, 8, 16, 24, HEADER, data.len() - 1] {
            let mut bytes = data.clone();
            bytes[pos] ^= 1;
            assert!(
                read_frame(
                    &mut bytes.as_slice(),
                    bytes.len() as u64,
                    GROUP,
                    &mut buffer
                )
                .is_err()
            );
        }
        let mut oversized = data;
        let len = MAX_BODY + 1;
        oversized[8..16].copy_from_slice(&len.to_le_bytes());
        oversized[16..24].copy_from_slice(&(!len).to_le_bytes());
        assert!(read_frame(&mut oversized.as_slice(), u64::MAX, GROUP, &mut buffer).is_err());
        Ok(())
    }

    #[test]
    fn checkpoint_pages_bind_to_one_verified_physical_log() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(LOG);
        let cache_path = dir.path().join(CACHE);
        let mut state = initial()?;
        let metadata = manifest(&state);
        let mut log = Log::create(dir.path(), &state)?;
        let mut groups = vec![];
        for n in [3, 2, 4] {
            let mut batch = vec![];
            for _ in 0..n {
                let id = Id::new_v4();
                let doc = Document::from_source(
                    format!("work-items/{id}.md"),
                    format!(
                        "---\nschema: mcbtodo.work-item/v2\nid: {id}\n---\n\n# {id}\n\nMultiline\nbody\n"
                    ),
                )?;
                let request = Request {
                    id: Id::new_v4(),
                    parent: state.head.clone(),
                    origin: Origin::Application,
                    changes: vec![Change {
                        id,
                        before: None,
                        after: Some(doc),
                    }],
                    events: vec![],
                };
                let record = Commit {
                    receipt: request.receipt()?,
                    request,
                };
                state.replay(&record)?;
                batch.push(record);
            }
            log.append(&batch)?;
            groups.extend(batch);
            if n == 2 {
                log.checkpoint(&state)?;
            }
        }
        drop(log);
        let checkpoint = fs::read(&cache_path)?;
        let bytes = fs::read(&path)?;
        let mut bad = bytes.clone();
        // Damage in the cached prefix cannot be hidden by a valid snapshot.
        let start = cache(dir.path())?.index[0].1 as usize;
        bad[start + HEADER] ^= 1;
        fs::write(&path, &bad)?;
        assert!(Log::open(dir.path(), None, &metadata).is_err());
        fs::write(&path, &bytes[..start])?;
        assert!(Log::open(dir.path(), None, &metadata).is_err());
        fs::write(&path, &bytes)?;
        let (mut log, reloaded, floor) = Log::open(dir.path(), None, &metadata)?;
        assert_eq!(reloaded, state);
        assert_eq!(floor, 0);
        for from in 0..groups.len() {
            assert_eq!(
                log.read(from as u64, 3)?,
                groups[from..(from + 3).min(groups.len())]
            );
        }
        drop(log);
        fs::write(&cache_path, b"broken cache")?;
        let (mut log, reloaded, floor) = Log::open(dir.path(), None, &metadata)?;
        assert_eq!(reloaded, state);
        assert_eq!(floor, 0);
        fs::write(&path, &bad)?;
        // Deterministically change the timestamp even on coarse clocks.
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(std::time::UNIX_EPOCH)?;
        assert!(log.append(&groups[..1]).is_err());
        assert!(log.checkpoint(&state).is_err());
        assert!(log.compact(&state).is_err());
        assert_eq!(fs::read(&path)?, bad);
        drop(log);
        fs::write(&path, &bytes)?;
        let (mut log, _, _) = Log::open(dir.path(), None, &metadata)?;
        log.compact(&state)?;
        drop(log);
        // Crash after switching log but before invalidating the old cache.
        fs::write(&cache_path, &checkpoint)?;
        let (_, reloaded, floor) = Log::open(dir.path(), None, &metadata)?;
        assert_eq!(reloaded, state);
        assert_eq!(floor, state.head.version);
        Ok(())
    }
}
