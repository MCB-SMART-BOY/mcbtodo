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

/// Package a snapshot taken under the running GPUI owner's lock. Do not
/// reopen its vault or include device state, live tokens or unapproved work.
pub fn export_gpui(files: &Path, backup: &Path) -> Result<Value> {
    let install = Install::open(files)?;
    let lock = open_private_file(&install.data.join("state/android-open.lock"))?;
    lock.try_lock()?;
    // Only the owner's temporary snapshot is an input. A path from an
    // Activity, a live vault or an unrelated workspace is never eligible.
    let parent = backup.parent().context("missing snapshot parent")?;
    ensure!(
        parent.parent() == Some(&install.data)
            && parent != install.vault
            && parent != install.review
            && parent != install.data.join("state")
            && backup.file_name().is_some_and(|name| name == "backup")
            && backup.canonicalize()? == backup,
        "unexpected backup path"
    );
    let out = files.join("workspace.out.tar");
    ensure!(
        metadata_if_present(&out)?.is_none_or(|meta| meta.is_file()),
        "invalid private export"
    );
    let snapshot = Workspace::verify_backup(backup)?;
    ensure!(
        install.vault.symlink_metadata()?.is_dir()
            && workspace_id(&install.vault)? == snapshot.cursor.root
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
        cursor: snapshot.cursor.clone(),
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
        snapshot: snapshot.cursor.clone(),
        source,
        sha256: String::new(),
    };
    envelope.sha256 = envelope.checksum()?;
    let scratch = tempfile::tempdir_in(&install.data)?;
    let extracted = scratch.path().join("extracted");
    let mut file = tempfile::NamedTempFile::new_in(files)?;
    let sha256 = archive::pack(
        backup,
        file.as_file_mut(),
        Some(&serde_json::to_vec(&envelope)?),
        &extracted,
    )?;
    let restored = scratch.path().join("verified");
    ensure!(
        Workspace::restore(&extracted, &restored)?.snapshot == snapshot,
        "backup changed"
    );
    let db = Workspace::open(&restored)?;
    envelope.source.verify_receipts(&db)?;
    let count = db.current()?.items().count();
    file.as_file().sync_all()?;
    file.persist(out)?;
    File::open(files)?.sync_all()?;
    Ok(json!({"ok":true, "count":count, "sha256":sha256}))
}
