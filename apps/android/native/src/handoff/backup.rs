//! Verified cold snapshots and read-only migration provenance for the
//! shared Android workbench. The owner is responsible for snapshot capture.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trace {
    package: Package,
    selection: Option<Selection>,
    cursor: Cursor,
    decisions: Decisions,
    sha256: Option<String>,
    target: Cursor,
    count: usize,
    receipt: Receipt,
    source_seal: Option<String>,
    target_seal: String,
}

impl Source {
    pub(super) fn validate_history(&self) -> Result<()> {
        ensure!(
            self.package == Package::Gpui || self.history.is_empty(),
            "unexpected history"
        );
        let mut next = &self.cursor;
        let mut epochs = std::collections::HashSet::from([next.epoch]);
        for (index, step) in self.history.iter().enumerate().rev() {
            ensure!(
                (index == 0 || step.package == Package::Gpui)
                    && !step.cursor.root.is_nil()
                    && step.cursor.root == next.root
                    && step.target.root == next.root
                    && !step.cursor.epoch.is_nil()
                    && epochs.insert(step.cursor.epoch)
                    && !step.target.epoch.is_nil()
                    && step.target.epoch == next.epoch
                    && step.target.seq <= next.seq
                    && is_digest(&step.target_seal)
                    && step.sha256.as_deref().is_none_or(is_digest)
                    && step.source_seal.as_deref().is_none_or(is_digest)
                    && step.sha256.is_some() == (step.package != Package::Native)
                    && step.source_seal.is_some() == (step.package == Package::Native),
                "unrelated migration record"
            );
            match (&step.package, &step.selection) {
                (Package::Native | Package::Preview, Some(selected)) => selected.validate()?,
                (Package::Gpui | Package::Lab, None) => {
                    let d = &step.decisions;
                    ensure!(
                        d.pending.is_none()
                            && d.retired.is_none()
                            && d.acknowledged.is_none()
                            && step.receipt == Receipt::None,
                        "unexpected archived decision"
                    );
                }
                _ => anyhow::bail!("invalid historical selection"),
            }
            next = &step.cursor;
        }
        Ok(())
    }

    // Historical native requests remain read-only. Compare the recorded
    // result with the restored ledger, never with a live SQLite database.
    pub(super) fn verify_receipts(&self, db: &Workspace) -> Result<()> {
        if let Some(first) = self.history.first() {
            ensure!(
                first.receipt == Receipt::lookup(db, first.decisions.pending.as_deref()),
                "archived receipt mismatch"
            );
        }
        Ok(())
    }

    pub(super) fn history_description(&self) -> String {
        let mut text = format!(
            "已保留 {} 条以往迁移核对记录，仅供追溯，不会重发请求。恢复会更换世代。",
            self.history.len()
        );
        if let Some(first) = self.history.first()
            && let Some(change) = &first.decisions.pending
        {
            text.push_str(&format!(
                "\n\n{} · 原世代 {}\n{}\n历史请求原文（只读）\n{change}",
                first.package.label(),
                first.cursor.epoch,
                first.receipt.description()
            ));
        }
        text
    }
}

fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn try_setup(file: &File) -> Result<()> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(fs::TryLockError::WouldBlock) => Err(Failure::SetupBusy.into()),
        Err(e) => Err(e).context(Failure::SetupUnreadable),
    }
}

/// Hold the settings lock through publication of a new GPUI vault. Even an
/// empty journal belongs to an earlier identity. A missing vault alongside
/// one must not start a new installation, import or restore.
pub fn guard_new_vault(paths: &WorkspacePaths) -> Result<File> {
    lock_ledger(paths, Purpose::Initialize)
}

enum Purpose {
    Initialize,
    Export,
}

// The journal is private device state. Keep the same lock as Desk from
// inspection through capture, including Lab export. Never replay a request.
pub(super) fn ledger(paths: &WorkspacePaths) -> Result<File> {
    lock_ledger(paths, Purpose::Export)
}

fn lock_ledger(paths: &WorkspacePaths, purpose: Purpose) -> Result<File> {
    let state = paths.state_dir();
    let lock =
        open_private_file(&state.join(".settings.lock")).context(Failure::SetupUnreadable)?;
    try_setup(&lock)?;
    for entry in fs::read_dir(state).context(Failure::LedgerUnreadable)? {
        let entry = entry.context(Failure::LedgerUnreadable)?;
        let name = entry.file_name();
        let journal = name.as_encoded_bytes().starts_with(b"desktop-daily-");
        if matches!(purpose, Purpose::Initialize) {
            ensure!(
                !journal && name != "workspace.json",
                Failure::WorkspaceChanged
            );
        } else if journal {
            let record = paths
                .read_state_file(&entry.path())
                .context(Failure::LedgerUnreadable)?;
            ensure!(record.is_empty(), Failure::Pending);
        }
    }
    Ok(lock)
}

pub(super) fn capture(paths: &WorkspacePaths, setup: File, snapshot: Snapshot) -> Result<Value> {
    let work = tempfile::tempdir_in(paths.data_dir()).context(Failure::SetupUnreadable)?;
    let backup = work.path().join("backup");
    let result = (|| {
        let settings = ledger(paths)?;
        let root = paths.vault_root();
        ensure!(
            root.symlink_metadata()
                .context(Failure::WorkspaceChanged)?
                .is_dir()
                && mcbtodo_platform::workspace::location::resolve(paths, None)
                    .context(Failure::WorkspaceChanged)?
                    == root,
            Failure::WorkspaceChanged
        );
        snapshot(paths, &backup)?;
        drop(settings);
        drop(setup);
        export_gpui(paths.home_dir(), &backup)
    })();
    failure::finish(result, work.close())
}

/// Package a snapshot taken under the running GPUI owner's lock. Do not
/// reopen its vault or include device state, live tokens or unapproved work.
pub fn export_gpui(files: &Path, backup: &Path) -> Result<Value> {
    let install = Install::open(files).context(Failure::Verification)?;
    let lock = open_private_file(&install.paths.state_dir().join("android-open.lock"))
        .context(Failure::Verification)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Err(Failure::VerifyBusy.into()),
        Err(e) => return Err(e).context(Failure::Verification),
    }
    // Only the owner's temporary snapshot is an input. A path from an
    // Activity, a live vault or an unrelated workspace is never eligible.
    let parent = backup.parent().context(Failure::Verification)?;
    ensure!(
        parent.parent() == Some(&install.paths.data_dir())
            && parent != install.vault
            && parent != install.review
            && parent != install.paths.state_dir()
            && backup.file_name().is_some_and(|name| name == "backup")
            && backup.canonicalize().context(Failure::Verification)? == backup,
        Failure::Verification
    );
    let out = files.join("workspace.out.tar");
    ensure!(
        metadata_if_present(&out)
            .context(Failure::Publish)?
            .is_none_or(|meta| meta.is_file()),
        Failure::Publish
    );
    let snapshot = Workspace::verify_backup(backup).context(Failure::Verification)?;
    let envelope = envelope(&install, &snapshot.cursor).context(Failure::WrongInstallation)?;
    let scratch = tempfile::tempdir_in(install.paths.data_dir()).context(Failure::Archive)?;
    let result = (|| {
        let extracted = scratch.path().join("extracted");
        let mut file = tempfile::NamedTempFile::new_in(files).context(Failure::Archive)?;
        let sha256 = archive::pack(
            backup,
            file.as_file_mut(),
            Some(&serde_json::to_vec(&envelope).context(Failure::Archive)?),
            &extracted,
        )?;
        let restored = scratch.path().join("verified");
        ensure!(
            Workspace::restore(&extracted, &restored)
                .context(Failure::Verification)?
                .snapshot
                == snapshot,
            Failure::Verification
        );
        let db = Workspace::open(&restored).context(Failure::Verification)?;
        envelope
            .source
            .verify_receipts(&db)
            .context(Failure::Verification)?;
        let count = db.current().context(Failure::Verification)?.items().count();
        file.as_file().sync_all().context(Failure::Publish)?;
        file.persist(out).context(Failure::Publish)?;
        File::open(files)
            .and_then(|dir| dir.sync_all())
            .context(Failure::Sync)?;
        Ok(json!({"ok":true, "count":count, "sha256":sha256}))
    })();
    failure::finish(result, scratch.close())
}

fn envelope(install: &Install, cursor: &Cursor) -> Result<Envelope> {
    ensure!(
        install.vault.symlink_metadata()?.is_dir()
            && workspace_id(&install.vault)? == cursor.root
            && !exists(&install.input)?,
        "wrong or incomplete installation"
    );
    let mut history = Vec::new();
    if exists(&install.review)? {
        let prior = install.record()?;
        ensure!(
            prior.approved
                && !exists(&install.review.join("candidate"))?
                && (prior.source.package == Package::Native || !legacy_exists(&install.base)?),
            "unapproved record"
        );
        history = prior.source.history;
        history.push(Trace {
            package: prior.source.package,
            cursor: prior.source.cursor,
            selection: prior.source.selection,
            decisions: prior.source.decisions,
            sha256: prior.sha256,
            target: prior.target,
            count: prior.count,
            receipt: prior.receipt,
            source_seal: prior.source_seal,
            target_seal: prior.target_seal,
        });
    } else {
        ensure!(!legacy_exists(&install.base)?, "missing migration history");
    }
    let source = Source {
        package: Package::Gpui,
        selection: None,
        cursor: cursor.clone(),
        decisions: Decisions {
            pending: None,
            retired: None,
            acknowledged: None,
        },
        history,
    };
    source.validate_history()?;
    let mut envelope = Envelope {
        version: 1,
        snapshot: cursor.clone(),
        source,
        sha256: String::new(),
    };
    envelope.sha256 = envelope.checksum()?;
    Ok(envelope)
}
