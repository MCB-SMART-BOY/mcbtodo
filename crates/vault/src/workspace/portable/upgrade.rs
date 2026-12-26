//! Offline, one-way import. Never open the released files through SQLite:
//! even a reader could create a shared-memory index or checkpoint the WAL.
use super::*;
use mcbtodo_platform::workspace::{
    SetupFailure,
    manifest::{PERSONAL_SOURCE, SINGLE_SOURCE, TEAM_SOURCE},
};
use mcbtodo_storage_sqlite::workspace::UPGRADE_SOURCE;

#[derive(Debug, Serialize)]
pub struct Upgraded {
    pub source: Cursor,
    pub head: Cursor,
    pub revisions: usize,
}

impl Workspace {
    pub fn upgrade(source: &Path, destination: &Path) -> Result<Upgraded> {
        let source = source.canonicalize()?;
        check_destination(&source)?;
        ensure_published(&source)?;
        let old = source.join(WORKSPACE_DIR);
        let lock = OwnerLock::acquire(&old).context("locking the upgrade source")?;
        let (id, text) = manifest_text(&old)?;
        let format = if text == manifest_for(id, SINGLE_SOURCE) {
            SINGLE_SOURCE
        } else if text == manifest_for(id, TEAM_SOURCE) {
            TEAM_SOURCE
        } else {
            PERSONAL_SOURCE
        };
        let personal = text == manifest_for(id, format);
        ensure!(
            personal || text == manifest_for(id, UPGRADE_SOURCE),
            "not a supported upgrade source"
        );
        let input = Directory::private(&old)?;
        input.check_control()?;
        ensure!(
            personal
                || matches!(old.join("confirmed").symlink_metadata(), Err(e) if e.kind()==io::ErrorKind::NotFound),
            "unexpected source confirmation"
        );
        stage(&source, Some(destination), |root| {
            let control = root.with_file_name("candidate");
            private_dir(&control)?;
            let owner = OwnerLock::acquire(&control)?;
            let mut copied = Vec::new();
            let mut names = vec![DATABASE];
            if personal {
                names.push("confirmed");
            }
            if !personal || old.join("workspace.sqlite3-wal").try_exists()? {
                names.push("workspace.sqlite3-wal");
            }
            for name in names {
                let mut file = create(&control.join(name))?;
                let original = input.file(name).context(SetupFailure::SourceUnavailable)?;
                copied.push((name, Fingerprint::read(original, &mut file)?));
                file.sync_all()?;
            }
            let index = match old.join("workspace.sqlite3-shm").symlink_metadata() {
                Ok(_) => Some(input.file("workspace.sqlite3-shm")?),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            let cursor = Store::upgrade_copy(
                &control,
                &owner,
                index.as_ref(),
                if personal { format } else { UPGRADE_SOURCE },
            )?;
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
            File::open(control.join("objects/sha256"))?.sync_all()?;
            let revisions = ws.revisions.len();
            ws.begin_restored_epoch(None)?;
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
                manifest_text(&old)? == (id, text),
                "source manifest changed"
            );
            for (name, expected) in copied {
                ensure!(
                    Fingerprint::read(input.file(name)?, io::sink())? == expected,
                    "source changed during upgrade"
                );
            }
            File::open(&control)?.sync_all()?;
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
