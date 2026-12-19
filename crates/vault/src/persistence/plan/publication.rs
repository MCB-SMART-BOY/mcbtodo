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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undo: bool,
    vault_id: Option<String>,
    #[serde(default)]
    completions: Vec<CompletionFact>,
    ledger: Option<Id>,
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

impl Intent {
    fn receipt(&self, hash: &str) -> CommitReceipt {
        let mut before = BTreeMap::new();
        let mut documents = BTreeMap::new();
        for entry in &self.entries {
            if let Some(change) = &entry.replacement {
                before.insert(entry.id, entry.before.clone());
                documents.insert(entry.id, change.after.clone());
            }
        }
        CommitReceipt {
            decision_id: hash.to_owned(),
            vault_id: self.vault_id.clone(),
            before,
            documents,
            events: self
                .completions
                .iter()
                .map(|fact| fact.event.event_id)
                .collect(),
        }
    }
}

pub(crate) fn require_settled(root: &Path) -> Result<()> {
    ensure!(
        !pending(root)?,
        "unfinished Vault publication, run vault recover-plan"
    );
    Ok(())
}

fn pending(root: &Path) -> Result<bool> {
    // Covers recovery's no-journal fast path and rechecks the format under
    // the lock for both ordinary writers and interrupted publications.
    crate::require_markdown(root)?;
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

fn finish(root: &Path, journal: &str) -> Result<u64> {
    let path = root.join(PENDING);
    ensure!(
        pending(root)? && fs::read(&path)? == journal.as_bytes(),
        "plan journal changed during publication"
    );
    fs::remove_file(path)?;
    #[cfg(all(test, unix))]
    tests::interrupt("retired");
    let t = Instant::now();
    sync(root)?;
    Ok(ns(t))
}

fn stage_document(doc: &PersistedDocument) -> Result<NamedTempFile> {
    let path = &doc.path;
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_file(), "expected file at {}", path.display());
    let dir = path.parent().unwrap();
    check_directory(dir)?;
    let file = tempfile::Builder::new()
        .prefix(".mcbtodo-plan-")
        .tempfile_in(dir)?;
    let file = write_stage(file, doc.revision.source_bytes(), Some(meta.permissions()))?;
    #[cfg(all(test, unix))]
    tests::interrupt("stage-written");
    Ok(file)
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

fn verify_stage(path: &Path, doc: &PersistedDocument) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    check_stage_type(&metadata)?;
    ensure!(
        fs::read(path)? == doc.revision.source_bytes().as_bytes(),
        "staged document changed for {}",
        doc.id
    );
    Ok(metadata)
}

pub(in crate::persistence) const SLOW_SYNC_NS: u64 = 250_000;

// Keep file descriptors and threads bounded even for very large plans.
// Joining a group is a barrier. A failed or unavailable worker cannot
// suppress a sync or let the caller advance to the next publication phase.
const WIDTH: usize = 32;

fn barrier<T: Sync>(
    items: &[T],
    parallel: bool,
    sync_one: impl Fn(&T) -> Result<()> + Sync,
) -> Result<Vec<u64>> {
    let run = |item: &T| -> Result<u64> {
        let t = Instant::now();
        sync_one(item)?;
        Ok(ns(t))
    };
    let mut elapsed = Vec::with_capacity(items.len());
    for chunk in items.chunks(WIDTH) {
        if !parallel || chunk.len() < 2 {
            for item in chunk {
                elapsed.push(run(item)?);
            }
            continue;
        }
        std::thread::scope(|scope| -> Result<()> {
            let mut workers = Vec::new();
            let offset = elapsed.len();
            elapsed.resize(offset + chunk.len(), 0);
            for (i, item) in chunk.iter().enumerate().skip(1) {
                match std::thread::Builder::new().spawn_scoped(scope, || run(item)) {
                    Ok(handle) => workers.push((offset + i, handle)),
                    Err(_) => elapsed[offset + i] = run(item)?,
                }
            }
            elapsed[offset] = run(&chunk[0])?;
            for (i, worker) in workers {
                elapsed[i] = worker.join().map_err(|_| anyhow!("sync worker failed"))??;
            }
            Ok(())
        })?;
    }
    Ok(elapsed)
}

fn sync_parents(dirs: &BTreeSet<impl AsRef<Path> + Sync>, parallel: bool) -> Result<()> {
    barrier(
        &dirs.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
        parallel,
        |dir| sync(dir),
    )?;
    Ok(())
}

fn flush(
    files: &mut Vec<File>,
    slow: bool,
    intent: Option<&File>,
    stats: &mut PlanTimings,
) -> Result<()> {
    let mut group = files.iter().collect::<Vec<_>>();
    group.extend(intent);
    if group.is_empty() {
        return Ok(());
    }
    let t = Instant::now();
    let mut times = barrier(&group, slow, |file| {
        file.sync_all().context("syncing staged publication")
    })?;
    stats.stage_ns += ns(t);
    if intent.is_some() {
        stats.intent_file_sync_ns = times.pop().unwrap();
        stats.intent_stage_ns = stats.intent_write_ns + stats.intent_file_sync_ns;
    }
    stats.stage_sync_sum_ns += times.iter().sum::<u64>();
    stats.stage_syncs += files.len();
    stats.parallelism = stats.parallelism.max(if slow { files.len() } else { 1 });
    stats.sync_groups += if slow {
        group.len().div_ceil(WIDTH)
    } else {
        group.len()
    };
    files.clear();
    Ok(())
}

pub(super) enum Operation<'a> {
    Plan,
    Day(&'a day::Commit),
    Complete {
        facts: &'a [CompletionFact],
        interactive: bool,
    },
}

fn decision(
    root: &Path,
    vault: &Vault,
    guards: &BTreeSet<Id>,
    changes: &BTreeMap<Id, Candidate>,
    staged: &BTreeMap<Id, TempPath>,
    operation: &Operation<'_>,
    base: Option<(Id, CompletionBase)>,
) -> Result<(String, CommitReceipt)> {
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
    let (day, completions, undo) = match operation {
        Operation::Plan => (None, vec![], false),
        Operation::Day(commit) => (Some(commit.id()), vec![], false),
        Operation::Complete { facts, interactive } => (None, facts.to_vec(), *interactive),
    };
    let intent = Intent {
        day,
        undo,
        vault_id: vault.vault_id.clone(),
        entries,
        completions,
        ledger: base.map(|(id, _)| id),
        event_base: base.map(|(_, base)| base),
    };
    let json = serde_json::to_string(&intent)?;
    let hash = hex::encode(Sha256::digest(json.as_bytes()));
    Ok((format!("{hash}\n{json}"), intent.receipt(&hash)))
}

pub(super) fn publish(
    lock: &LockedRoot,
    vault: &Vault,
    guards: &BTreeSet<Id>,
    changes: &BTreeMap<Id, Candidate>,
    operation: Operation<'_>,
    stats: &mut PlanTimings,
) -> Result<Option<CommitReceipt>, WriteError> {
    let root = &lock.root;
    let (day, completions): (_, &[CompletionFact]) = match operation {
        Operation::Plan => (None, &[]),
        Operation::Day(commit) => (Some(commit), &[]),
        Operation::Complete { facts, .. } => (None, facts),
    };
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
    let mut slow = multi && lock.session.as_ref().is_some_and(|s| s.slow_sync(root));
    let mut staged = BTreeMap::new();
    let mut files = Vec::with_capacity(docs.len().min(WIDTH));
    for (i, doc) in docs.iter().enumerate() {
        let write = Instant::now();
        let (file, path) = stage_document(doc)
            .map_err(WriteError::Storage)?
            .into_parts();
        staged.insert(doc.id, path);
        files.push(file);
        stats.staged_bytes += doc.revision.source_bytes().len();
        stats.stage_write_sum_ns += ns(write);
        // Bound open descriptors. On a cold device
        // measure one sync before spending threads on the remaining files.
        if files.len() == WIDTH || (multi && !slow && i == 0 && docs.len() > 1) {
            flush(&mut files, slow, None, stats).map_err(WriteError::Storage)?;
            slow |= stats.stage_sync_sum_ns >= SLOW_SYNC_NS;
        }
    }
    stats.stage_ns = ns(t);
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
        .map(|db| db.bind_batch().map(|base| (db, base)))
        .transpose()
        .map_err(WriteError::Storage)?;
    if events.is_some() {
        stats.events_ns += ns(t);
    }
    let mut receipt = None;
    let draft = if multi {
        let t = Instant::now();
        let (contents, proof) = decision(
            root,
            vault,
            guards,
            changes,
            &staged,
            &operation,
            events.map(|(_, base)| base),
        )
        .map_err(WriteError::Storage)?;
        stats.decision_id = Some(proof.decision_id.clone());
        receipt = Some(proof);
        stats.intent_encode_ns = ns(t);
        stats.intent_bytes = contents.len();
        if let Some(commit) = day {
            commit
                .prepare(&contents, changes)
                .map_err(WriteError::Storage)?;
        }
        let part = Instant::now();
        let file =
            NamedTempFile::new_in(root).map_err(|e| storage(e, "staging decision in", root))?;
        let file = write_stage(file, &contents, None).map_err(WriteError::Storage)?;
        stats.intent_write_ns = ns(part);
        stats.intent_ns = ns(t);
        Some((contents, file))
    } else {
        None
    };
    flush(
        &mut files,
        slow,
        draft.as_ref().map(|(_, file)| file.as_file()),
        stats,
    )
    .map_err(WriteError::Storage)?;
    #[cfg(all(test, unix))]
    tests::interrupt("staged");
    // Reject stale read-only references and pre-existing conflicts before
    // deciding to roll forward. A single target needs only its final guard.
    let t = Instant::now();
    let references: Vec<_> = guards
        .iter()
        .copied()
        .filter(|id| multi || !changes.contains_key(id))
        .collect();
    check_sources(vault, &references)?;
    stats.guard_reads += references.len();
    stats.guard_ns = ns(t);
    let journal = if let Some((contents, file)) = draft {
        #[cfg(all(test, unix))]
        tests::interrupt("intent-staged");
        let t = Instant::now();
        check_stage_type(
            &fs::symlink_metadata(file.path())
                .map_err(|e| storage(e, "reading decision in", root))?,
        )
        .map_err(WriteError::Storage)?;
        if fs::read(file.path()).map_err(|e| storage(e, "reading decision in", root))?
            != contents.as_bytes()
        {
            return Err(WriteError::Storage(anyhow!("staged decision changed")));
        }
        let proof = receipt.as_ref().expect("decision receipt");
        verify_vault(root, proof).map_err(WriteError::Storage)?;
        if let Some((_, (ledger, base))) = events {
            let current = current_ledger(root, ledger).map_err(WriteError::Storage)?;
            if current.batch_base().map_err(WriteError::Storage)? != base {
                return Err(WriteError::Storage(anyhow!(
                    "completion tail changed before decision"
                )));
            }
        }
        let part = Instant::now();
        file.persist_noclobber(root.join(PENDING))
            .map_err(|e| storage(e.error, "publishing plan in", root))?;
        stats.intent_replace_ns = ns(part);
        #[cfg(all(test, unix))]
        tests::interrupt("intent-renamed");
        let part = Instant::now();
        sync(root).map_err(WriteError::BatchUncertain)?;
        stats.intent_sync_ns = ns(part);
        stats.directory_syncs += 1;
        stats.intent_ns += ns(t);
        #[cfg(all(test, unix))]
        tests::interrupt("decided");
        // Keep the old undo valid until a durable decision. Until the first
        // replacement, recovery can still obtain the preimage from the target.
        if let Operation::Complete {
            interactive: true, ..
        } = operation
        {
            let t = Instant::now();
            let doc = docs[0];
            lock.session
                .as_ref()
                .expect("interactive session")
                .undo
                .save(root, doc.id, &vault.revisions[&doc.id], &doc.revision)
                .map_err(|e| WriteError::BatchUncertain(e.into()))?;
            stats.prepare_ns += ns(t);
            #[cfg(all(test, unix))]
            tests::interrupt("undo-saved");
        }
        Some(contents)
    } else {
        None
    };
    for doc in docs {
        let t = Instant::now();
        let metadata = verify_stage(&staged[&doc.id], doc)
            .map_err(|e| uncertain(multi, WriteError::Storage(e)))?;
        if let Some(session) = &lock.session {
            session.record_stage(&doc.path, &metadata);
        }
        stats.staged_reads += 1;
        verify_target(&doc.path, doc.id, &vault.revisions[&doc.id], &metadata)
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
    #[cfg(all(test, unix))]
    tests::interrupt("last-replaced");
    let t = Instant::now();
    stats.directory_syncs += directories.len();
    if let Err(error) = sync_parents(
        &directories,
        slow || stats.stage_sync_sum_ns >= SLOW_SYNC_NS,
    ) {
        if multi {
            return Err(WriteError::BatchUncertain(error));
        }
        return Err(WriteError::PublishedButNotSynced {
            document: changes.first_key_value().unwrap().1.doc.clone(),
            source: io::Error::other(error),
        });
    }
    stats.sync_ns = ns(t);
    if let Some(contents) = journal {
        #[cfg(all(test, unix))]
        tests::interrupt("synced");
        let verify_documents = |stats: &mut PlanTimings| -> Result<(), WriteError> {
            let t = Instant::now();
            verify_vault(root, receipt.as_ref().expect("decision receipt"))
                .map_err(WriteError::BatchUncertain)?;
            for &id in guards {
                let expected = changes
                    .get(&id)
                    .map_or(&vault.revisions[&id], |c| &c.doc.revision);
                check_on_disk(vault.source(id).unwrap(), id, expected)
                    .map_err(|e| WriteError::BatchUncertain(e.into()))?;
                stats.guard_reads += 1;
            }
            stats.guard_ns += ns(t);
            Ok(())
        };
        verify_documents(stats)?;
        if let Some((db, (ledger, base))) = events {
            let t = Instant::now();
            append_verified(root, db, ledger, base, completions)
                .map_err(WriteError::BatchUncertain)?;
            stats.events_ns += ns(t);
            stats.events = completions.len();
            #[cfg(all(test, unix))]
            tests::interrupt("events");
            // The event transaction can outlast all file replacements. A
            // third image during COMMIT must leave the decision recoverable.
            verify_documents(stats)?;
        }
        let t = Instant::now();
        if let Some(commit) = day {
            commit.finish().map_err(WriteError::BatchUncertain)?;
            #[cfg(all(test, unix))]
            tests::interrupt("recorded");
        }
        stats.retire_sync_ns = finish(root, &contents).map_err(WriteError::BatchUncertain)?;
        stats.directory_syncs += 1;
        if let Some(commit) = day {
            commit.cleanup();
        }
        stats.finish_ns = ns(t);
    }
    #[cfg(all(test, unix))]
    tests::interrupt("settled");
    if !changes.is_empty()
        && let Some(session) = &lock.session
    {
        session.record_sync(root, stats.sync_ns >= SLOW_SYNC_NS);
    }
    Ok(receipt)
}

fn verify_target(
    path: &Path,
    id: Id,
    rev: &Revision,
    staged: &fs::Metadata,
) -> Result<(), WriteError> {
    if check_on_disk(path, id, rev)?.permissions() != staged.permissions() {
        return Err(WriteError::StaleRevision { id });
    }
    Ok(())
}

fn verify_vault(root: &Path, proof: &CommitReceipt) -> Result<()> {
    ensure!(
        crate::projection::read_optional_vault_id(root)? == proof.vault_id,
        "Vault identity changed during publication"
    );
    Ok(())
}

fn uncertain(multi: bool, error: WriteError) -> WriteError {
    if multi {
        WriteError::BatchUncertain(error.into())
    } else {
        error
    }
}

// An open connection can keep operating on an unlinked database. Reopen
// the live name before and after COMMIT while the writer lock is held.
fn current_ledger(root: &Path, ledger: Id) -> Result<CompletionJournal> {
    let active = CompletionJournal::open_for_recovery(root)?;
    ensure!(
        active.ledger_id()? == ledger,
        "completion database changed during publication"
    );
    Ok(active)
}

fn append_verified(
    root: &Path,
    db: &CompletionJournal,
    ledger: Id,
    base: CompletionBase,
    facts: &[CompletionFact],
) -> Result<()> {
    current_ledger(root, ledger)?.batch_present(base, facts)?;
    db.append_batch(base, facts)?;
    ensure!(
        current_ledger(root, ledger)?.batch_present(base, facts)?,
        "missing committed completion events"
    );
    Ok(())
}

#[derive(Default, Serialize)]
struct RecoveryTimings {
    decision_ns: u64,
    inventory_ns: u64,
    reconcile_ns: u64,
    validation_ns: u64,
    intent_sync_ns: u64,
    stage_ns: u64,
    replace_ns: u64,
    sync_ns: u64,
    events_ns: u64,
    retire_ns: u64,
    finish_ns: u64,
    remaining: usize,
    reused: usize,
}

impl VaultStore {
    /// Complete a durable decision under the writer lock. A partial graph
    /// may be cyclic. Validate its final image before changing any file.
    pub fn recover_plan(&self) -> Result<bool> {
        Ok(self.recover_plan_receipt()?.is_some())
    }

    /// Only the call which actually settles a pending decision emits its receipt.
    pub fn recover_plan_receipt(&self) -> Result<Option<CommitReceipt>> {
        self.resume(&mut RecoveryTimings::default(), false)
    }

    /// Only auto-resume a publication whose exact journal is bound to a private decision.
    pub fn recover_day_plan(&self) -> Result<bool> {
        if !pending(&self.root)? {
            return Ok(false);
        }
        Ok(self
            .resume(&mut RecoveryTimings::default(), true)?
            .is_some())
    }
    #[cfg(all(test, unix))]
    fn recover_plan_with(&self, stats: &mut RecoveryTimings) -> Result<bool> {
        Ok(self.resume(stats, false)?.is_some())
    }

    fn resume(&self, stats: &mut RecoveryTimings, day_only: bool) -> Result<Option<CommitReceipt>> {
        let start = Instant::now();
        let root = self.root.canonicalize()?;
        let _lock = lock(&root)?;
        if !pending(&root)? {
            return Ok(None);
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
            return Ok(None);
        }
        let receipt = intent.receipt(hash);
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
        ensure!(
            !intent.undo || facts.len() == 1,
            "invalid interactive decision"
        );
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
            let ledger = intent
                .ledger
                .context("unbound completion decision, settle it with the originating build")?;

            ensure!(
                db.ledger_id()? == ledger,
                "completion database changed during recovery"
            );
            let base = intent.event_base.context("missing event baseline")?;
            db.batch_present(base, &facts)?;
            Some((db, ledger, base))
        };
        stats.validation_ns = ns(start);
        let start = Instant::now();
        // The previous process may have stopped before the journal's parent
        // was synced. Make the decision durable before resuming publication.
        sync(&root)?;
        stats.intent_sync_ns = ns(start);
        #[cfg(all(test, unix))]
        tests::interrupt("recover-decided");
        verify_vault(&root, &receipt)?;
        if intent.undo
            && let Some(&id) = remaining.first()
        {
            let session = self
                .session
                .as_ref()
                .context("interactive recovery requires a session")?;
            session
                .undo
                .save(&root, id, &checks[&id].1, &final_view.revisions[&id])?;
            #[cfg(all(test, unix))]
            tests::interrupt("recover-undo");
        }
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
                let meta = verify_stage(&staged, &doc)?;
                verify_target(path, id, rev, &meta)?;
                let t = Instant::now();
                fs::rename(staged, path)?;
                stats.replace_ns += ns(t);
                stats.reused += 1;
            } else {
                let t = Instant::now();
                let staged = stage_document(&doc)?;
                staged.as_file().sync_all()?;
                let staged = staged.into_temp_path();
                stats.stage_ns += ns(t);
                let meta = verify_stage(&staged, &doc)?;
                verify_target(path, id, rev, &meta)?;
                let t = Instant::now();
                staged.persist(path)?;
                stats.replace_ns += ns(t);
            }
            #[cfg(all(test, unix))]
            tests::interrupt("recovering");
        }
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
        let t = Instant::now();
        sync_parents(&directories, stats.intent_sync_ns >= SLOW_SYNC_NS)?;
        stats.sync_ns = ns(t);
        #[cfg(all(test, unix))]
        tests::interrupt("recover-synced");
        let verify_documents = || -> Result<()> {
            verify_vault(&root, &receipt)?;
            for (&id, (path, _)) in &checks {
                check_on_disk(path, id, &final_view.revisions[&id])?;
            }
            Ok(())
        };
        verify_documents()?;
        if let Some((db, ledger, base)) = db {
            let t = Instant::now();
            append_verified(&root, &db, ledger, base, &facts)?;
            stats.events_ns = ns(t);
            #[cfg(all(test, unix))]
            tests::interrupt("recovered-events");
            verify_documents()?;
        }
        if let Some((commit, _)) = &day {
            commit.finish()?;
        }
        stats.retire_ns = finish(&root, &journal)?;
        if let Some((commit, _)) = day {
            commit.cleanup();
        }
        stats.finish_ns = ns(start);
        Ok(Some(receipt))
    }
}
