//! A durable, forward-only decision. Only cooperating readers share the lock.
//! External programs can see intermediate names during publication.
use super::*;
use mcbtodo_storage_sqlite::completion_journal::{CompletionBase, CompletionFact};
use tempfile::TempPath;

use crate::persistence::PLAN_FILE as PENDING;

#[cfg(all(test, unix))]
mod tests;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day: Option<Id>,
    vault_id: Option<String>,
    #[serde(default)]
    completions: Vec<CompletionFact>,
    event_base: Option<CompletionBase>,
    entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: Id,
    path: PathBuf,
    before: String,
    // Read-only inputs have no replacement.
    replacement: Option<Replacement>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    after: String,
    patch: Patch,
    staged: String,
}

pub(crate) fn require_settled(root: &Path) -> Result<()> {
    ensure!(
        !pending(root)?,
        "unfinished Vault publication, run vault recover-plan"
    );
    Ok(())
}

fn pending(root: &Path) -> Result<bool> {
    match fs::symlink_metadata(root.join(PENDING)) {
        Ok(meta) => {
            ensure!(meta.is_file(), "invalid plan journal");
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn sync(path: &Path) -> Result<()> {
    sync_directory(open_directory(path)?).with_context(|| format!("syncing {}", path.display()))
}

fn finish(root: &Path, journal: &str) -> Result<()> {
    let path = root.join(PENDING);
    ensure!(
        pending(root)? && fs::read(&path)? == journal.as_bytes(),
        "plan journal changed during publication"
    );
    fs::remove_file(path)?;
    sync(root)
}

fn prepare_file(doc: &PersistedDocument) -> Result<TempPath> {
    let path = &doc.path;
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_file(), "expected file at {}", path.display());
    let dir = path.parent().unwrap();
    check_directory(dir)?;
    let file = tempfile::Builder::new()
        .prefix(".mcbtodo-plan-")
        .tempfile_in(dir)?;
    Ok(write_stage(file, doc.revision.source_bytes(), Some(meta.permissions()))?.into_temp_path())
}

fn check_stage_type(meta: &fs::Metadata) -> Result<()> {
    ensure!(meta.is_file(), "invalid plan stage");
    #[cfg(unix)]
    ensure!(
        std::os::unix::fs::MetadataExt::nlink(meta) == 1,
        "aliased plan stage"
    );
    Ok(())
}

fn verify_stage(path: &Path, doc: &PersistedDocument) -> Result<()> {
    check_stage_type(&fs::symlink_metadata(path)?)?;
    ensure!(
        fs::read(path)? == doc.revision.source_bytes().as_bytes(),
        "staged document changed for {}",
        doc.id
    );
    Ok(())
}

pub(in crate::persistence) const SLOW_SYNC_NS: u64 = 250_000;

// The previous directory sync predicts when even a two-file batch should
// overlap staging. A cold or fast session still samples its first file.
fn prepare(
    mut docs: &[&PersistedDocument],
    slow: bool,
    stats: &mut PlanTimings,
) -> Result<BTreeMap<Id, TempPath>> {
    let mut staged = BTreeMap::new();
    let Some((first, rest)) = docs.split_first() else {
        return Ok(staged);
    };
    stats.parallelism = 1;
    if !slow || rest.is_empty() {
        let start = Instant::now();
        staged.insert(first.id, prepare_file(first)?);
        docs = rest;
        if docs.len() < 2 || ns(start) < SLOW_SYNC_NS {
            for doc in docs {
                staged.insert(doc.id, prepare_file(doc)?);
            }
            return Ok(staged);
        }
    }

    // Include the owner in the limit. Join before checking or writing intent.
    // Slow Btrfs syncs overlap well up to 32 writers in the 64-unit
    // workload. Keep the cold probe and the serial path for cheap storage.
    let mut chunks = docs.chunks(docs.len().div_ceil(32));
    stats.parallelism = chunks.len();
    let local = chunks.next().unwrap();
    std::thread::scope(|scope| -> Result<()> {
        let mut workers = vec![];
        for chunk in chunks {
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
                chunk
                    .iter()
                    .map(|doc| Ok((doc.id, prepare_file(doc)?)))
                    .collect::<Result<Vec<_>>>()
            });
            match worker {
                Ok(handle) => workers.push(handle),
                Err(_) => {
                    // Thread capacity is optional. Publication has not begun.
                    stats.parallelism -= 1;
                    for doc in chunk {
                        staged.insert(doc.id, prepare_file(doc)?);
                    }
                }
            }
        }
        for doc in local {
            staged.insert(doc.id, prepare_file(doc)?);
        }
        for worker in workers {
            staged.extend(
                worker
                    .join()
                    .map_err(|_| anyhow!("plan staging thread failed"))??,
            );
        }
        Ok(())
    })?;
    Ok(staged)
}

fn decision(
    root: &Path,
    vault: &Vault,
    guards: &BTreeSet<Id>,
    changes: &BTreeMap<Id, Candidate>,
    staged: &BTreeMap<Id, TempPath>,
    completion: (&[CompletionFact], Option<CompletionBase>),
    day: Option<Id>,
) -> Result<String> {
    let entries = guards
        .iter()
        .map(|&id| Entry {
            id,
            path: vault.source(id).unwrap().strip_prefix(root).unwrap().into(),
            before: vault.revisions[&id].digest(),
            replacement: changes.get(&id).map(|c| Replacement {
                after: c.doc.revision.digest(),
                patch: c.patch.clone(),
                staged: staged[&id]
                    .file_name()
                    .unwrap()
                    .to_str()
                    .expect("ASCII temp name")
                    .into(),
            }),
        })
        .collect();
    let intent = Intent {
        day,
        vault_id: crate::projection::read_optional_vault_id(root)?,
        entries,
        completions: completion.0.to_vec(),
        event_base: completion.1,
    };
    let json = serde_json::to_string(&intent)?;
    Ok(format!(
        "{}\n{json}",
        hex::encode(Sha256::digest(json.as_bytes()))
    ))
}

pub(super) fn publish(
    lock: &LockedRoot,
    vault: &Vault,
    guards: &BTreeSet<Id>,
    changes: &BTreeMap<Id, Candidate>,
    completions: &[CompletionFact],
    day: Option<&day::Commit>,
    stats: &mut PlanTimings,
) -> Result<(), WriteError> {
    let root = &lock.root;
    let multi = changes.len() > 1 || !completions.is_empty() || day.is_some();
    if multi && !cfg!(unix) {
        return Err(WriteError::Storage(anyhow!(
            "multiple plan files require directory sync"
        )));
    }
    let t = Instant::now();
    let docs: Vec<_> = if completions.is_empty() {
        changes.values().map(|c| &c.doc).collect()
    } else {
        completions
            .iter()
            .map(|fact| &changes[&fact.event.work_unit_id].doc)
            .collect()
    };
    let directories: BTreeSet<_> = docs.iter().map(|doc| doc.path.parent().unwrap()).collect();
    stats.directories = directories.len();
    let slow = multi && lock.session.as_ref().is_some_and(|s| s.slow_sync(root));
    let mut staged = prepare(&docs, slow, stats).map_err(WriteError::Storage)?;
    stats.stage_ns = ns(t);
    #[cfg(all(test, unix))]
    tests::interrupt("staged");
    // Reject stale read-only references and pre-existing conflicts before
    // deciding to roll forward. A single target needs only its final guard.
    let t = Instant::now();
    for &id in guards {
        if multi || !changes.contains_key(&id) {
            check_on_disk(vault.source(id).unwrap(), id, &vault.revisions[&id])?;
            stats.guard_reads += 1;
        }
    }
    stats.guard_ns = ns(t);
    // Create the database before the durable decision. Even an empty
    // database must survive the root sync which also publishes the decision.
    let opened;
    let events = if completions.is_empty() {
        None
    } else if let Some(db) = &lock.completions {
        Some(db)
    } else {
        let t = Instant::now();
        opened = CompletionJournal::open(root, true).map_err(WriteError::Storage)?;
        stats.events_ns += ns(t);
        opened.as_ref()
    };
    let t = Instant::now();
    let events = events
        .map(|db| db.batch_base().map(|base| (db, base)))
        .transpose()
        .map_err(WriteError::Storage)?;
    if events.is_some() {
        stats.events_ns += ns(t);
    }
    let journal = if multi {
        let t = Instant::now();
        let contents = decision(
            root,
            vault,
            guards,
            changes,
            &staged,
            (completions, events.map(|(_, base)| base)),
            day.map(|c| c.id()),
        )
        .map_err(WriteError::Storage)?;
        if let Some(commit) = day {
            commit
                .prepare(&contents, changes)
                .map_err(WriteError::Storage)?;
        }
        let file = stage(root, &contents, None).map_err(WriteError::Storage)?;
        file.persist_noclobber(root.join(PENDING))
            .map_err(|e| storage(e.error, "publishing plan in", root))?;
        sync(root).map_err(WriteError::BatchUncertain)?;
        stats.intent_ns = ns(t);
        #[cfg(all(test, unix))]
        tests::interrupt("decided");
        Some(contents)
    } else {
        None
    };
    for doc in docs {
        let t = Instant::now();
        verify_stage(&staged[&doc.id], doc)
            .map_err(|e| uncertain(multi, WriteError::Storage(e)))?;
        stats.staged_reads += 1;
        check_on_disk(&doc.path, doc.id, &vault.revisions[&doc.id])
            .map_err(|e| uncertain(multi, e))?;
        stats.guard_reads += 1;
        stats.guard_ns += ns(t);
        let t = Instant::now();
        staged
            .remove(&doc.id)
            .unwrap()
            .persist(&doc.path)
            .map_err(|e| uncertain(multi, storage(e.error, "replacing", &doc.path)))?;
        stats.replace_ns += ns(t);
        #[cfg(all(test, unix))]
        tests::interrupt("replaced");
    }
    let t = Instant::now();
    for dir in directories {
        if let Err(error) = sync(dir) {
            if multi {
                return Err(WriteError::BatchUncertain(error));
            }
            return Err(WriteError::PublishedButNotSynced {
                document: changes.first_key_value().unwrap().1.doc.clone(),
                source: io::Error::other(error),
            });
        }
    }
    stats.sync_ns = ns(t);
    if let Some(contents) = journal {
        #[cfg(all(test, unix))]
        tests::interrupt("synced");
        let t = Instant::now();
        if events.is_some() || day.is_some() {
            // Editors need not take our lock. A third image keeps the
            // decision pending instead of manufacturing completion events.
            for &id in guards {
                let expected = changes
                    .get(&id)
                    .map_or(&vault.revisions[&id], |c| &c.doc.revision);
                check_on_disk(vault.source(id).unwrap(), id, expected)
                    .map_err(|e| WriteError::BatchUncertain(e.into()))?;
                stats.guard_reads += 1;
            }
            stats.guard_ns += ns(t);
        }
        if let Some((db, base)) = events {
            let t = Instant::now();
            db.append_batch(base, completions)
                .map_err(WriteError::BatchUncertain)?;
            stats.events_ns += ns(t);
            stats.events = completions.len();
            #[cfg(all(test, unix))]
            tests::interrupt("events");
        }
        let t = Instant::now();
        if let Some(commit) = day {
            commit.finish().map_err(WriteError::BatchUncertain)?;
            #[cfg(all(test, unix))]
            tests::interrupt("recorded");
        }
        finish(root, &contents).map_err(WriteError::BatchUncertain)?;
        if let Some(commit) = day {
            commit.cleanup();
        }
        stats.finish_ns = ns(t);
    }
    if !changes.is_empty()
        && let Some(session) = &lock.session
    {
        session.record_sync(root, stats.sync_ns >= SLOW_SYNC_NS);
    }
    Ok(())
}

fn uncertain(multi: bool, error: WriteError) -> WriteError {
    if multi {
        WriteError::BatchUncertain(error.into())
    } else {
        error
    }
}

#[derive(Default, Serialize)]
struct RecoveryTimings {
    decision_ns: u64,
    inventory_ns: u64,
    reconcile_ns: u64,
    validation_ns: u64,
    replace_ns: u64,
    finish_ns: u64,
    remaining: usize,
    reused: usize,
}

impl VaultStore {
    /// Complete a durable decision under the writer lock. A partial graph
    /// may be cyclic. Validate its final image before changing any file.
    pub fn recover_plan(&self) -> Result<bool> {
        self.recover_plan_with(&mut RecoveryTimings::default())
    }

    /// Only auto-resume a publication whose exact journal is bound to a private decision.
    pub fn recover_day_plan(&self) -> Result<bool> {
        if !pending(&self.root)? {
            return Ok(false);
        }
        self.resume(&mut RecoveryTimings::default(), true)
    }
    fn recover_plan_with(&self, stats: &mut RecoveryTimings) -> Result<bool> {
        self.resume(stats, false)
    }

    fn resume(&self, stats: &mut RecoveryTimings, day_only: bool) -> Result<bool> {
        let start = Instant::now();
        let root = self.root.canonicalize()?;
        let _lock = lock(&root)?;
        if !pending(&root)? {
            return Ok(false);
        }
        ensure!(cfg!(unix), "multiple plan files require directory sync");
        let journal = fs::read_to_string(root.join(PENDING))?;
        let (hash, json) = journal.split_once('\n').context("missing plan checksum")?;
        ensure!(
            hash == hex::encode(Sha256::digest(json.as_bytes())),
            "plan journal checksum mismatch"
        );
        let intent: Intent = serde_json::from_str(json)?;
        if day_only && intent.day.is_none() {
            return Ok(false);
        }
        let day = intent
            .day
            .map(|id| day::Commit::recover(self.session.as_ref(), &root, id, &journal))
            .transpose()?;
        ensure!(
            day.is_none() || intent.completions.is_empty(),
            "unexpected completion in day plan"
        );
        let count = intent
            .entries
            .iter()
            .filter(|e| e.replacement.is_some())
            .count();
        let facts = intent.completions;
        let mut order = BTreeMap::new();
        ensure!(
            facts.is_empty() == intent.event_base.is_none()
                && facts.len() <= mcbtodo_domain::MAX_DONE_TARGETS,
            "invalid completion decision"
        );
        let mut event_ids = BTreeSet::new();
        for (i, fact) in facts.iter().enumerate() {
            ensure!(event_ids.insert(fact.event.event_id), "duplicate event id");
            ensure!(
                order.insert(fact.event.work_unit_id, i).is_none(),
                "duplicate completion"
            );
        }
        ensure!(
            if facts.is_empty() {
                count >= if day.is_some() { 1 } else { 2 }
            } else {
                count == facts.len()
            },
            "incomplete plan"
        );
        stats.decision_ns = ns(start);
        let start = Instant::now();
        let mut input = crate::coverage::scan_local(&root, &mut Default::default())?;
        stats.inventory_ns = ns(start);
        let start = Instant::now();
        ensure!(
            input.vault_id == intent.vault_id,
            "plan belongs to another Vault"
        );
        let mut checks = BTreeMap::new();
        let mut prepared = BTreeMap::new();
        let mut directories = BTreeSet::new();
        let mut stages = BTreeMap::new();
        for entry in intent.entries {
            let id = entry.id;
            ensure!(
                entry
                    .path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                "invalid plan path"
            );
            let path = root.join(entry.path);
            let (kind, current) = input
                .files
                .get_mut(&path)
                .context("missing inventoried plan target")?;
            ensure!(
                checks.insert(id, (path.clone(), current.clone())).is_none(),
                "duplicate plan target {id}"
            );
            let observed = current.digest();
            if let Some(change) = entry.replacement {
                ensure!(
                    matches!(
                        kind,
                        crate::Kind::Project | crate::Kind::Task | crate::Kind::Unit
                    ) && !change.patch.empty(),
                    "invalid plan target"
                );
                ensure!(
                    change.patch.day == day.is_some(),
                    "missing private day decision"
                );
                ensure!(
                    change.patch.complete != facts.is_empty(),
                    "inconsistent completion plan"
                );
                if let Some(i) = order.get(&id) {
                    let fact = &facts[*i];
                    ensure!(
                        change.patch.complete
                            && entry.before == fact.before
                            && change.after == fact.after
                            && fact.before != fact.after,
                        "inconsistent event revisions"
                    );
                } else {
                    ensure!(!change.patch.complete, "missing completion fact");
                }
                directories.insert(path.parent().unwrap().to_owned());
                if observed != change.after {
                    ensure!(
                        observed == entry.before,
                        "plan recovery conflict for {id} at {}",
                        path.display()
                    );
                    let (source, parsed) = if let Some((_, images)) = &day {
                        let text = images.get(&id).context("missing day plan image")?;
                        (text.clone(), document::parse(text)?)
                    } else {
                        change.patch.render(
                            current.source_bytes(),
                            order.get(&id).map(|i| facts[*i].event.previous_status),
                        )?
                    };
                    *current = Revision::from_source(source);
                    ensure!(
                        current.digest() == change.after,
                        "cannot reproduce plan for {id}"
                    );
                    prepared.insert(path.clone(), parsed);
                }
                ensure!(
                    change.staged.starts_with(".mcbtodo-plan-")
                        && change
                            .staged
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                        && !change.staged.ends_with(".md"),
                    "invalid staging name"
                );
                let temporary = path.with_file_name(change.staged);
                match fs::symlink_metadata(&temporary) {
                    Ok(meta) => {
                        check_stage_type(&meta)?;
                        ensure!(
                            meta.permissions() == fs::symlink_metadata(&path)?.permissions()
                                && fs::read(&temporary)? == current.source_bytes().as_bytes(),
                            "unexpected staging file"
                        );
                        stages.insert(id, temporary);
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            } else {
                ensure!(observed == entry.before, "plan input changed for {id}");
            }
        }
        let mut remaining: Vec<_> = checks
            .iter()
            .filter(|(_, (path, _))| prepared.contains_key(path))
            .map(|(&id, _)| id)
            .collect();
        if !facts.is_empty() {
            remaining.sort_by_key(|id| order[id]);
        }
        stats.remaining = remaining.len();
        stats.reconcile_ns = ns(start);
        let start = Instant::now();
        let final_view = input.parse_with_changes(
            self.timezone,
            None,
            &mut Default::default(),
            &mut Vec::new(),
            prepared,
        )?;
        for (&id, (path, rev)) in &checks {
            ensure!(
                final_view.source(id) == Some(path.as_path()),
                "plan identity mismatch for {id}"
            );
            check_on_disk(path, id, rev)?;
        }
        for (i, fact) in facts.iter().enumerate() {
            let event = &fact.event;
            let unit = &final_view
                .work_unit(event.work_unit_id)
                .context("missing completed unit")?
                .data;
            ensure!(
                unit.status == WorkUnitStatus::Completed
                    && !matches!(
                        event.previous_status,
                        WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
                    )
                    && unit.project_id == event.project_id
                    && unit.parent_task_id == event.parent_task_id
                    && unit.evidence == event.evidence,
                "completion event does not match final document"
            );
            for dep in &unit.depends_on {
                ensure!(
                    checks.contains_key(dep)
                        && order.get(dep).is_none_or(|&prior| prior < i)
                        && final_view.units[dep].data.status == WorkUnitStatus::Completed,
                    "unverified prerequisite {dep}"
                );
            }
        }
        let db = if facts.is_empty() {
            None
        } else {
            let db = CompletionJournal::open_for_recovery(&root)?;
            let base = intent.event_base.context("missing event baseline")?;
            db.batch_present(base, &facts)?;
            Some((db, base))
        };
        stats.validation_ns = ns(start);
        let start = Instant::now();
        // The previous process may have stopped before the journal's parent
        // was synced. Make the decision durable before resuming publication.
        sync(&root)?;
        for id in remaining {
            let (path, rev) = &checks[&id];
            let doc = PersistedDocument {
                id,
                path: path.clone(),
                revision: final_view.revisions[&id].clone(),
            };
            // The decision was made only after syncing each candidate. A
            // missing directory entry is recoverable from the recorded patch.
            if let Some(staged) = stages.remove(&id) {
                verify_stage(&staged, &doc)?;
                check_on_disk(path, id, rev)?;
                fs::rename(staged, path)?;
                stats.reused += 1;
            } else {
                let staged = prepare_file(&doc)?;
                verify_stage(&staged, &doc)?;
                check_on_disk(path, id, rev)?;
                staged.persist(path)?;
            }
            #[cfg(all(test, unix))]
            tests::interrupt("recovering");
        }
        stats.replace_ns = ns(start);
        let start = Instant::now();
        for (id, temp) in stages {
            let doc = PersistedDocument {
                id,
                path: checks[&id].0.clone(),
                revision: final_view.revisions[&id].clone(),
            };
            verify_stage(&temp, &doc)?;
            fs::remove_file(temp)?;
        }
        for dir in directories {
            sync(&dir)?;
        }
        if let Some((db, base)) = db {
            for (&id, (path, _)) in &checks {
                check_on_disk(path, id, &final_view.revisions[&id])?;
            }
            db.append_batch(base, &facts)?;
            #[cfg(all(test, unix))]
            tests::interrupt("recovered-events");
        }
        if let Some((commit, _)) = &day {
            for (&id, (path, _)) in &checks {
                check_on_disk(path, id, &final_view.revisions[&id])?;
            }
            commit.finish()?;
        }
        finish(&root, &journal)?;
        if let Some((commit, _)) = day {
            commit.cleanup();
        }
        stats.finish_ns = ns(start);
        Ok(true)
    }
}
