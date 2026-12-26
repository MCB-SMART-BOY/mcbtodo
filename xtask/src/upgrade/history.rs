//! Black-box checks with genuine historical writers. Only generated data is used.
use super::{Cli, command, create_home};
use crate::engineering::digest;
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Trusted earlier mcbtodo executable with SQLite support. Repeat for each release.
    #[arg(long, required = true)]
    pub(super) baseline: Vec<PathBuf>,
    /// Trusted executable built from the candidate release.
    #[arg(long)]
    pub(super) candidate: PathBuf,
    /// Include a multi-interval history (requires a preview writer that supports it).
    #[arg(long)]
    pub(super) segments: bool,
}

impl Options {
    pub(crate) fn run(&self, root: &Path) -> Result<()> {
        let new = root.join(&self.candidate).canonicalize()?;
        let hash = digest(&new)?;
        println!("reader sha256={hash}");
        for path in &self.baseline {
            let old = root.join(path).canonicalize()?;
            let old_hash = digest(&old)?;
            ensure!(old_hash != hash, "identical writer and reader");
            let trial = tempfile::Builder::new().prefix("mcb-history-").tempdir()?;
            let dir = trial.path();
            let source = dir.join("writer");
            create_home(&source)?;
            let writer = Cli {
                home: &source,
                bin: old,
            };
            let version = writer.execute(&["--version"])?;
            println!("writer {version} sha256={old_hash}");
            exercise(dir, &writer, &new, self.segments)
                .with_context(|| format!("checking {version} at {}", path.display()))?;
        }
        Ok(())
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .context("expected a UTF-8 path for the generated fixture")
}

// Reopening the source with a database client could checkpoint it. Read bytes only.
fn contents(root: &Path) -> Result<BTreeMap<PathBuf, String>> {
    let mut hashes = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                ensure!(
                    entry.file_type()?.is_file(),
                    "unexpected file in generated workspace"
                );
                hashes.insert(path.clone(), digest(&path)?);
            }
        }
    }
    ensure!(!hashes.is_empty());
    Ok(hashes)
}

fn cutover(old: &Value, new: &Value) -> Result<()> {
    for key in ["root", "epoch", "digest"] {
        ensure!(
            old[key].is_string() && new[key].is_string(),
            "missing {key}"
        );
    }
    let expected = old["seq"]
        .as_u64()
        .context("missing source sequence")?
        .checked_add(1);
    ensure!(
        new["root"] == old["root"]
            && new["epoch"] != old["epoch"]
            && new["digest"] != old["digest"]
            && expected.is_some()
            && new["seq"].as_u64() == expected,
        "invalid history transition {old} -> {new}"
    );
    Ok(())
}

fn preserved(prior: &Value, actual: &Value, manager: &Value) -> Result<()> {
    let mut expected = prior.clone();
    // Old personal histories have no attribution grant. Only fill in missing IDs.
    if expected["actor"]["grant"].is_null() {
        ensure!(manager.is_string(), "missing management grant");
        expected["actor"]["grant"] = manager.clone();
    }
    ensure!(actual["cursor"]["digest"].is_string());
    expected["cursor"]["digest"] = actual["cursor"]["digest"].clone();
    ensure!(
        &expected == actual,
        "receipt mismatch for {}",
        prior["request_id"]
    );
    Ok(())
}

struct History {
    snapshot: Value,
    receipts: Vec<Value>,
}

// 0.3 wrote a boolean instead of optional project metadata. The fixture has
// only a non-project root. Never accept a different project or scope identity.
fn expected_scopes(before: &Value) -> Result<Value> {
    let mut scopes = before.clone();
    for scope in scopes.as_array_mut().context("missing scopes")? {
        if scope.get("project") == Some(&Value::Bool(false)) {
            scope["project"] = Value::Null;
        }
    }
    Ok(scopes)
}

impl History {
    fn seed(writer: &Cli<'_>, segments: bool) -> Result<Self> {
        writer.json(&["workspace", "init", "History"])?;
        let mut receipts = vec![
            writer.json(&["add", "Alpha", "--json"])?,
            writer.json(&["add", "Beta", "--after", "Alpha", "--json"])?,
        ];
        if segments {
            for args in [
                &["schedule", "Alpha", "2027-01-05T09:00", "10:30", "--json"][..],
                &[
                    "schedule",
                    "Alpha",
                    "2027-01-07T15:00",
                    "17:00",
                    "--append",
                    "--json",
                ],
                &[
                    "unschedule",
                    "Alpha",
                    "--from",
                    "2027-01-07T15:00",
                    "--json",
                ],
            ] {
                receipts.push(writer.json(args)?);
            }
            let last = receipts.last().context("missing unschedule receipt")?;
            ensure!(
                last.pointer("/effect/direct/previous/segments").is_some(),
                "writer did not record a multi-interval undo value"
            );
        }
        let snapshot = writer.json(&["workspace", "show"])?;
        ensure!(
            snapshot["items"].as_array().is_some_and(|v| v.len() == 2)
                && snapshot["relations"]
                    .as_array()
                    .is_some_and(|v| v.len() == 1)
                && snapshot["cursor"] == receipts.last().context("missing receipt")?["cursor"]
        );
        Ok(Self { snapshot, receipts })
    }

    fn check(&self, reader: &Cli<'_>, head: &Value) -> Result<()> {
        cutover(&self.snapshot["cursor"], head)?;
        let restored = reader.json(&["workspace", "show"])?;
        ensure!(&restored["cursor"] == head);
        ensure!(
            restored["scopes"] == expected_scopes(&self.snapshot["scopes"])?,
            "scopes changed during upgrade"
        );
        for field in ["items", "relations", "events", "members", "resources"] {
            ensure!(
                restored[field] == self.snapshot[field],
                "{field} changed during upgrade"
            );
        }
        let manager = reader.json(&["grants"])?;
        let grant = manager
            .as_array()
            .context("missing grants")?
            .iter()
            .find(|g| {
                g["scope"] == head["root"]
                    && g["user"] == self.receipts[0]["actor"]["user"]
                    && g["rights"] == serde_json::json!(["manage"])
                    && g["revoked"] == false
            })
            .context("missing active management grant")?;
        for prior in &self.receipts {
            let id = prior["request_id"].as_str().context("missing request id")?;
            let actual = reader.json(&["workspace", "receipt", id])?;
            preserved(prior, &actual, &grant["id"])?;
        }
        let key = reader.json(&["done", "Alpha", "--json"])?;
        let next = &self.receipts[1]["created"][0];
        ensure!(
            key["completed"] == self.receipts[0]["created"]
                && key["unlocked"] == self.receipts[1]["created"]
                && key["cursor"]["epoch"] == head["epoch"]
                && key["cursor"]["seq"]
                    == head["seq"].as_u64().context("missing new sequence")? + 1,
            "completion must unlock exactly the original dependent"
        );
        reader.verify(&key, next, 0)?;
        let backup = reader.home.join("current-backup");
        let saved = reader.json(&["backup", text(&backup)?])?;
        ensure!(reader.json(&["backup", "--verify", text(&backup)?])? == saved);
        let copy = reader.home.join("restored");
        let report = reader.json(&["restore", text(&backup)?, text(&copy)?])?;
        cutover(&key["cursor"], &report["head"])?;
        ensure!(reader.json(&["--vault", text(&copy)?, "workspace", "head"])? == report["head"]);
        Ok(())
    }
}

fn exercise(dir: &Path, writer: &Cli<'_>, candidate: &Path, segments: bool) -> Result<()> {
    let original = History::seed(writer, segments)?;
    let source = WorkspacePaths::from_home(writer.home.into()).vault_root();
    let backup = dir.join("historical-backup");
    // 0.3 has no single-root SQLite backup; its complete directory includes the WAL.
    // Released Windows writers through 0.10.1 could only transfer a full
    // offline root. The new reader must still back up and restore it.
    let has_backup = !cfg!(windows) && source.join(".mcb/confirmed").is_file();
    if has_backup {
        let report = writer.json(&["backup", text(&backup)?])?;
        ensure!(report["cursor"] == original.snapshot["cursor"]);
    }
    let frozen = contents(&source)?;
    let frozen_backup = has_backup.then(|| contents(&backup)).transpose()?;
    for (mode, input) in [("upgrade", &source), ("restore", &backup)] {
        if !has_backup && mode == "restore" {
            println!("historical writer has no SQLite backup command");
            continue;
        }
        let home = dir.join(mode);
        let target = WorkspacePaths::from_home(home.clone()).vault_root();
        create_home(&home)?;
        create_home(target.parent().context("missing workspace parent")?)?;
        let reader = Cli {
            home: &home,
            bin: candidate.to_owned(),
        };
        let args = [mode, text(input)?, text(&target)?];
        let report = reader.json(&args)?;
        let old = if mode == "upgrade" {
            &report["source"]
        } else {
            &report["snapshot"]["cursor"]
        };
        ensure!(*old == original.snapshot["cursor"]);
        let at_cutover = contents(&target)?;
        let duplicate = command(&home, candidate).args(args).output()?;
        ensure!(
            !duplicate.status.success() && contents(&target)? == at_cutover,
            "a retry replaced the installed workspace"
        );
        original
            .check(&reader, &report["head"])
            .with_context(|| format!("after {mode}"))?;
        ensure!(contents(&source)? == frozen, "source bytes changed");
        if let Some(ref expected) = frozen_backup {
            ensure!(&contents(&backup)? == expected, "backup bytes changed");
        }
        println!(
            "{mode}: checked {} receipts, dependent, retry and new backup",
            original.receipts.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_old_non_project_marker_is_normalized() {
        let old =
            json!([{"project":false,"id":"root"},{"project":{"description":"P"}},{"id":"missing"}]);
        let expected =
            json!([{"project":null,"id":"root"},{"project":{"description":"P"}},{"id":"missing"}]);
        assert_eq!(expected_scopes(&old).unwrap(), expected);
        assert_eq!(expected_scopes(&expected).unwrap(), expected);
        assert!(expected_scopes(&Value::Null).is_err());
    }

    #[test]
    fn a_different_epoch_is_required_even_if_object_counts_match() {
        let cursor = json!({"root":"r","epoch":"e","seq":2,"digest":"before"});
        let mut new = json!({"root":"r","epoch":"next","seq":3,"digest":"after"});
        assert!(cutover(&cursor, &new).is_ok());
        for (field, value) in [
            ("root", json!("other")),
            ("epoch", json!("e")),
            ("digest", json!("before")),
            ("seq", json!(4)),
            ("seq", Value::Null),
        ] {
            let mut broken = new.clone();
            broken[field] = value;
            assert!(cutover(&cursor, &broken).is_err(), "accepted {field}");
        }
        new["epoch"] = Value::Null;
        assert!(cutover(&cursor, &new).is_err());
    }

    #[test]
    fn a_receipt_cannot_lose_undo_evidence_or_change_grant() {
        let old = json!({"commit":"c","actor":{"user":"u","grant":"g"},
            "cursor":{"digest":"one"},"effect":{"previous":{"segments":[1,2]}}});
        let mut actual = old.clone();
        actual["cursor"]["digest"] = json!("two");
        assert!(preserved(&old, &actual, &json!("g")).is_ok());
        let mut changed = actual.clone();
        changed["actor"]["grant"] = json!("other");
        assert!(preserved(&old, &changed, &json!("other")).is_err());
        actual["effect"] = Value::Null;
        assert!(preserved(&old, &actual, &json!("g")).is_err());
    }
}
