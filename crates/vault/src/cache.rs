//! Derived data only. A checkpoint is never a source of paths, Markdown
//! revisions, authorization, or graph edges independent of those revisions.
//! Validate the whole file before decoding a single cached object.
use crate::{
    Documents, Kind, Metadata, Vault,
    coverage::{CaptureTimings, Input},
    document::Parsed,
};
use anyhow::{Result, ensure};
use chrono_tz::Tz;
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

// Bump for parser, document interpretation or encoding changes, even if
// Cargo's package version is unchanged. No migration for derived data.
const FORMAT: &[u8] = b"mcbtodo/typed-documents/4";
const MAX_BYTES: usize = 256 << 20;
const DELTA: &str = "changes.bin";
const FILE: &str = "documents.bin";
type Digest = [u8; 32];

#[derive(Debug, Default, Serialize, Clone)]
pub struct CacheTimings {
    pub hits: usize,
    pub bytes: usize,
    pub read_ns: u64,
    pub authenticate_ns: u64,
    pub fingerprint_ns: u64,
    pub decode_ns: u64,
    pub encode_ns: u64,
    pub publish_ns: u64,
    pub written: usize,
    pub rejected: bool,
    pub write_failed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Policy {
    #[cfg(test)]
    ByContent,
    #[cfg(test)]
    Snapshot,
    Incremental,
}

pub(crate) struct Cache {
    directory: PathBuf,
    #[cfg(target_os = "linux")]
    pinned: Option<fs::File>,
    key: Digest,
    pub(crate) policy: Policy,
    #[cfg(test)]
    pub(crate) format: &'static [u8],
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

fn frame(hash: &mut blake3::Hasher, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn fingerprint(input: &Input, stats: &mut CacheTimings) -> (Digest, Vec<Digest>) {
    let start = Instant::now();
    let mut manifest = blake3::Hasher::new();
    let keys = input
        .files
        .iter()
        .map(|(path, (kind, rev))| {
            let key = *blake3::Hasher::new()
                .update(&[*kind as u8])
                .update(rev.source_bytes().as_bytes())
                .finalize()
                .as_bytes();
            frame(&mut manifest, path.as_os_str().as_encoded_bytes());
            manifest.update(&key);
            key
        })
        .collect();
    stats.fingerprint_ns += elapsed(start);
    (*manifest.finalize().as_bytes(), keys)
}

fn encode(out: &mut Vec<u8>, (title, meta): &Parsed) -> Result<()> {
    macro_rules! save {
        ($data:expr) => {
            serde_json::to_writer(out, &(title, $data))?
        };
    }
    match meta {
        Metadata::Project(d) => save!(d),
        Metadata::Task(d) => save!(d),
        Metadata::WorkItem(d) => save!(d),
        Metadata::WorkSchedule(d) => save!(d),
        Metadata::TimeBlock(d) => save!(d),
        Metadata::Unit(d) => save!(d),
        Metadata::Reminder(d) => save!(d),
        Metadata::Event(d) => save!(d),
        Metadata::Inbox(d) => save!(d),
    }
    Ok(())
}

fn decode(kind: Kind, bytes: &[u8]) -> Result<Parsed> {
    macro_rules! load {
        ($variant:ident) => {{
            let (title, data) = serde_json::from_slice(bytes)?;
            (title, Metadata::$variant(data))
        }};
    }
    Ok(match kind {
        Kind::Project => load!(Project),
        Kind::Task => load!(Task),
        Kind::WorkItem => load!(WorkItem),
        Kind::WorkSchedule => load!(WorkSchedule),
        Kind::TimeBlock => load!(TimeBlock),
        Kind::Unit => load!(Unit),
        Kind::Reminder => load!(Reminder),
        Kind::Event => load!(Event),
        Kind::Inbox => load!(Inbox),
    })
}

fn take<const N: usize>(input: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = input.split_first_chunk::<N>()?;
    *input = tail;
    Some(*head)
}

fn record<'a>(bytes: &mut &'a [u8]) -> Option<(Digest, &'a [u8])> {
    let key = take(bytes)?;
    let len = u32::from_le_bytes(take(bytes)?) as usize;
    let (item, tail) = bytes.split_at_checked(len)?;
    *bytes = tail;
    Some((key, item))
}

pub(super) struct Checkpoint {
    stats: CacheTimings,
    inventory: Digest,
    keys: Vec<Digest>,
    base: Vec<u8>,
    overlay: Vec<u8>,
}

impl Checkpoint {
    pub(super) fn exact(&self) -> bool {
        self.base.starts_with(&self.inventory) || self.overlay.starts_with(&self.inventory)
    }
}

fn overlay_signer(sign: &blake3::Hasher, base: &[u8]) -> blake3::Hasher {
    let mut hash = sign.clone();
    hash.update(b"overlay").update(&base[..32]);
    hash
}

impl Cache {
    pub(crate) fn new(directory: PathBuf, key: Digest) -> Self {
        // Keep the checked directory alive across capture and publication.
        // Follow no replacement name, even if it later becomes a normal directory.
        #[cfg(target_os = "linux")]
        let pinned = {
            use rustix::fs::{Mode, OFlags};
            use std::os::unix::fs::MetadataExt;
            rustix::fs::open(
                &directory,
                OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .ok()
            .map(fs::File::from)
            .filter(|file| {
                file.metadata().is_ok_and(|m| {
                    m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
                })
            })
        };
        Self {
            directory,
            #[cfg(target_os = "linux")]
            pinned,
            key,
            policy: Policy::Incremental,
            #[cfg(test)]
            format: FORMAT,
        }
    }

    fn signer(&self, root: &Path, timezone: Tz, id: Option<&str>) -> blake3::Hasher {
        let mut hash = blake3::Hasher::new_keyed(&self.key);
        for field in [
            #[cfg(test)]
            self.format,
            #[cfg(not(test))]
            FORMAT,
            env!("CARGO_PKG_VERSION").as_bytes(),
            root.as_os_str().as_encoded_bytes(),
            id.unwrap_or("").as_bytes(),
            timezone.name().as_bytes(),
        ] {
            frame(&mut hash, field);
        }
        hash
    }

    // Linux Daemon only. If procfs is unavailable, disable the accelerator.
    fn storage(&self) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let fd = self.pinned.as_ref()?.as_raw_fd();
            Some(PathBuf::from(format!("/proc/self/fd/{fd}")))
        }
        #[cfg(not(target_os = "linux"))]
        {
            Some(self.directory.clone())
        }
    }

    fn read(&self, name: &str, sign: &blake3::Hasher, stats: &mut CacheTimings) -> Result<Vec<u8>> {
        let start = Instant::now();
        let path = self.storage().expect("prepared checkpoint").join(name);
        let mut opts = fs::OpenOptions::new();
        opts.read(true);
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            );
        }
        let file = match opts.open(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            result => result?,
        };
        let meta = file.metadata()?;
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.uid() == rustix::process::geteuid().as_raw());
        }
        ensure!(meta.is_file() && (64..=MAX_BYTES as u64).contains(&meta.len()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1 && meta.mode() & 0o077 == 0);
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(meta.len() + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() == meta.len() as usize);
        stats.read_ns += elapsed(start);
        stats.bytes += bytes.len();
        let start = Instant::now();
        let tag = bytes.split_off(bytes.len() - 32);
        let valid = sign.clone().update(&bytes).finalize() == *tag.as_slice();
        stats.authenticate_ns += elapsed(start);
        ensure!(valid, "cache authentication failed");
        Ok(bytes)
    }

    fn publish(
        &self,
        name: &str,
        sign: &blake3::Hasher,
        bytes: &[u8],
        stats: &mut CacheTimings,
    ) -> Result<()> {
        let start = Instant::now();
        ensure!(bytes.len() + 32 <= MAX_BYTES);
        let tag = sign.clone().update(bytes).finalize();
        let dir = self.storage().expect("prepared checkpoint");
        ensure!(dir.canonicalize()? == self.directory);
        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
        temp.write_all(bytes)?;
        temp.write_all(tag.as_bytes())?;
        // No independent sync barrier for replaceable data. A missing or
        // truncated checkpoint is a miss on the next launch.
        temp.persist(dir.join(name))?;
        stats.written = bytes.len() + 32;
        stats.publish_ns = elapsed(start);
        Ok(())
    }

    pub(super) fn prepare(
        &self,
        root: &Path,
        timezone: Tz,
        input: &Input,
    ) -> Option<Box<Checkpoint>> {
        let directory = self.storage()?.canonicalize().ok()?;
        if directory != self.directory || directory.starts_with(root) {
            return None;
        }
        let sign = self.signer(root, timezone, input.vault_id.as_deref());
        let mut stats = CacheTimings::default();
        let (inventory, keys) = fingerprint(input, &mut stats);
        let mut read = |name, sign: &blake3::Hasher| {
            self.read(name, sign, &mut stats).unwrap_or_else(|_| {
                stats.rejected = true;
                Vec::new()
            })
        };
        let base = read(FILE, &sign);
        let overlay = if self.policy == Policy::Incremental
            && !base.is_empty()
            && !base.starts_with(&inventory)
        {
            read(DELTA, &overlay_signer(&sign, &base))
        } else {
            Vec::new()
        };
        Some(Box::new(Checkpoint {
            stats,
            inventory,
            keys,
            base,
            overlay,
        }))
    }

    pub(super) fn load(
        &self,
        root: &Path,
        timezone: Tz,
        input: Input,
        checkpoint: Checkpoint,
        timings: &mut CaptureTimings,
    ) -> Result<Vault> {
        let Checkpoint {
            mut stats,
            inventory,
            keys,
            base,
            overlay,
        } = checkpoint;
        let sign = self.signer(root, timezone, input.vault_id.as_deref());
        let mut records = base.as_slice();
        let exact = take::<32>(&mut records) == Some(inventory);
        let indexed = !exact;
        #[cfg(test)]
        let indexed = indexed || self.policy == Policy::ByContent;
        #[cfg(test)]
        {
            if self.policy == Policy::Snapshot && !exact {
                records = &[];
            }
        }
        let start = Instant::now();
        let mut originals = HashMap::new();
        let mut changes = HashMap::new();
        if indexed {
            originals.reserve(keys.len().min(records.len() / 36));
            while let Some((key, data)) = record(&mut records) {
                originals.insert(key, data);
            }
        }
        let mut patches = overlay.as_slice();
        let patched = take::<32>(&mut patches) == Some(inventory);
        while let Some((key, data)) = record(&mut patches) {
            changes.insert(key, data);
        }
        // Replace a single bounded overlay, never a chain of journal entries.
        let sparse = self.policy == Policy::Incremental
            && !exact
            && !originals.is_empty()
            && originals.len() <= keys.len().saturating_mul(2)
            && keys
                .iter()
                .filter(|k| !originals.contains_key(*k))
                .take(keys.len() / 8 + 1)
                .count()
                <= keys.len() / 8;
        stats.decode_ns += elapsed(start);
        let rewrite = !exact && !patched;
        let mut documents = Documents::default();
        let mut output = Vec::new();
        if rewrite {
            output.extend_from_slice(&inventory);
        }
        for ((path, (kind, revision)), key) in input.files.into_iter().zip(keys) {
            let start = Instant::now();
            let original = if indexed {
                originals.get(&key).copied()
            } else {
                record(&mut records).and_then(|(stored, data)| (stored == key).then_some(data))
            };
            let data = original.or_else(|| changes.get(&key).copied());
            let reused = data.and_then(|data| decode(kind, data).ok().map(|parsed| (data, parsed)));
            stats.decode_ns += elapsed(start);
            let (encoded, parsed) = if let Some((data, parsed)) = reused {
                stats.hits += 1;
                (Some(data), parsed)
            } else {
                let start = Instant::now();
                let parsed = crate::document::parse(revision.source_bytes())
                    .map_err(|err| anyhow::anyhow!("parsing {}: {err:#}", path.display()))?;
                timings.parsed += 1;
                timings.parse_ns += elapsed(start);
                (None, parsed)
            };
            if rewrite && !stats.write_failed && (!sparse || original.is_none()) {
                let start = Instant::now();
                output.extend_from_slice(&key);
                let offset = output.len();
                output.extend_from_slice(&[0; 4]);
                if let Some(data) = encoded {
                    output.extend_from_slice(data);
                } else if encode(&mut output, &parsed).is_err() {
                    stats.write_failed = true;
                }
                let len = output.len() - offset - 4;
                output[offset..offset + 4].copy_from_slice(&(len as u32).to_le_bytes());
                if output.len() > MAX_BYTES - 32 {
                    stats.write_failed = true;
                }
                stats.encode_ns += elapsed(start);
            }
            let start = Instant::now();
            documents.insert(&path, kind, revision, parsed)?;
            timings.reuse_ns += elapsed(start);
        }
        let start = Instant::now();
        let vault = documents.build(timezone, input.vault_id)?;
        timings.graph_builds += 1;
        timings.validations += 1;
        timings.validation_ns += elapsed(start);
        if rewrite && !stats.write_failed {
            stats.write_failed = if sparse {
                self.publish(DELTA, &overlay_signer(&sign, &base), &output, &mut stats)
                    .is_err()
            } else {
                let failed = self.publish(FILE, &sign, &output, &mut stats).is_err();
                if !failed && self.policy == Policy::Incremental && !overlay.is_empty() {
                    let _ =
                        fs::remove_file(self.storage().expect("prepared checkpoint").join(DELTA));
                }
                failed
            };
        }
        timings.cache = Some(Box::new(stats));
        Ok(vault)
    }
}
