//! Android owns a single selected root. Copying, verification and selecting it
//! are separate decisions. The only publication point is an atomic private index.
use super::{Cursor, Id, Input, Workspace};
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::workspace::manifest::requires_upgrade;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
pub(super) mod archive;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Transfer {
    Export {
        cursor: String,
    },
    ExportPreview {
        pending: Value,
        retired: Value,
        acknowledged: Value,
    },
    Restore {
        cursor: String,
    },
    Upgrade {},
    Previous {
        cursor: String,
    },
    Resume {},
    Activate {
        token: Id,
    },
    Pending {
        change: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
enum Slot {
    Initial,
    Copy(Id),
}
impl Slot {
    fn path(self, base: &Path) -> PathBuf {
        match self {
            Self::Initial => base.into(),
            Self::Copy(id) => base.with_added_extension(format!("copy-{id}")),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    current: Slot,
    history: Vec<Slot>,
    activated: Id,
}

pub(super) fn write_record(path: &Path, record: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("missing private directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&serde_json::to_vec(record)?)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

pub(super) fn selection(base: &Path) -> Result<Selection> {
    let path = base.with_added_extension("selected");
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(
                meta.is_file() && meta.len() <= 1024 * 1024,
                "bad private selection"
            );
            let selected: Selection = serde_json::from_reader(File::open(path)?)?;
            ensure!(!selected.activated.is_nil(), "missing activation");
            selected.validate()?;
            Ok(selected)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Selection {
            current: Slot::Initial,
            history: vec![],
            activated: Id::nil(),
        }),
        Err(e) => Err(e.into()),
    }
}
impl Selection {
    pub(super) fn validate(&self) -> Result<()> {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        for slot in self.history.iter().chain([&self.current]) {
            ensure!(
                !matches!(slot, Slot::Copy(id) if id.is_nil()) && seen.insert(slot),
                "invalid selection"
            );
        }
        ensure!(
            !self.activated.is_nil() || (self.current == Slot::Initial && self.history.is_empty()),
            "inactive copy"
        );
        Ok(())
    }
    pub(super) fn root(&self, base: &Path) -> Result<PathBuf> {
        let path = self.current.path(base);
        ensure!(!path.is_symlink(), "invalid root");
        // Never initialize a replacement if a selected copy is missing.
        if !self.activated.is_nil() {
            ensure!(path.join(".mcb").is_dir(), "missing selected root");
        }
        Ok(path)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    token: Id,
    selection: Id,
    kind: Kind,
    source: Cursor,
    target: Slot,
    expected: Cursor,
    count: usize,
    sha256: Option<String>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Upgrade,
    Restore,
    Previous,
}
impl Preview {
    fn view(&self) -> Value {
        json!({"ok":true,"op":self.kind,"token":self.token,"count":self.count,"source":self.source,"target":self.expected,"sha256":self.sha256})
    }
    fn checked(base: &Path, selected: &Selection) -> Result<Self> {
        let p: Self = serde_json::from_reader(File::open(base.with_added_extension("preview"))?)?;
        ensure!(p.selection == selected.activated, "stale preview");
        let active = selected.root(base)?;
        if p.kind == Kind::Upgrade {
            ensure!(requires_upgrade(&active)?, "upgrade source changed");
            // Never open a legacy database with the new SQLite owner.
            let check = tempfile::tempdir_in(base.parent().context("missing parent")?)?;
            ensure!(
                Workspace::upgrade(&active, &check.path().join("copy"))?.source == p.source,
                "old content changed"
            );
        } else {
            ensure!(
                Workspace::open(&active)?.head() == &p.source,
                "active work changed"
            );
        }
        let copy = p.target.path(base);
        ensure!(
            !copy.is_symlink() && Workspace::open(&copy)?.head() == &p.expected,
            "copy changed"
        );
        Ok(p)
    }
}

fn verify(root: &Path, cursor: &str) -> Result<Workspace> {
    let db = Workspace::open(root)?;
    let observed: Cursor = serde_json::from_str(cursor)?;
    ensure!(db.head() == &observed, "stale board");
    Ok(db)
}

pub(super) fn run(base: &Path, operation: Transfer) -> Result<String> {
    let mut selected = selection(base)?;
    let root = selected.root(base)?;
    let parent = base.parent().context("missing private directory")?;
    let draft = base.with_added_extension("preview");
    let token = Id::new_v4();
    let slot = Slot::Copy(token);
    let path = slot.path(base);
    let (kind, source, target, sha256) = match operation {
        Transfer::Export { cursor } => {
            let db = verify(&root, &cursor)?;
            let out = base.with_added_extension("out.tar");
            let digest = archive::export(&db, &out)?;
            return Ok(json!({"ok":true,"sha256":digest,"count":db.current()?.items().count(),"target":db.head()}).to_string());
        }
        Transfer::ExportPreview {
            pending,
            retired,
            acknowledged,
        } => {
            return Ok(
                super::handoff::export_preview(base, pending, retired, acknowledged)?.to_string(),
            );
        }
        Transfer::Pending { change } => {
            let db = Workspace::open(&root)?;
            let (request_id, found) = reconcile(&db, &change)?;
            return Ok(json!({"ok":true,"receipt":found,"request_id":request_id}).to_string());
        }
        Transfer::Resume {} => return Ok(Preview::checked(base, &selected)?.view().to_string()),
        Transfer::Activate { token } => {
            ensure!(!token.is_nil(), "missing token");
            if selected.activated != token {
                let preview = Preview::checked(base, &selected)?;
                ensure!(preview.token == token, "different preview");
                selected.history.retain(|s| *s != preview.target);
                match preview.kind {
                    Kind::Upgrade => {} // Retain the legacy root outside the new owner.
                    Kind::Restore => selected.history.push(selected.current),
                    // Rotate through all retained roots, including those older than
                    // the last pair. Returning to an earlier copy also needs review.
                    Kind::Previous => selected.history.insert(0, selected.current),
                }
                selected.current = preview.target;
                selected.activated = token;
                write_record(&base.with_added_extension("selected"), &selected)?;
            }
            return Ok(json!({"ok":true,"activated":token}).to_string());
        }
        Transfer::Upgrade {} => {
            ensure!(requires_upgrade(&root)?, "no known legacy workspace");
            let upgraded = Workspace::upgrade(&root, &path)?;
            (Kind::Upgrade, upgraded.source, slot, None)
        }
        Transfer::Restore { cursor } => {
            let db = verify(&root, &cursor)?;
            let digest = archive::import(&base.with_added_extension("in.tar"), &path)?;
            (Kind::Restore, db.head().clone(), slot, Some(digest))
        }
        Transfer::Previous { cursor } => {
            let db = verify(&root, &cursor)?;
            let previous = *selected.history.last().context("no previous workspace")?;
            (Kind::Previous, db.head().clone(), previous, None)
        }
    };
    let copy = Workspace::open(&target.path(base))?;
    let preview = Preview {
        token,
        selection: selected.activated,
        kind,
        source,
        target,
        count: copy.current()?.items().count(),
        expected: copy.head().clone(),
        sha256,
    };
    let replaced = File::open(&draft)
        .ok()
        .and_then(|file| serde_json::from_reader::<_, Preview>(file).ok());
    write_record(&draft, &preview)?;
    // Only retire our own obsolete, never-activated staged copy. All previously
    // used roots remain available, even if a later activation is interrupted.
    if let Some(old) = replaced
        && old.selection == selected.activated
        && let Slot::Copy(id) = old.target
        && id == old.token
        && old.target != selected.current
        && !selected.history.contains(&old.target)
        && old.target != preview.target
    {
        let _ = fs::remove_dir_all(old.target.path(base));
        File::open(parent)?.sync_all()?;
    }
    Ok(preview.view().to_string())
}

/// Match the entire original Android intent, even after an epoch change.
/// Never send a Daily command: a missing receipt must stay missing.
pub(super) fn reconcile(db: &Workspace, change: &str) -> Result<(Id, bool)> {
    let input: Input = serde_json::from_str(change)?;
    let request = input
        .request()
        .ok()
        .flatten()
        .context("expected pending change")?;
    let receipt = db.receipt_for(&request)?;
    if let Some(r) = &receipt {
        ensure!(
            r.request_id == request.request_id
                && r.cursor.root == request.base.root
                && r.cursor.epoch == request.base.epoch
                && r.actor.as_ref().is_some_and(|a| a.input == "android"
                    && a.session.is_none()
                    && a.scope == request.base.root),
            "different receipt"
        );
    }
    Ok((request.request_id, receipt.is_some()))
}
