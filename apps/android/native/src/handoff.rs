//! First launch of the shared workbench. A file selected through SAF and an
//! inherited private root both lead to the same offline review. A durable
//! approval precedes the only publication point, a no-replace directory rename.
use super::{
    Cursor, Id, Workspace,
    transfer::{Selection, archive, reconcile, selection, write_record},
};
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::{
    WorkspacePaths,
    private_file::{metadata_if_present, open_private_file, read_private_file},
    workspace::manifest::{requires_upgrade, workspace_id},
};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

mod backup;
mod failure;
use backup::Trace;
pub use backup::{export_gpui, guard_new_vault};
pub use failure::Failure;

type Snapshot = fn(&WorkspacePaths, &Path) -> Result<()>;

const RECORD_LIMIT: u64 = 8 * 1024 * 1024;
const JOURNAL: &str = "android-handoff.json";
const INPUT: &str = "workspace.in.tar";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Prepare {
        pending: Value,
        #[serde(default)]
        has_history: bool,
    },
    Import {
        pending: Value,
        #[serde(default)]
        has_history: bool,
    },
    Confirm {
        token: Id,
        pending: Value,
        #[serde(default)]
        has_history: bool,
    },
    Cancel {
        token: Id,
    },
    Review {},
    ExportLab {},
    Backup {},
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Package {
    Native,
    Preview,
    Lab,
    Gpui,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decisions {
    pending: Option<String>,
    retired: Option<String>,
    acknowledged: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    package: Package,
    selection: Option<Selection>,
    cursor: Cursor,
    decisions: Decisions,
    // Flat, read-only provenance. Never feed archived decisions back into
    // the active request ledger. Preserve the checksum of earlier formats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<Trace>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    snapshot: Cursor,
    source: Source,
    sha256: String,
}

fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

impl Envelope {
    fn checksum(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&(
            self.version,
            &self.snapshot,
            &self.source,
        ))?))
    }

    fn verified(self, snapshot: &Cursor) -> Result<Source> {
        ensure!(
            self.version == 1
                && self.snapshot == *snapshot
                && self.source.cursor.root == snapshot.root
                && self.sha256 == self.checksum()?,
            "invalid handoff metadata"
        );
        self.source.validate_history()?;
        if self.source.package == Package::Gpui {
            ensure!(
                self.snapshot == self.source.cursor,
                "different backup generation"
            );
        }
        match (self.source.package, &self.source.selection) {
            (Package::Preview, Some(selected)) => selected.validate()?,
            (Package::Lab | Package::Gpui, None) => {
                let d = &self.source.decisions;
                ensure!(
                    d.pending.is_none() && d.retired.is_none() && d.acknowledged.is_none(),
                    "unexpected native decisions"
                );
            }
            _ => anyhow::bail!("unrecognized source"),
        }
        Ok(self.source)
    }
}

// An old SQLite root must never be opened directly. Core upgrade already
// restores an independent epoch. Current roots take the normal backup route.
fn copy_root(root: &Path, dest: &Path) -> Result<Cursor> {
    ensure!(root.symlink_metadata()?.is_dir(), "invalid source");
    if requires_upgrade(root)? {
        return Ok(Workspace::upgrade(root, dest)?.source);
    }
    let scratch = tempfile::tempdir_in(dest.parent().context("missing parent")?)?;
    let backup = scratch.path().join("backup");
    let info = Workspace::backup_root(root, &backup)?;
    ensure!(
        Workspace::restore(&backup, dest)?.snapshot == info,
        "backup changed"
    );
    Ok(info.cursor)
}

fn export(
    root: &Path,
    out: &Path,
    package: Package,
    selected: Option<Selection>,
    decisions: Decisions,
) -> Result<Value> {
    let scratch = tempfile::tempdir_in(out.parent().context("missing parent")?)?;
    ensure!(root.symlink_metadata()?.is_dir(), "invalid source");
    let (cursor, db) = if requires_upgrade(root)? {
        let upgraded = scratch.path().join("upgraded");
        let cursor = Workspace::upgrade(root, &upgraded)?.source;
        (cursor, Workspace::open(&upgraded)?)
    } else {
        let db = Workspace::open(root)?;
        (db.head().clone(), db)
    };
    let mut note = Envelope {
        version: 1,
        snapshot: db.head().clone(),
        sha256: String::new(),
        source: Source {
            package,
            selection: selected,
            history: vec![],
            cursor,
            decisions,
        },
    };
    note.sha256 = note.checksum()?;
    let count = db.current()?.items().count();
    let sha256 = archive::export_with(&db, out, Some(&serde_json::to_vec(&note)?))?;
    Ok(json!({"ok":true, "count":count, "sha256":sha256}))
}

pub(super) fn export_preview(
    base: &Path,
    pending: Value,
    retired: Value,
    acknowledged: Value,
) -> Result<Value> {
    let selected = selection(base)?;
    let decisions = Decisions {
        pending: serde_json::from_value(pending)?,
        retired: serde_json::from_value(retired)?,
        acknowledged: serde_json::from_value(acknowledged)?,
    };
    export(
        &selected.root(base)?,
        &base.with_added_extension("out.tar"),
        Package::Preview,
        Some(selected),
        decisions,
    )
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Receipt {
    None,
    Matched(Id),
    Missing(Id),
    Unverified,
}

impl Receipt {
    fn lookup(db: &Workspace, pending: Option<&str>) -> Self {
        let Some(change) = pending else {
            return Self::None;
        };
        match reconcile(db, change) {
            Ok((id, true)) => Self::Matched(id),
            Ok((id, false)) => Self::Missing(id),
            Err(_) => Self::Unverified,
        }
    }
    fn description(&self) -> String {
        match self {
            Self::None => "没有待核对请求。".into(),
            Self::Matched(id) => {
                format!("请求 {id} 的编号、内容和原工作区世代与回执相符。请勿重复提交。")
            }
            Self::Missing(id) => format!("未查到请求 {id} 的回执，结果未知。请先核对任务。"),
            Self::Unverified => {
                "无法核对原请求的内容、工作区或回执，结果未知。请保留原数据。".into()
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    token: Id,
    source: Source,
    sha256: Option<String>,
    target: Cursor,
    count: usize,
    receipt: Receipt,
    approved: bool,
    // No-op writes can change the durable decision seal without advancing
    // the business cursor. Observe both before accepting the user's review.
    source_seal: Option<String>,
    target_seal: String,
}

fn confirmation(root: &Path) -> Result<String> {
    let seal = root.join(".mcb/confirmed");
    let meta = seal.symlink_metadata()?;
    ensure!(meta.is_file() && meta.len() <= 8192, "invalid confirmation");
    Ok(digest(&fs::read(seal)?))
}

impl Package {
    fn label(self) -> &'static str {
        match self {
            Package::Native => "本机旧版",
            Package::Preview => "原生测试版 .preview",
            Package::Lab => "实验版 .desktop.lab",
            Package::Gpui => "正式版备份",
        }
    }
}

impl Record {
    fn view(&self) -> Value {
        let from = &self.source.cursor;
        let label = self.source.package.label();
        let mut message = format!(
            "{label}\n工作区 {}\n原世代 {} · 版本 {}\n新世代 {}\n共 {} 项工作。\n\n",
            from.root, from.epoch, from.seq, self.target.epoch, self.count
        );
        if self.source.package == Package::Gpui {
            message.push_str(&self.source.history_description());
        } else {
            message.push_str(&self.receipt.description());
        }
        if let Some(change) = &self.source.decisions.pending {
            message.push_str(&format!("\n原请求（保留原文，不会重发）\n{change}"));
        }
        if let Some(sha) = &self.sha256 {
            message.push_str(&format!("\n\n请与导出时的 SHA-256 核对\n{sha}"));
        }
        if !self.approved {
            message.push_str("\n\n请核对以上内容。确认后启用副本，原库保留。");
        }
        json!({"ok":true,"status":if self.approved {"ready"} else {"review"},
            "token":self.token,"count":self.count,"source":from,"target":self.target,
            "imported":self.sha256.is_some(),"sha256":self.sha256, "message":message,
            "pending":self.source.decisions.pending, "receipt":self.receipt,
            "selection":self.source.selection,"history_count":self.source.history.len()})
    }
}

#[derive(PartialEq, Eq)]
enum Stage {
    Native,
    Refresh,
    Import,
}

struct Install {
    base: PathBuf,
    input: PathBuf,
    paths: WorkspacePaths,
    vault: PathBuf,
    review: PathBuf,
}

fn exists(path: &Path) -> Result<bool> {
    Ok(metadata_if_present(path)?.is_some())
}

fn publish(source: &Path, target: &Path) -> Result<()> {
    renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE)?;
    File::open(target.parent().context("missing destination parent")?)?.sync_all()?;
    File::open(source.parent().context("missing source parent")?)?.sync_all()?;
    Ok(())
}

fn status(label: &str) -> Value {
    json!({"ok":true,"status":label})
}

impl Install {
    fn open(files: &Path) -> Result<Self> {
        ensure!(
            files.is_absolute() && files.symlink_metadata()?.is_dir(),
            "invalid application directory"
        );
        let paths = WorkspacePaths::from_home(files.canonicalize()?);
        paths.prepare_state()?;
        let data = paths.data_dir();
        Ok(Self {
            base: files.join("workspace"),
            input: files.join(INPUT),
            vault: paths.vault_root(),
            review: data.join("android-handoff"),
            paths,
        })
    }

    fn record(&self) -> Result<Record> {
        ensure!(
            self.review.symlink_metadata()?.is_dir(),
            "bad handoff directory"
        );
        let file = read_private_file(&self.review.join(JOURNAL))?;
        ensure!(file.metadata()?.len() <= RECORD_LIMIT, "handoff too large");
        let record: Record = serde_json::from_reader(file)?;
        ensure!(
            !record.token.is_nil()
                && record.source.cursor.root == record.target.root
                && record.sha256.is_some() == (record.source.package != Package::Native),
            "invalid migration"
        );
        record.source.validate_history()?;
        Ok(record)
    }

    fn stage(&self, pending: Option<String>, mode: Stage) -> Result<Value> {
        let temp = tempfile::tempdir_in(self.paths.data_dir())?;
        let staged = temp.path().join("candidate");
        let (source, sha256, source_seal) = if mode == Stage::Import {
            let (sha, note, snapshot) = archive::restore(&self.input, &staged, true)?;
            let envelope: Envelope = serde_json::from_slice(&note.context("missing handoff")?)?;
            (envelope.verified(&snapshot)?, Some(sha), None)
        } else {
            let selected = selection(&self.base)?;
            let root = selected.root(&self.base)?;
            let cursor = copy_root(&root, &staged)?;
            let decisions = Decisions {
                pending,
                retired: None,
                acknowledged: None,
            };
            (
                Source {
                    package: Package::Native,
                    selection: Some(selected),
                    history: vec![],
                    cursor,
                    decisions,
                },
                None,
                Some(confirmation(&root)?),
            )
        };
        let db = Workspace::open(&staged)?;
        ensure!(
            source.cursor.root == db.head().root && source.cursor.epoch != db.head().epoch,
            "copy identity"
        );
        source.verify_receipts(&db)?;
        let record = Record {
            token: Id::new_v4(),
            target: db.head().clone(),
            count: db.current()?.items().count(),
            receipt: Receipt::lookup(&db, source.decisions.pending.as_deref()),
            source,
            sha256,
            source_seal,
            approved: false,
            target_seal: confirmation(&staged)?,
        };
        drop(db);
        let journal = temp.path().join(JOURNAL);
        write_record(&journal, &record)?;
        ensure!(
            journal.metadata()?.len() <= RECORD_LIMIT,
            "handoff too large"
        );
        // Never expose half of an import: publish the record with its copy.
        if mode == Stage::Refresh {
            // Exchange only our own superseded, unapproved same-package copy.
            // On a crash either complete review is usable, never half of each.
            renameat_with(CWD, temp.path(), CWD, &self.review, RenameFlags::EXCHANGE)?;
            File::open(self.paths.data_dir())?.sync_all()?;
        } else {
            publish(temp.path(), &self.review)?;
            let _ = temp.keep();
        }
        Ok(record.view())
    }

    fn resume(
        &self,
        pending: Option<String>,
        has_history: bool,
        token: Option<Id>,
    ) -> Result<Value> {
        let mut record = self.record()?;
        let source = &record.source;
        ensure!(
            token.is_none_or(|id| id == record.token),
            "different review"
        );
        if source.package == Package::Native {
            ensure!(
                source.decisions.pending == pending
                    && source.selection.as_ref() == Some(&selection(&self.base)?),
                "pending request or selected copy changed"
            );
        } else {
            ensure!(
                !has_history && pending.is_none() && !legacy_exists(&self.base)?,
                "native history present"
            );
        }
        let staged = self.review.join("candidate");
        if exists(&self.vault)? {
            ensure!(
                record.approved
                    && !exists(&staged)?
                    && self.vault.symlink_metadata()?.is_dir()
                    && workspace_id(&self.vault)? == record.target.root,
                "unexpected destination"
            );
            // A live Desk may already own the database. Do not reopen it, and
            // do not reject subsequent legitimate edits in the new workspace.
            return Ok(status("ready"));
        }
        ensure!(
            staged.symlink_metadata()?.is_dir(),
            "staged workspace missing"
        );
        if source.package == Package::Native {
            let root = selection(&self.base)?.root(&self.base)?;
            ensure!(root.symlink_metadata()?.is_dir(), "invalid root");
            let current = if requires_upgrade(&root)? {
                let scratch = tempfile::tempdir_in(self.paths.data_dir())?;
                Workspace::upgrade(&root, &scratch.path().join("verify"))?.source
            } else {
                Workspace::open(&root)?.head().clone()
            };
            if current != source.cursor || record.source_seal != Some(confirmation(&root)?) {
                ensure!(
                    token.is_none() && !record.approved && current.root == source.cursor.root,
                    "source changed"
                );
                return self.stage(pending, Stage::Refresh);
            }
        }
        let db = Workspace::open(&staged)?;
        ensure!(
            db.head() == &record.target
                && record.target_seal == confirmation(&staged)?
                && record.receipt == Receipt::lookup(&db, source.decisions.pending.as_deref()),
            "review changed"
        );
        source.verify_receipts(&db)?;
        drop(db);
        if !record.approved {
            if token.is_none() {
                return Ok(record.view());
            }
            record.approved = true;
            write_record(&self.review.join(JOURNAL), &record)?;
        }
        publish(&staged, &self.vault)?;
        Ok(status("ready"))
    }

    fn cancel(&self, token: Id) -> Result<Value> {
        let record = self.record()?;
        ensure!(
            token == record.token
                && record.sha256.is_some()
                && !record.approved
                && !exists(&self.vault)?
                && !legacy_exists(&self.base)?,
            "not a cancellable import"
        );
        let scratch = tempfile::tempdir_in(self.paths.data_dir())?;
        if exists(&self.input)? {
            fs::remove_file(&self.input)?;
        }
        publish(&self.review, &scratch.path().join("cancelled"))?;
        Ok(status("fresh"))
    }

    fn run(&self, operation: Operation, snapshot: Snapshot) -> Result<Value> {
        let state = self.paths.state_dir();
        let setup = open_private_file(&state.join("android-open.lock"))
            .context(Failure::SetupUnreadable)?;
        let _export = match operation {
            Operation::Backup {} | Operation::ExportLab {} => {
                let export = open_private_file(&state.join("android-backup.lock"))
                    .context(Failure::SetupUnreadable)?;
                backup::try_setup(&export)?;
                backup::try_setup(&setup)?;
                Some(export)
            }
            _ => {
                setup.lock().context(Failure::SetupUnreadable)?;
                None
            }
        };
        // Recheck on confirmation too. State may change while a review is open.
        // Existing GPUI roots must remain accessible to reconcile pending IDs.
        let _new_vault = if matches!(
            operation,
            Operation::Prepare { .. } | Operation::Import { .. } | Operation::Confirm { .. }
        ) && !exists(&self.vault)?
        {
            Some(guard_new_vault(&self.paths)?)
        } else {
            None
        };
        match operation {
            Operation::Review {} => {
                let record = self.record()?;
                ensure!(
                    !record.approved
                        || (self.vault.symlink_metadata()?.is_dir()
                            && workspace_id(&self.vault)? == record.target.root),
                    "publication incomplete"
                );
                Ok(record.view())
            }
            Operation::Cancel { token } => self.cancel(token),
            Operation::Backup {} => backup::capture(&self.paths, setup, snapshot),
            Operation::ExportLab {} => {
                let _ledger = backup::ledger(&self.paths)?;
                export(
                    &self.vault,
                    &self.base.with_added_extension("out.tar"),
                    Package::Lab,
                    None,
                    Decisions {
                        pending: None,
                        retired: None,
                        acknowledged: None,
                    },
                )
            }
            Operation::Confirm {
                pending,
                has_history,
                token,
            } => self.resume(serde_json::from_value(pending)?, has_history, Some(token)),
            Operation::Import {
                pending,
                has_history,
            } => {
                ensure!(
                    pending.is_null()
                        && !has_history
                        && !exists(&self.review)?
                        && !exists(&self.vault)?
                        && !legacy_exists(&self.base)?,
                    "workspace already exists"
                );
                self.stage(None, Stage::Import)
            }
            Operation::Prepare {
                pending,
                has_history,
            } => {
                let pending: Option<String> = serde_json::from_value(pending)?;
                if exists(&self.review)? {
                    return self.resume(pending, has_history, None);
                }
                if legacy_exists(&self.base)? {
                    ensure!(!exists(&self.vault)?, "ambiguous workspaces");
                    return self.stage(pending, Stage::Native);
                }
                ensure!(
                    !has_history && pending.is_none(),
                    "missing legacy workspace"
                );
                if exists(&self.vault)? {
                    ensure!(
                        self.vault.symlink_metadata()?.is_dir(),
                        "invalid destination"
                    );
                    workspace_id(&self.vault)?;
                    return Ok(status("ready"));
                }
                if exists(&self.input)? {
                    return self.stage(None, Stage::Import);
                }
                Ok(status("fresh"))
            }
        }
    }
}

fn legacy_exists(base: &Path) -> Result<bool> {
    Ok(exists(base)? || has_selection_data(base)?)
}

pub(super) fn has_selection_data(base: &Path) -> Result<bool> {
    if exists(&base.with_added_extension("selected"))?
        || exists(&base.with_added_extension("preview"))?
    {
        return Ok(true);
    }
    let prefix = base.with_added_extension("copy-");
    let name = prefix
        .file_name()
        .context("missing name")?
        .as_encoded_bytes();
    for file in fs::read_dir(base.parent().context("missing parent")?)? {
        if file?.file_name().as_encoded_bytes().starts_with(name) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Local JNI adapter for UpgradeActivity. The pending key is mandatory even
/// when its value is null. No request contains an arbitrary filesystem path.
pub fn dispatch(files: &Path, request: &str) -> String {
    with_owner(files, request, |_, _| Err(Failure::OwnerUnavailable.into()))
}

/// Only the GPUI owner can supply the snapshot operation. The Activity
/// never gets to select the source or the private snapshot destination.
pub fn with_owner(files: &Path, request: &str, snapshot: Snapshot) -> String {
    let result = std::panic::catch_unwind(|| {
        let op = serde_json::from_str(request).context(Failure::InvalidRequest)?;
        let exporting = matches!(op, Operation::Backup {} | Operation::ExportLab {});
        if exporting {
            ensure!(
                std::env::var_os("MCB_SESSION").is_none(),
                Failure::IdentityDenied
            );
        }
        let install = Install::open(files).context(Failure::SetupUnreadable)?;
        let result = install.run(op, snapshot);
        if exporting {
            result
        } else {
            result.map_err(|e| {
                if e.is::<Failure>() {
                    e
                } else {
                    e.context(Failure::Migration)
                }
            })
        }
    });
    match result {
        Ok(Ok(view)) => view,
        Ok(Err(e)) => failure::reply(e),
        Err(_) => failure::reply(Failure::Internal.into()),
    }
    .to_string()
}
