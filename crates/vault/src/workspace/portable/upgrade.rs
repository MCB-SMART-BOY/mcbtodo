//! Offline, one-way import. Never open the released files through SQLite:
//! even a reader could create a shared-memory index or checkpoint the WAL.
use super::*;
use mcbtodo_platform::workspace::{SetupFailure, manifest::UPGRADE_SOURCES};
use mcbtodo_storage_sqlite::workspace::UPGRADE_SOURCE;
use std::ffi::OsStr;

#[derive(Debug, Serialize)]
pub struct Upgraded {
    pub source: Cursor,
    pub head: Cursor,
    pub revisions: usize,
}

impl Workspace {
    pub fn upgrade(source: &Path, destination: &Path) -> Result<Upgraded> {
        Self::upgrade_as(source, destination, None)
    }

    pub fn upgrade_as(source: &Path, destination: &Path, manager: Option<Id>) -> Result<Upgraded> {
        let source = source.canonicalize()?;
        check_destination(&source)?;
        ensure_published(&source)?;
        let old = source.join(WORKSPACE_DIR);
        let lock = OwnerLock::acquire_existing(&old).context("locking the upgrade source")?;
        let (id, text) = manifest_text(&old)?;
        let format = UPGRADE_SOURCES
            .into_iter()
            .find(|candidate| text == manifest_for(id, candidate))
            .context("not a supported upgrade source")?;
        let confirmed = format != UPGRADE_SOURCE;
        let input = Directory::private(&old)?;
        // A dangling link still occupies a sidecar name. Probe directory
        // entries and pass every present file through the pinned reader.
        let entries = input.check_control()?;
        let present = |name: &str| entries.contains(OsStr::new(name));
        ensure!(
            confirmed || !present("confirmed"),
            "unexpected source confirmation"
        );
        stage(&source, Some(destination), |root| {
            let control = root.with_file_name("candidate");
            private_dir(&control)?;
            let owner = OwnerLock::acquire(&control)?;
            let mut copied = Vec::new();
            let mut names = vec![DATABASE];
            if confirmed {
                names.push("confirmed");
            }
            if !confirmed || present("workspace.sqlite3-wal") {
                names.push("workspace.sqlite3-wal");
            }
            for name in names {
                let mut file = create(&control.join(name))?;
                let original = input.file(name).context(SetupFailure::SourceUnavailable)?;
                copied.push((name, Fingerprint::read(original, &mut file)?));
                file.sync_all()?;
            }
            let index = present("workspace.sqlite3-shm")
                .then(|| input.file("workspace.sqlite3-shm"))
                .transpose()?;
            let cursor = Store::upgrade_copy(&control, &owner, index.as_ref(), format)?;
            ensure!(
                cursor.root == id,
                "source manifest and database root differ"
            );
            write_file(&control.join("manifest.toml"), manifest(id).as_bytes())?;
            let mut capture = Capture::new(&control)?;
            let (mut ws, _) =
                Self::load_with(control.clone(), owner, Instant::now(), |_, hash, len| {
                    capture.copy(&old, hash, len)
                })?;
            sync_dir(&control.join("objects/sha256"))?;
            let revisions = ws.revisions.len();
            ws.begin_restored_epoch(manager)?;
            let head = ws.head().clone();
            drop(ws);
            let working = Directory::workspace(&source)?;
            let inventory = working.copy(Some(root), io::sink())?;
            ensure!(
                Directory::private(root)?.copy(None, io::sink())? == inventory,
                "working files differ"
            );
            lock.check(&old)?;
            ensure!(
                input.check_control()? == entries,
                "source control files changed during upgrade"
            );
            ensure!(
                manifest_text(&old)? == (id, text),
                "source manifest changed"
            );
            for (name, expected) in copied {
                ensure!(
                    Fingerprint::read(input.file(name)?, io::sink())? == expected,
                    "source changed during upgrade"
                );
            }
            sync_dir(&control)?;
            publish_new(&control, &root.join(WORKSPACE_DIR))?;
            ensure!(
                Self::open(root)?.head() == &head,
                "upgraded workspace failed to reopen"
            );
            Ok(Upgraded {
                source: cursor,
                head,
                revisions,
            })
        })
    }
}
