/// A hint for the next validated read, never proof that a write committed.
/// Register the watcher before taking the initial full snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchChange {
    /// Absolute paths under the canonical Vault root, including removals.
    /// Both ends of a Markdown rename can be present.
    Paths(std::collections::BTreeSet<std::path::PathBuf>),
    /// Topology, identity or coverage changed. Discard path-level assumptions.
    Rescan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Checks {
    Open,
    Managed,
    #[cfg(all(test, target_os = "linux"))]
    Directories,
    #[cfg(all(test, target_os = "linux"))]
    Metadata,
}

#[cfg(target_os = "linux")]
pub(crate) use linux::Preflight;
#[cfg(target_os = "linux")]
pub use linux::VaultWatcher;

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub struct VaultWatcher;

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub(crate) struct Preflight;

#[cfg(not(target_os = "linux"))]
impl Preflight {
    pub(crate) fn covers(&self, _: &std::path::Path) -> bool {
        false
    }

    pub(crate) fn quiet(&mut self) -> bool {
        false
    }

    pub(crate) fn start(_: &std::path::Path, _: Checks, _: Option<&VaultWatcher>) -> Option<Self> {
        None
    }

    pub(crate) fn changes(
        &mut self,
        _: &mut WatchChange,
        _: Option<&mut crate::coverage::CaptureTimings>,
    ) -> Option<()> {
        None
    }
}

#[cfg(not(target_os = "linux"))]
impl VaultWatcher {
    pub fn new(_: &std::path::Path) -> anyhow::Result<Self> {
        anyhow::bail!("filesystem watches are unavailable on this platform")
    }

    pub fn changes(&mut self) -> anyhow::Result<Option<WatchChange>> {
        Ok(None)
    }

    pub fn drain_changes(&mut self) -> anyhow::Result<Option<WatchChange>> {
        self.changes()
    }

    pub fn has_pending(&mut self) -> anyhow::Result<bool> {
        Ok(true)
    }
}

impl VaultWatcher {
    pub fn changed(&mut self) -> anyhow::Result<bool> {
        Ok(self.changes()?.is_some())
    }

    pub fn drain_immediate(&mut self) -> anyhow::Result<bool> {
        Ok(self.drain_changes()?.is_some())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::{BTreeMap, BTreeSet, btree_map::Entry},
        ffi::{OsStr, OsString},
        fs,
        io::ErrorKind,
        mem::MaybeUninit,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use anyhow::{Context, Result};
    use rustix::{
        fd::OwnedFd,
        fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
        io::Errno,
    };

    use super::{Checks, WatchChange};
    use crate::{GRAPH_STAGE_PREFIX, projection::VAULT_METADATA_FILE};

    const QUIET_PERIOD: Duration = Duration::from_millis(120);
    const EVENT_LIMIT: usize = 4096;

    /// One kernel stream, one notification consumer and one validated owner.
    /// Clones share the notification cursor, they are not subscriptions.
    #[derive(Clone)]
    pub struct VaultWatcher(Arc<Mutex<Stream>>);

    impl std::fmt::Debug for VaultWatcher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("VaultWatcher").finish_non_exhaustive()
        }
    }

    struct Stream {
        requested: PathBuf,
        watches: Watches,
        // The owner adopts this inventory on first use. It is populated
        // while registering the directories, before reading document bytes.
        inventory: Option<Stamps>,
        generation: u64,
        pending: Option<(Instant, WatchChange)>,
        // A public poll must not discard the owner's unverified evidence.
        delivered: Option<WatchChange>,
    }

    impl VaultWatcher {
        pub fn new(root: &Path) -> Result<Self> {
            Self::open(root, true)
        }

        fn open(root: &Path, inventory: bool) -> Result<Self> {
            let requested = std::path::absolute(root)?;
            let root = requested.canonicalize().context("resolving Vault path")?;
            let mut stamps = Stamps::new();
            let watches = Watches::new(&root, inventory.then_some(&mut stamps))?;
            Ok(Self(Arc::new(Mutex::new(Stream {
                requested,
                watches,
                inventory: Some(stamps),
                generation: 0,
                pending: None,
                delivered: None,
            }))))
        }

        /// Coalesce notifications until the Vault has been quiet for 120 ms.
        pub fn changes(&mut self) -> Result<Option<WatchChange>> {
            self.0.lock().expect("Vault watcher").poll(true)
        }

        /// Consume the entire pending batch, bypassing debounce. Inotify
        /// cannot see all writes through mmap, remote mounts or outside aliases.
        /// Use a full read when correctness requires independent confirmation.
        pub fn drain_changes(&mut self) -> Result<Option<WatchChange>> {
            self.0.lock().expect("Vault watcher").poll(false)
        }

        /// Check for an admission barrier without consuming pending changes,
        /// rebinding watches, or extending an existing debounce deadline.
        pub fn has_pending(&mut self) -> Result<bool> {
            let Ok(mut stream) = self.0.try_lock() else {
                return Ok(true);
            };
            stream.collect()?;
            Ok(stream.pending.is_some() || stream.delivered.is_some() || !stream.watches.trusted())
        }
    }

    fn merge(before: Option<WatchChange>, next: WatchChange) -> WatchChange {
        match (before, next) {
            (None, change) => change,
            (Some(WatchChange::Paths(mut paths)), WatchChange::Paths(more)) => {
                paths.extend(more);
                if paths.len() > EVENT_LIMIT {
                    WatchChange::Rescan
                } else {
                    WatchChange::Paths(paths)
                }
            }
            _ => WatchChange::Rescan,
        }
    }

    impl Stream {
        fn bind(&mut self, root: &Path, inventory: bool) -> Result<()> {
            let mut stamps = Stamps::new();
            self.watches = Watches::new(root, inventory.then_some(&mut stamps))?;
            self.inventory = Some(stamps);
            self.generation = self.generation.wrapping_add(1);
            self.delivered = None;
            Ok(())
        }

        fn collect(&mut self) -> Result<()> {
            self.collect_replacements(None)
        }

        fn collect_replacements(
            &mut self,
            replacements: Option<&mut BTreeMap<PathBuf, Stamp>>,
        ) -> Result<()> {
            match self.watches.drain(replacements) {
                Ok(Some(change)) => {
                    let next = merge(self.pending.take().map(|(_, c)| c), change);
                    self.pending = Some((Instant::now(), next));
                }
                Ok(None) => (),
                Err(error) => {
                    // Never serve a partial batch after losing buffered events.
                    self.pending = Some((Instant::now(), WatchChange::Rescan));
                    return Err(error);
                }
            }
            // Replacing an ancestor or retargeting a root alias may produce
            // no event in either the old root or its immediate parent.
            if directory_id(&self.requested) != self.watches.identity
                && !matches!(self.pending, Some((_, WatchChange::Rescan)))
            {
                self.pending = Some((Instant::now(), WatchChange::Rescan));
            }
            Ok(())
        }

        fn poll(&mut self, debounce: bool) -> Result<Option<WatchChange>> {
            self.collect()?;
            let Some((last, change)) = &self.pending else {
                // A hard link can be modified via an unobserved directory.
                return Ok((!debounce && self.watches.aliased).then_some(WatchChange::Rescan));
            };
            if debounce && last.elapsed() < QUIET_PERIOD {
                return Ok(None);
            }
            if matches!(change, WatchChange::Rescan) {
                // Keep the old batch on errors. A subsequent full read after
                // registration covers mutations during the handover.
                let root = self
                    .requested
                    .canonicalize()
                    .unwrap_or_else(|_| self.requested.clone());
                self.bind(&root, true)?;
            }
            let (_, change) = self.pending.take().unwrap();
            if self.inventory.is_none() {
                self.delivered = Some(merge(self.delivered.take(), change.clone()));
            }
            Ok(Some(change))
        }
    }

    fn directory_id(path: &Path) -> Option<(u64, u64)> {
        fs::metadata(path)
            .ok()
            .filter(|meta| meta.is_dir())
            .map(|meta| (meta.dev(), meta.ino()))
    }

    // Directory and file stamps supplement notifications at open-mode
    // write preflight. They never establish that hinted bytes are unchanged.
    const PARALLEL_FILES: usize = 4096;
    type Stamps = BTreeMap<PathBuf, Inventory>;
    struct Inventory {
        kind: Directory,
        directory: Stamp,
        files: BTreeMap<OsString, Stamp>,
    }

    fn markdown(name: &OsStr) -> bool {
        name.as_bytes()
            .last_chunk::<3>()
            .is_some_and(|s| s.eq_ignore_ascii_case(b".md"))
    }

    pub(crate) struct Preflight {
        watch: VaultWatcher,
        generation: u64,
        dev: u64,
        root: PathBuf,
        stamps: Stamps,
        staged: BTreeMap<PathBuf, Stamp>,
        audited: Instant,
        checks: Checks,
    }

    impl std::fmt::Debug for Preflight {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Preflight")
                .field("directories", &self.stamps.len())
                .finish()
        }
    }

    #[derive(PartialEq, Eq)]
    struct Stamp {
        inode: u64,
        len: u64,
        ctime: (i64, i64),
        mtime: (i64, i64),
    }

    impl From<&fs::Metadata> for Stamp {
        fn from(m: &fs::Metadata) -> Self {
            Self {
                inode: m.ino(),
                len: m.len(),
                ctime: (m.ctime(), m.ctime_nsec()),
                mtime: (m.mtime(), m.mtime_nsec()),
            }
        }
    }

    impl Preflight {
        pub(crate) fn start(
            root: &Path,
            checks: Checks,
            shared: Option<&VaultWatcher>,
        ) -> Option<Self> {
            let inventory = checks != Checks::Managed;
            let watch = match shared {
                Some(handle) => handle.clone(),
                None => VaultWatcher::open(root, inventory).ok()?,
            };
            let mut stream = watch.0.lock().ok()?;
            if stream.requested.canonicalize().ok()? != root {
                return None;
            }
            // A public barrier may have observed topology loss before the
            // owner was armed. Never adopt an inventory across that gap.
            if stream.inventory.is_none()
                || matches!(stream.pending, Some((_, WatchChange::Rescan)))
                || directory_id(root) != stream.watches.identity
            {
                stream.bind(root, inventory).ok()?;
            }
            if !stream.watches.trusted() {
                return None;
            }
            let generation = stream.generation;
            let dev = stream.watches.identity?.0;
            let stamps = stream.inventory.take()?;
            stream.pending = None;
            drop(stream);
            Some(Self {
                watch,
                generation,
                dev,
                root: root.to_owned(),
                stamps: if inventory { stamps } else { Stamps::new() },
                staged: BTreeMap::new(),
                audited: Instant::now(),
                checks,
            })
        }

        pub(crate) fn covers(&self, path: &Path) -> bool {
            self.checks == Checks::Managed
                || path
                    .parent()
                    .zip(path.file_name())
                    .is_some_and(|(parent, name)| {
                        self.stamps
                            .get(parent)
                            .is_some_and(|inventory| inventory.files.contains_key(name))
                    })
        }

        fn current(&self, stream: &Stream) -> bool {
            self.audited.elapsed() < Duration::from_secs(30)
                && stream.generation == self.generation
                && directory_id(&self.root) == stream.watches.identity
        }

        pub(crate) fn quiet(&mut self) -> bool {
            self.watch.0.try_lock().is_ok_and(|mut stream| {
                self.current(&stream)
                    && stream.collect().is_ok()
                    && stream.pending.is_none()
                    && stream.delivered.is_none()
            })
        }

        pub(crate) fn staged(&mut self, path: &Path, metadata: &fs::Metadata) {
            if metadata.dev() == self.dev && metadata.is_file() && metadata.nlink() == 1 {
                self.staged.insert(path.to_owned(), Stamp::from(metadata));
            }
        }

        /// A successful writer owns receipts for these exact postimages.
        /// Only suppress notifications that still identify our staged inode.
        /// Older public batches, non-atomic edits and all other paths remain.
        pub(crate) fn published<'a>(
            &mut self,
            receipts: impl Iterator<Item = &'a PathBuf>,
        ) -> usize {
            let mut expected = std::mem::take(&mut self.staged);
            if expected.is_empty() {
                return 0;
            }
            let mut stream = self.watch.0.lock().expect("Vault watcher");
            if !self.current(&stream)
                || stream.pending.is_some()
                || stream.delivered.is_some()
                || stream.collect_replacements(Some(&mut expected)).is_err()
            {
                return 0;
            }
            let Some((_, WatchChange::Paths(paths))) = &mut stream.pending else {
                return 0;
            };
            let mut count = 0;
            for path in receipts {
                if let Some(stamp) = expected.remove(path)
                    && paths.remove(path)
                {
                    if let Some(inventory) = path.parent().and_then(|dir| self.stamps.get_mut(dir))
                    {
                        inventory
                            .files
                            .insert(path.file_name().unwrap().to_owned(), stamp);
                    }
                    count += 1;
                }
            }
            if paths.is_empty() {
                stream.pending = None;
            }
            count
        }

        #[cfg(test)]
        pub(crate) fn discard_events(&mut self) {
            assert!(
                self.watch
                    .0
                    .lock()
                    .unwrap()
                    .watches
                    .drain(None)
                    .unwrap()
                    .is_some()
            );
        }

        pub(crate) fn changes(
            &mut self,
            change: &mut WatchChange,
            timings: Option<&mut crate::coverage::CaptureTimings>,
        ) -> Option<()> {
            self.staged.clear();
            let WatchChange::Paths(paths) = change else {
                return None;
            };
            let polled = Instant::now();
            let dev = self.dev;
            {
                let mut stream = self.watch.0.lock().ok()?;
                if !self.current(&stream) {
                    return None;
                }
                stream.collect().ok()?;
                for hint in [
                    stream.delivered.take(),
                    stream.pending.take().map(|(_, c)| c),
                ] {
                    match hint {
                        None => (),
                        Some(WatchChange::Paths(more)) => paths.extend(more),
                        Some(WatchChange::Rescan) => return None,
                    }
                }
            }
            // Prior stamps are from BEFORE the associated content read. A
            // concurrent change either reaches this read, reappears as a
            // metadata difference, or is still pending on the shared descriptor.
            if let Some(timings) = timings {
                timings.watch_ns += polled.elapsed().as_nanos() as u64;
                timings.hints += paths.len();
                self.check_inventory(dev, paths, timings)?;
                let polled = Instant::now();
                if !self.quiet() {
                    return None;
                }
                timings.watch_ns += polled.elapsed().as_nanos() as u64;
            }
            if self.checks == Checks::Managed {
                return Some(());
            }
            // Catch watch echoes once. On the next writer preflight each
            // sampled file must match this stamp or it is read again.
            for path in paths.iter() {
                if path
                    .strip_prefix(&self.root)
                    .ok()?
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
                {
                    return None;
                }
                let parent = path.parent()?;
                let name = path.file_name()?;
                let files = &mut self.stamps.get_mut(parent)?.files;
                match fs::symlink_metadata(path) {
                    Ok(meta) if meta.is_file() && meta.nlink() == 1 && meta.dev() == dev => {
                        files.insert(name.into(), Stamp::from(&meta));
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => {
                        files.remove(name);
                    }
                    _ => return None,
                }
            }
            Some(())
        }

        fn check_inventory(
            &mut self,
            dev: u64,
            paths: &mut BTreeSet<PathBuf>,
            timings: &mut crate::coverage::CaptureTimings,
        ) -> Option<()> {
            if self.stamps.is_empty() {
                return Some(());
            }
            let dirs: Vec<_> = self.stamps.iter().collect();
            let total: usize = dirs.iter().map(|(_, inv)| inv.files.len()).sum();
            let wide = dirs
                .iter()
                .any(|(_, inv)| inv.files.len() >= PARALLEL_FILES);
            let results = split_checks(&dirs, if wide { 0 } else { total }, |dirs| {
                let mut stats = crate::coverage::CaptureTimings::default();
                let mut dirty = BTreeSet::new();
                let updated = self.check_directories(dirs, dev, &mut dirty, &mut stats)?;
                Some((updated, dirty, stats))
            })?;
            for (updated, dirty, stats) in results {
                timings.metadata_checks += stats.metadata_checks;
                timings.directory_checks += stats.directory_checks;
                timings.directory_entries += stats.directory_entries;
                timings.enumeration_ns += stats.enumeration_ns;
                paths.extend(dirty);
                for (directory, stamp) in updated {
                    self.stamps.get_mut(&directory)?.directory = stamp;
                }
            }
            Some(())
        }

        fn check_directories(
            &self,
            dirs: &[(&PathBuf, &Inventory)],
            dev: u64,
            paths: &mut BTreeSet<PathBuf>,
            timings: &mut crate::coverage::CaptureTimings,
        ) -> Option<Vec<(PathBuf, Stamp)>> {
            use rustix::fs::{Mode, OFlags, open};
            #[cfg(test)]
            let check_dirs = self.checks != Checks::Metadata;
            #[cfg(not(test))]
            let check_dirs = true;
            let mut updated = Vec::new();
            for &(directory, inventory) in dirs {
                let mut changed = None;
                if check_dirs {
                    let meta = fs::symlink_metadata(directory).ok()?;
                    timings.directory_checks += 1;
                    if !meta.is_dir()
                        || meta.dev() != dev
                        || meta.ino() != inventory.directory.inode
                    {
                        return None;
                    }
                    let stamp = Stamp::from(&meta);
                    if stamp != inventory.directory {
                        changed = Some(stamp);
                    } else {
                        #[cfg(test)]
                        if self.checks == Checks::Directories {
                            continue;
                        }
                    }
                }
                if changed.is_none() && inventory.files.is_empty() {
                    continue;
                }
                let fd = open(
                    directory,
                    OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::RDONLY,
                    Mode::empty(),
                )
                .ok()?;
                let present = inventory.check_files(&fd, directory, dev, paths, timings)?;
                if let Some(stamp) = changed {
                    // Always count the names, including in previously empty
                    // directories. Same-count swaps have a missing old name.
                    let start = Instant::now();
                    let count = self.markdown_count(fd, directory, &inventory.kind, timings)?;
                    if count < present {
                        return None;
                    }
                    if count > present {
                        for entry in fs::read_dir(directory).ok()? {
                            let entry = entry.ok()?;
                            timings.directory_entries += 1;
                            let name = entry.file_name();
                            if markdown(&name) && !inventory.files.contains_key(&name) {
                                paths.insert(entry.path());
                            }
                        }
                    }
                    timings.enumeration_ns += start.elapsed().as_nanos() as u64;
                    if Stamp::from(&fs::symlink_metadata(directory).ok()?) != stamp {
                        return None;
                    }
                    updated.push((directory.clone(), stamp));
                }
            }
            Some(updated)
        }

        // Atomic replacements are common. Avoid allocating and looking up
        // every name again when all current Markdown files are accounted for.
        fn markdown_count(
            &self,
            fd: OwnedFd,
            directory: &Path,
            kind: &Directory,
            timings: &mut crate::coverage::CaptureTimings,
        ) -> Option<usize> {
            use rustix::fs::{FileType, RawDir};
            let mut buf = [MaybeUninit::uninit(); 16384];
            let mut entries = RawDir::new(fd, &mut buf);
            let mut count = 0;
            while let Some(entry) = entries.next() {
                let entry = entry.ok()?;
                let name = OsStr::from_bytes(entry.file_name().to_bytes());
                if matches!(name.as_bytes(), b"." | b"..") {
                    continue;
                }
                timings.directory_entries += 1;
                match entry.file_type() {
                    FileType::Directory if self.stamps.contains_key(&directory.join(name)) => (),
                    FileType::RegularFile if markdown(name) => count += 1,
                    FileType::RegularFile
                        if !kind.reserved(name)
                            || matches!(kind, Directory::Root) && name == VAULT_METADATA_FILE => {}
                    _ => return None,
                }
            }
            Some(count)
        }
    }

    impl Inventory {
        fn check_files(
            &self,
            fd: &OwnedFd,
            directory: &Path,
            dev: u64,
            paths: &mut BTreeSet<PathBuf>,
            timings: &mut crate::coverage::CaptureTimings,
        ) -> Option<usize> {
            timings.metadata_checks += self.files.len();
            if self.files.len() < PARALLEL_FILES {
                return Self::sample(fd, directory, dev, self.files.iter(), paths);
            }
            let files: Vec<_> = self.files.iter().collect();
            let results = split_checks(&files, files.len(), |group| {
                let mut dirty = BTreeSet::new();
                let present = Self::sample(fd, directory, dev, group.iter().copied(), &mut dirty)?;
                Some((present, dirty))
            })?;
            let mut present = 0;
            for (n, dirty) in results {
                present += n;
                paths.extend(dirty);
            }
            Some(present)
        }

        fn sample<'a>(
            fd: &OwnedFd,
            directory: &Path,
            dev: u64,
            files: impl Iterator<Item = (&'a OsString, &'a Stamp)>,
            paths: &mut BTreeSet<PathBuf>,
        ) -> Option<usize> {
            let mut present = 0;
            for (name, stamp) in files {
                use rustix::fs::{AtFlags, FileType, statat};
                let stat = match statat(fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => stat,
                    Err(Errno::NOENT) => {
                        paths.insert(directory.join(name));
                        continue;
                    }
                    Err(_) => return None,
                };
                if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
                    || stat.st_nlink != 1
                    || stat.st_dev != dev
                {
                    return None;
                }

                let next = Stamp {
                    inode: stat.st_ino,
                    len: stat.st_size as u64,
                    ctime: (stat.st_ctime, stat.st_ctime_nsec as i64),
                    mtime: (stat.st_mtime, stat.st_mtime_nsec as i64),
                };

                present += 1;
                if *stamp != next {
                    paths.insert(directory.join(name));
                }
            }
            Some(present)
        }
    }

    // A single layer of bounded parallelism for either wide directories
    // or many small ones. The caller participates in the work.
    fn split_checks<T: Sync, R: Send>(
        items: &[T],
        files: usize,
        run: impl Fn(&[T]) -> Option<R> + Sync,
    ) -> Option<Vec<R>> {
        if files < PARALLEL_FILES {
            return Some(vec![run(items)?]);
        }
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
            .min(files / (PARALLEL_FILES / 2));
        if workers <= 1 {
            return Some(vec![run(items)?]);
        }
        let mut chunks = items.chunks(items.len().div_ceil(workers));
        let local = chunks.next()?;
        let run = &run;
        std::thread::scope(|scope| {
            let mut threads = Vec::new();
            for chunk in chunks {
                threads.push(
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || run(chunk))
                        .ok()?,
                );
            }
            let mut results = vec![run(local)?];
            for thread in threads {
                results.push(thread.join().ok()??);
            }
            Some(results)
        })
    }

    #[derive(Clone)]
    enum Directory {
        Parent(PathBuf),
        Root,
        Project,
        Other,
    }

    impl Directory {
        fn private_stage(&self, name: &OsStr) -> bool {
            matches!(self, Self::Project)
                && name.as_bytes().starts_with(GRAPH_STAGE_PREFIX.as_bytes())
        }

        fn reserved(&self, name: &OsStr) -> bool {
            crate::workspace_marker(name)
                || matches!(
                    (self, name.to_str()),
                    (
                        Self::Root,
                        Some(
                            VAULT_METADATA_FILE
                                | "projects"
                                | "calendar"
                                | "reminders"
                                | "inbox"
                                | "work-items"
                                | "time-blocks"
                                | "work-schedule.md"
                                | crate::migration::LEDGER
                        )
                    ) | (Self::Project, Some("tasks" | "units"))
                        | (_, None)
                )
        }
    }

    struct Watches {
        fd: OwnedFd,
        dirs: BTreeMap<i32, (Directory, PathBuf)>,
        identity: Option<(u64, u64)>,
        irregular: BTreeSet<PathBuf>,
        aliased: bool,
        local: bool,
    }

    impl Watches {
        fn trusted(&self) -> bool {
            self.local && !self.aliased && self.irregular.is_empty() && self.identity.is_some()
        }

        fn new(root: &Path, mut stamps: Option<&mut Stamps>) -> Result<Self> {
            crate::require_markdown(root)?;
            let mut watches = Watches {
                fd: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)
                    .context("starting inotify")?,
                dirs: BTreeMap::new(),
                identity: directory_id(root),
                irregular: BTreeSet::new(),
                aliased: false,
                // Linux uapi magic numbers for tmpfs, ext, Btrfs and XFS.
                local: rustix::fs::statfs(root).is_ok_and(|fs| {
                    matches!(
                        fs.f_type as u32,
                        0x0102_1994 | 0xef53 | 0x9123_683e | 0x5846_5342
                    )
                }),
            };
            if let Some((parent, name)) = root.parent().zip(root.file_name()) {
                watches.add(parent, Directory::Parent(name.into()))?;
            }
            // A misplaced document can appear in any ordinary notes directory.
            // Register each parent before descending, without following links.
            let projects = root.join("projects");
            let mut pending = vec![(root.to_owned(), Directory::Root)];
            while let Some((path, directory)) = pending.pop() {
                if directory_id(&path).map(|id| id.0) != watches.identity.map(|id| id.0) {
                    watches.aliased = true;
                }
                if !watches.add(&path, directory.clone())? {
                    // An incomplete inventory cannot establish write evidence.
                    watches.aliased = true;
                    continue;
                }
                if let Some(stamps) = stamps.as_mut() {
                    let meta = fs::symlink_metadata(&path)?;
                    if !meta.is_dir() {
                        watches.aliased = true;
                    }
                    stamps.insert(
                        path.clone(),
                        Inventory {
                            kind: directory.clone(),
                            directory: Stamp::from(&meta),
                            files: BTreeMap::new(),
                        },
                    );
                }
                let entries = match fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::NotFound | ErrorKind::NotADirectory
                        ) =>
                    {
                        watches.aliased = true;
                        continue;
                    }
                    Err(error) => {
                        return Err(error).with_context(|| format!("listing {}", path.display()));
                    }
                };
                for entry in entries {
                    let entry = entry?;
                    let name = entry.file_name();
                    if crate::workspace_marker(&name) {
                        return Err(crate::workspace_boundary(&entry.path()));
                    }
                    let kind = entry.file_type()?;
                    if kind.is_dir() && !directory.private_stage(&name) {
                        let child = if path == projects {
                            Directory::Project
                        } else {
                            Directory::Other
                        };
                        pending.push((entry.path(), child));
                    } else if !kind.is_dir() {
                        if !kind.is_file() {
                            watches.irregular.insert(entry.path());
                        } else {
                            match entry.metadata() {
                                Ok(meta) if meta.is_file() && meta.nlink() == 1 => {
                                    if Some(meta.dev()) != watches.identity.map(|id| id.0) {
                                        watches.aliased = true;
                                    }
                                    if let Some(stamps) = stamps.as_mut()
                                        && markdown(&name)
                                    {
                                        stamps
                                            .get_mut(&path)
                                            .unwrap()
                                            .files
                                            .insert(name, Stamp::from(&meta));
                                    }
                                }
                                Err(e) if e.kind() != ErrorKind::NotFound => {
                                    return Err(e).context("checking Vault file links");
                                }
                                _ => watches.aliased = true,
                            }
                        }
                    }
                }
            }
            Ok(watches)
        }

        fn add(&mut self, path: &Path, dir: Directory) -> Result<bool> {
            let flags = WatchFlags::ONLYDIR
                | WatchFlags::DONT_FOLLOW
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::MODIFY
                | WatchFlags::ATTRIB
                | WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::DELETE_SELF
                | WatchFlags::MOVED_FROM
                | WatchFlags::MOVED_TO
                | WatchFlags::MOVE_SELF;
            match inotify::add_watch(&self.fd, path, flags) {
                Ok(wd) => match self.dirs.entry(wd) {
                    Entry::Vacant(slot) => {
                        slot.insert((dir, path.to_owned()));
                        Ok(true)
                    }
                    // A bind mount may expose an already watched ancestor.
                    Entry::Occupied(_) => {
                        self.aliased = true;
                        Ok(false)
                    }
                },
                // A parent watch covers paths that are absent or temporarily
                // have the wrong type. The Vault loader diagnoses invalid paths.
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => Ok(false),
                Err(error) => Err(error).with_context(|| format!("watching {}", path.display())),
            }
        }

        fn drain(
            &self,
            mut replacements: Option<&mut BTreeMap<PathBuf, Stamp>>,
        ) -> Result<Option<WatchChange>> {
            let mut buffer = [MaybeUninit::uninit(); 8192];
            let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
            let mut touched = BTreeMap::<PathBuf, ReadFlags>::new();
            let mut plan = None;
            for processed in 0.. {
                let event = match reader.next() {
                    Ok(event) => event,
                    Err(Errno::AGAIN) => break,
                    Err(Errno::INTR) => continue,
                    Err(error) => return Err(error).context("reading filesystem notifications"),
                };
                let flags = event.events();
                if processed >= EVENT_LIMIT
                    || flags.intersects(
                        ReadFlags::QUEUE_OVERFLOW
                            | ReadFlags::IGNORED
                            | ReadFlags::DELETE_SELF
                            | ReadFlags::MOVE_SELF
                            | ReadFlags::UNMOUNT,
                    )
                {
                    return Ok(Some(WatchChange::Rescan));
                }
                let Some(((dir, path), name)) = self.dirs.get(&event.wd()).zip(event.file_name())
                else {
                    return Ok(Some(WatchChange::Rescan));
                };
                let name = OsStr::from_bytes(name.to_bytes());
                if let Directory::Parent(vault) = dir {
                    if name == vault {
                        return Ok(Some(WatchChange::Rescan));
                    }
                    continue;
                }
                if flags.contains(ReadFlags::ISDIR) && dir.private_stage(name) {
                    continue;
                }
                if flags.contains(ReadFlags::ISDIR) || dir.reserved(name) {
                    return Ok(Some(WatchChange::Rescan));
                }
                // State transitions can strand a partial migration with no
                // change to any live Markdown document.
                if name == "state.json"
                    && path.parent().and_then(Path::file_name)
                        == Some(OsStr::new(crate::migration::LEDGER))
                {
                    return Ok(Some(WatchChange::Rescan));
                }
                if matches!(dir, Directory::Root) && name == crate::persistence::PLAN_FILE {
                    plan = Some(path.join(name));
                }
                let path = path.join(name);
                let prior = touched.entry(path.clone()).or_default();
                if let Some(expected) = &mut replacements
                    && !(prior.is_empty() && flags == ReadFlags::MOVED_TO
                        || *prior == ReadFlags::MOVED_TO && flags == ReadFlags::CLOSE_WRITE)
                {
                    expected.remove(&path);
                }
                *prior |= flags;
            }

            // Inspect each final name once. A rename can replace an irregular
            // entry without delivering a separate delete for the previous inode.
            let mut paths = BTreeSet::new();
            for (path, flags) in touched {
                if self.irregular.contains(&path) || self.aliased {
                    return Ok(Some(WatchChange::Rescan));
                }
                let markdown = markdown(path.as_os_str());
                let removed = flags.intersects(ReadFlags::DELETE | ReadFlags::MOVED_FROM);
                match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_file() && meta.nlink() == 1 => {
                        // rename changes ctime. Compare the other staged fields
                        // and bind the next preflight to the post-rename stamp.
                        if let Some(expected) = &mut replacements
                            && let Some(stage) = expected.get_mut(&path)
                        {
                            let current = Stamp::from(&meta);
                            stage.ctime = current.ctime;
                            if *stage != current {
                                expected.remove(&path);
                            }
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound && (!markdown || removed) => (),
                    _ => return Ok(Some(WatchChange::Rescan)),
                }
                if markdown {
                    paths.insert(path);
                }
            }
            // An interruption before the first rename or recovery after the
            // last sync can change only the journal. A successful batch
            // consumed together with its Markdown events stays incremental.
            if let Some(path) = plan
                && (paths.is_empty() || path.try_exists()?)
            {
                return Ok(Some(WatchChange::Rescan));
            }
            Ok((!paths.is_empty()).then_some(WatchChange::Paths(paths)))
        }
    }

    #[test]
    fn pending_topology_gap_before_first_capture_requires_fresh_registration() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let mut watcher = VaultWatcher::new(&root)?;
        let subdir = root.join("notes");
        fs::create_dir(&subdir)?;
        assert!(watcher.has_pending()?);
        let Some(mut cursor) = Preflight::start(&root, Checks::Open, Some(&watcher)) else {
            return Ok(());
        };
        assert!(cursor.quiet());
        let file = subdir.join("new.md");
        fs::write(&file, "new")?;
        assert_eq!(
            watcher.drain_changes()?,
            Some(WatchChange::Paths([file].into()))
        );
        assert!(!cursor.quiet());
        Ok(())
    }

    #[test]
    fn edits_racing_receipt_acknowledgement_are_never_dismissed() -> Result<()> {
        for op in ["inplace", "rename", "public_poll", "unrelated"] {
            let dir = tempfile::tempdir()?;
            let root = dir.path().canonicalize()?;
            let file = root.join("work.md");
            let other = root.join("other.md");
            fs::write(&file, "earlier")?;
            let mut watcher = VaultWatcher::new(&root)?;
            let Some(mut owner) = Preflight::start(&root, Checks::Open, Some(&watcher)) else {
                continue;
            };
            let temp = root.join("stage");
            fs::write(&temp, "written")?;
            owner.staged(&file, &fs::metadata(&temp)?);
            fs::rename(&temp, &file)?;
            // The editor can write during the gap between rename and the
            // durable receipt. Restore length and mtime to challenge heuristics.
            let mtime = fs::metadata(&file)?.modified()?;
            if op == "public_poll" {
                assert!(watcher.drain_changes()?.is_some());
            }
            let outside = match op {
                "unrelated" => &other,
                "rename" => &temp,
                _ => &file,
            };
            fs::write(outside, "updated")?;
            fs::File::options()
                .write(true)
                .open(outside)?
                .set_modified(mtime)?;
            if op == "rename" {
                fs::rename(&temp, &file)?;
            }
            assert_eq!(
                owner.published([&file].into_iter()),
                usize::from(op == "unrelated")
            );
            assert!(!owner.quiet());
            let mut changes = WatchChange::Paths(BTreeSet::new());
            assert!(owner.changes(&mut changes, None).is_some());
            let expected = if op == "unrelated" { other } else { file };
            assert_eq!(changes, WatchChange::Paths([expected].into()));
        }
        Ok(())
    }

    #[test]
    fn unreliable_watchers_cannot_authorize_replay_even_when_quiet() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut watcher = VaultWatcher::new(dir.path())?;
        watcher.0.lock().unwrap().watches.local = false;
        assert!(watcher.has_pending()?);
        watcher.0.lock().unwrap().watches.local = true;
        watcher.0.lock().unwrap().watches.aliased = true;
        assert!(watcher.has_pending()?);
        Ok(())
    }

    #[test]
    fn identity_change_survives_a_lost_path_hint_and_expiry_forces_a_scan() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("record.md");
        fs::write(&path, "previous")?;
        let mtime = fs::metadata(&path)?.modified()?;
        let Some(mut cursor) = Preflight::start(&root, Checks::Open, None) else {
            // Unsupported local filesystems never skip the full read.
            return Ok(());
        };
        let temp = root.join("replacement");
        fs::write(&temp, "replaced")?;
        fs::File::options()
            .write(true)
            .open(&temp)?
            .set_modified(mtime)?;
        fs::rename(temp, &path)?;
        // Discard the actual writer notification to test the independent
        // inventory check, including the equal length and mtime case.
        cursor.discard_events();
        let mut change = WatchChange::Paths(BTreeSet::new());
        let mut timings = crate::coverage::CaptureTimings::default();
        assert!(cursor.changes(&mut change, Some(&mut timings)).is_some());
        assert_eq!(timings.metadata_checks, 1);
        assert_eq!(change, WatchChange::Paths([path].into()));
        cursor.audited -= Duration::from_secs(31);
        assert!(cursor.changes(&mut change, Some(&mut timings)).is_none());
        Ok(())
    }
}
