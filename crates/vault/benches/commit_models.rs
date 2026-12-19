//! Storage experiment, not a Vault implementation. Each isolated trial starts
//! at the same durable checkpoint and advances exactly one version. No user
//! path input. Child exits bypass destructors, not the kernel's page cache.
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, exit},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, WorkUnitCompleted, WorkUnitStatus};
use mcbtodo_storage_sqlite::completion_journal::{
    CompletionBase, CompletionFact, CompletionJournal,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

#[path = "commit_models/storage.rs"]
mod storage;
use storage::Store;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Model {
    Markdown,
    Shared,
    Workspace,
    Append,
    Typed,
}
use Model::*;
const MODELS: [Model; 5] = [Markdown, Shared, Workspace, Append, Typed];
impl Model {
    fn transient(self) -> bool {
        matches!(self, Markdown | Shared)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Change {
    fact: CompletionFact,
    markdown: String,
}
impl Change {
    fn path(&self, root: &Path) -> PathBuf {
        root.join("units")
            .join(format!("{}.md", self.fact.event.work_unit_id))
    }
    fn before(&self) -> String {
        self.markdown
            .replacen("status: completed", "status: todo", 1)
    }
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Frame {
    workspace: Id,
    version: i64,
    tx: Id,
    changes: Vec<Change>,
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

// Same completion payload and event identities across all five representations.
fn fixture(n: usize) -> Frame {
    let project_id = Id::from_u128(100_000);
    let parent_task_id = Id::from_u128(100_001);
    let changes = (1..=n as u128).map(|i| {
        let work_unit_id = Id::from_u128(i);
        let source = format!("---\nschema: mcbtodo.work-unit/v1\nid: {work_unit_id}\nproject_id: {project_id}\nparent_task_id: {parent_task_id}\nstatus: todo\ndepends_on: []\n---\n# Unit {i}\n");
        let markdown = source.replace("status: todo", "status: completed");
        let event = WorkUnitCompleted {
            event_id: Id::from_u128(200_000 + i), work_unit_id, project_id,
            parent_task_id, occurred_at: chrono::DateTime::from_timestamp(1797652800, 0).unwrap(),
            previous_status: WorkUnitStatus::Todo, evidence: Vec::new(),
        };
        Change { fact: CompletionFact {
            event, before: digest(&source), after: digest(&markdown),
            origin: Some(Id::from_u128(300_000)),
        }, markdown }
    }).collect();
    Frame {
        workspace: Id::from_u128(400_000),
        version: 1,
        tx: Id::from_u128(500_000),
        changes,
    }
}

#[derive(Debug, Default, Serialize)]
struct Times {
    setup_guard_ns: u64,
    stage_write_ns: u64,
    stage_sync_ns: u64,
    decision_ns: u64,
    decided_at_ns: u64,
    validate_ns: u64,
    replace_ns: u64,
    directory_ns: u64,
    events_ns: u64,
    finish_ns: u64,
    total_ns: u64,
    authority_bytes: u64,
}

fn ns(t: Instant) -> u64 {
    t.elapsed().as_nanos() as u64
}
fn cut(stop: &str, phase: &str) {
    if stop == phase {
        exit(73)
    }
}
fn sync_dir(path: &Path) -> Result<()> {
    Ok(File::open(path)?.sync_all()?)
}
fn create(path: &Path, contents: &[u8]) -> Result<File> {
    let mut file = File::create_new(path)?;
    file.write_all(contents)?;
    Ok(file)
}

fn stage(root: &Path, rows: &[Change], model: Model, times: &mut Times, stop: &str) -> Result<()> {
    let t = Instant::now();
    let files = rows
        .iter()
        .map(|row| {
            create(
                &row.path(root).with_extension("new"),
                row.markdown.as_bytes(),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    times.stage_write_ns = ns(t);
    cut(stop, "staged");
    let t = Instant::now();
    if model == Markdown || rows.len() == 1 {
        for file in &files {
            file.sync_all()?;
        }
    } else {
        std::thread::scope(|s| {
            files
                .iter()
                .map(|file| s.spawn(|| file.sync_all()))
                .collect::<Vec<_>>()
                .into_iter()
                .try_for_each(|job| job.join().unwrap())
        })?;
    }
    times.stage_sync_ns = ns(t);
    cut(stop, "files-synced");
    Ok(())
}

fn project(
    store: &Store,
    frame: &Frame,
    times: &mut Times,
    stop: &str,
    recovery: bool,
) -> Result<()> {
    let root = &store.root;
    let t = Instant::now();
    // Check the complete target set before touching any path in recovery.
    let old = frame
        .changes
        .iter()
        .map(|row| {
            let rev = digest(fs::read(row.path(root))?);
            ensure!(
                rev == row.fact.before || rev == row.fact.after,
                "external conflict"
            );
            Ok(rev == row.fact.before)
        })
        .collect::<Result<Vec<_>>>()?;
    times.validate_ns += ns(t);
    for (row, pending) in frame.changes.iter().zip(old) {
        if !pending {
            continue;
        }
        let path = row.path(root);
        let tmp = path.with_extension("new");
        let t = Instant::now();
        if recovery && !tmp.try_exists()? {
            create(&tmp, row.markdown.as_bytes())?;
        }
        ensure!(
            fs::read(&tmp)? == row.markdown.as_bytes(),
            "bad staging bytes"
        );
        if recovery {
            File::open(&tmp)?.sync_all()?;
        }
        ensure!(
            digest(fs::read(&path)?) == row.fact.before,
            "external conflict"
        );
        times.validate_ns += ns(t);
        let t = Instant::now();
        fs::rename(tmp, &path)?;
        times.replace_ns += ns(t);
        cut(stop, "replaced");
        if store.model == Markdown {
            let t = Instant::now();
            sync_dir(path.parent().unwrap())?;
            times.directory_ns += ns(t);
        }
    }
    // Also synchronize a completely renamed set on retry.
    if store.model != Markdown || recovery {
        let t = Instant::now();
        sync_dir(&root.join("units"))?;
        times.directory_ns += ns(t);
    }
    cut(stop, "directory");
    let t = Instant::now();
    for row in &frame.changes {
        ensure!(
            digest(fs::read(row.path(root))?) == row.fact.after,
            "external conflict"
        );
    }
    times.validate_ns += ns(t);
    store.finish(frame, times, stop)
}

fn publish(store: &Store, frame: &Frame, open: bool, stop: &str) -> Result<Times> {
    let start = Instant::now();
    let mut times = Times::default();
    if open {
        for row in &frame.changes {
            ensure!(
                digest(fs::read(row.path(&store.root))?) == row.fact.before,
                "external conflict"
            );
        }
        times.setup_guard_ns = ns(start);
    }
    if store.model.transient() {
        stage(&store.root, &frame.changes, store.model, &mut times, stop)?;
    }
    let t = Instant::now();
    store.decide(frame, stop)?;
    times.decision_ns = ns(t);
    times.decided_at_ns = ns(start);
    cut(stop, "decided");
    if !store.model.transient() {
        stage(&store.root, &frame.changes, store.model, &mut times, stop)?;
    }
    project(store, frame, &mut times, stop, false)?;
    times.total_ns = ns(start);
    times.authority_bytes = store.authority_bytes()?;
    Ok(times)
}

fn interrupt(root: &Path, model: Model, phase: &str, open: bool, replay: bool) -> Result<()> {
    let mut cmd = Command::new(env::current_exe()?);
    let status = cmd
        .current_dir(root)
        .arg("interrupt")
        .arg(serde_json::to_string(&model)?)
        .arg(phase)
        .arg(open.to_string())
        .arg(replay.to_string())
        .arg(fs::read_to_string(root.join("experiment"))?)
        .status()?;
    ensure!(status.code() == Some(73), "did not reach {phase}: {status}");
    Ok(())
}

fn trial(model: Model, open: bool, n: usize, phase: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let frame = fixture(n);
    fs::write(root.join("experiment"), Id::new_v4().to_string())?;
    let store = Store::init(root, model, &frame)?;
    let initial = store.authority_bytes()?;
    let mut committed = true;
    let mut times = None;
    let fault = matches!(phase, "conflict" | "retry" | "gap" | "damage");
    if phase == "clean" {
        times = Some(publish(&store, &frame, open, "")?);
        drop(store);
    } else if phase == "before" {
        fs::write(frame.changes[0].path(root), "edited")?;
        let err = publish(&store, &frame, open, "").unwrap_err();
        ensure!(err.to_string() == "external conflict");
        ensure!(fs::read(frame.changes[0].path(root))? == b"edited");
        if open {
            store.verify_absent()?;
        }
        drop(store);
    } else {
        // No parent connection may checkpoint a WAL left by a killed writer.
        drop(store);
        interrupt(
            root,
            model,
            if fault { "decided" } else { phase },
            open,
            false,
        )?;
        committed = phase != "partial"
            && !(model.transient() && matches!(phase, "staged" | "files-synced"));
        match phase {
            "conflict" => fs::write(frame.changes[n - 1].path(root), "edited")?,
            "retry" => interrupt(root, model, "replaced", open, true)?,
            "gap" | "damage" => Store::connect(root, model, false)?.corrupt(phase == "gap")?,
            _ => (),
        }
    }
    let t = Instant::now();
    let store = Store::connect(root, model, false)?;
    let reopen_ns = ns(t);
    let t = Instant::now();
    let result = store.recover("");
    let recover_ns = ns(t);
    let refused = matches!(phase, "conflict" | "gap" | "damage")
        || (phase == "partial" && model == Append)
        || (phase == "before" && !open);
    if refused {
        let error = result.unwrap_err().to_string();
        ensure!(store.recover("").unwrap_err().to_string() == error);
        match phase {
            "before" | "conflict" => {
                ensure!(error == "external conflict");
                for (i, row) in frame.changes.iter().enumerate() {
                    let contents = fs::read(row.path(root))?;
                    if i == if phase == "before" { 0 } else { n - 1 } {
                        ensure!(contents == b"edited");
                    } else {
                        ensure!(digest(contents) == row.fact.before);
                    }
                }
            }
            "gap" => ensure!(error == "version gap"),
            "damage" => ensure!(error == "damaged frame" || error == "typed data mismatch"),
            "partial" => ensure!(error == "torn or extra frame"),
            _ => unreachable!(),
        }
    } else if phase == "before" {
        ensure!(!result?);
        ensure!(fs::read(frame.changes[0].path(root))? == b"edited");
    } else {
        let expected = committed && !matches!(phase, "clean" | "ack");
        ensure!(result? == expected, "recovery decision changed at {phase}");
        ensure!(!store.recover("")?);
        store.verify(&frame, committed)?;
        // An editor can restore the old revision after a settled publication.
        // A retained commit alone must not imply that projection is pending.
        if committed {
            let row = &frame.changes[0];
            fs::write(row.path(root), row.before())?;
            ensure!(!store.recover("")?);
            ensure!(digest(fs::read(row.path(root))?) == row.fact.before);
            if !model.transient() {
                store.check_receipt(&frame)?;
            }
        }
    }
    let outcome = if refused {
        "preserved"
    } else if phase == "before" {
        "blocked"
    } else if committed {
        "completed"
    } else {
        "original"
    };
    println!(
        "{}",
        json!({
           "model":model,"open":open,"n":n,"phase":phase,"outcome":outcome,
           "initial_bytes":initial,"reopen_ns":reopen_ns,"recover_ns":recover_ns,"times":times,
        })
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).filter(|s| s != "--bench").collect();
    let Some(action) = args.first() else {
        return Ok(());
    };
    if action == "interrupt" {
        ensure!(args.len() == 6 && fs::read_to_string("experiment")? == args[5]);
        let store = Store::connect(Path::new("."), serde_json::from_str(&args[1])?, false)?;
        if args[4].parse()? {
            store.recover(&args[2])?;
        } else {
            publish(&store, &fixture(3), args[3].parse()?, &args[2])?;
        }
        anyhow::bail!("no interruption")
    }
    ensure!(matches!(action.as_str(), "measure" | "smoke" | "faults"));
    let rotation: usize = env::var("MCB_MODEL_ROTATION")
        .unwrap_or_default()
        .parse()
        .unwrap_or_default();
    let mut models = MODELS;
    models.rotate_left(rotation % 5);
    for n in [1, 8, 32] {
        if action == "faults" {
            break;
        }
        models.rotate_left(1);
        for open in [true, false] {
            for model in models {
                trial(model, open, n, "clean")?;
            }
        }
    }
    if action != "smoke" {
        for model in MODELS {
            for open in [true, false] {
                for phase in [
                    "partial",
                    "staged",
                    "files-synced",
                    "decided",
                    "replaced",
                    "directory",
                    "events",
                    "ack",
                    "retry",
                    "before",
                    "conflict",
                    "gap",
                    "damage",
                ] {
                    if phase == "events" && !model.transient() {
                        continue;
                    }
                    trial(model, open, 3, phase)
                        .with_context(|| format!("{model:?} open={open} {phase}"))?;
                }
            }
        }
    }
    Ok(())
}
