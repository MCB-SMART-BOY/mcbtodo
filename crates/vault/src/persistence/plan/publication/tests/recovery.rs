//! Real writer exits, retries, and recovery measurements on isolated Vaults.
use super::*;

fn crash(root: &Path, step: &str) -> Result<()> {
    interrupt_writer(root, step, "plan", "default")
}

fn interrupt_writer(root: &Path, step: &str, operation: &str, mode: &str) -> Result<()> {
    interrupt_batch(root, step, operation, mode, 2)
}

fn interrupt_batch(
    root: &Path,
    step: &str,
    operation: &str,
    mode: &str,
    batch: usize,
) -> Result<()> {
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "persistence::plan::publication::tests::recovery::resume_after_process_exit",
        ])
        .env("MCBTODO_TEST_INTERRUPT", step)
        .env("MCBTODO_TEST_PLAN_ROOT", root)
        .env("MCBTODO_TEST_OPERATION", operation)
        .env("MCBTODO_TEST_MODE", mode)
        .env("MCBTODO_TEST_BATCH", batch.to_string())
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(73),
        "{operation} {mode} {step} {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn resume_after_process_exit() -> Result<()> {
    if let Some(path) = std::env::var_os("MCBTODO_TEST_PLAN_ROOT") {
        let root = Path::new(&path);
        let session = session_for(&std::env::var("MCBTODO_TEST_MODE")?);
        let session = if std::env::var("MCBTODO_TEST_OPERATION")? == "interactive" {
            session.with_history(root.parent().unwrap().join("state"))
        } else {
            session
        };
        let store = VaultStore::new(root, UTC).with_session(session.clone());
        if std::env::var("MCBTODO_TEST_INTERRUPT")?.starts_with("recover") {
            store.recover_plan()?;
        } else {
            drop(session.observe_local(root, UTC, CaptureMode::Incremental)?);
            match std::env::var("MCBTODO_TEST_OPERATION")?.as_str() {
                "interactive" => {
                    session
                        .publish_completion(root, UTC, Id::max(), |_| Ok(FIRST))?
                        .1?;
                }
                "completion" => {
                    let batch: usize = std::env::var("MCBTODO_TEST_BATCH")?.parse()?;
                    session
                        .publish_completions(root, UTC, Id::max(), |v| {
                            let mut ids = v.units.keys().take(batch).copied().collect::<Vec<_>>();
                            ids.reverse();
                            Ok(ids)
                        })?
                        .1?;
                }
                "plan" => {
                    store.apply_plan(flip(&Vault::load(root, UTC)?))?;
                }
                "deadline" => {
                    store.set_current_deadline(SECOND, None)?;
                }
                _ => panic!("unknown publication"),
            }
        }
        panic!("expected child to stop during publication");
    }
    for step in ["decided", "replaced", "synced"] {
        let dir = fixture()?;
        let root = dir.path();
        let session = VaultSession::default();
        let store = VaultStore::new(root, UTC);
        let initial = session.observe(root, UTC)?;
        crash(root, step)?;
        assert!(pending(root)?);
        assert!(Vault::load(root, UTC).is_err());
        assert!(Vault::coverage(root, UTC).is_err());
        assert!(store.validate_staged_snapshot().is_err());
        assert!(projection::capture_projection(root, UTC).is_err());
        assert!(store.apply_plan(flip(&initial.vault)).is_err());
        assert!(
            session
                .observe_local(root, UTC, CaptureMode::Committed)
                .is_err()
        );
        if step == "decided" {
            crash(root, "recovering")?;
            assert!(pending(root)?);
        }
        assert!(store.recover_plan()?);
        assert!(!store.recover_plan()?);
        let final_view = session.observe(root, UTC)?;
        assert_eq!(final_view.changes.base, None);
        assert_eq!(final_view.vault.graph.order(), [SECOND, FIRST]);
        assert_eq!(final_view.vault.deadline(SECOND), Some(None));
        assert_eq!(fs::read_dir(root.join(UNITS))?.count(), 2);
    }
    Ok(())
}

#[test]
fn recovery_checks_the_entire_decision_before_replacing_anything() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let store = VaultStore::new(root, UTC);
    let v = Vault::load(root, UTC)?;
    crash(root, "decided")?;
    let journal = fs::read(root.join(PENDING))?;
    fs::write(root.join(PENDING), &journal[1..])?;
    assert!(store.recover_plan().is_err());
    fs::write(root.join(PENDING), &journal)?;
    let target = &v.units[&SECOND].path;
    let edited = format!("{}\nHuman change", v.revisions[&SECOND].source_bytes());
    fs::write(target, &edited)?;
    assert!(store.recover_plan().is_err());
    assert_eq!(fs::read_to_string(target)?, edited);
    assert_eq!(
        fs::read_to_string(&v.units[&FIRST].path)?,
        v.revisions[&FIRST].source_bytes()
    );
    assert_eq!(fs::read(root.join(PENDING))?, journal);
    fs::write(target, v.revisions[&SECOND].source_bytes())?;
    assert!(store.recover_plan()?);
    Ok(())
}

#[test]
fn recovery_reuses_only_verified_files_and_rebuilds_a_missing_stage() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let store = VaultStore::new(root, UTC);
    let before = Vault::load(root, UTC)?;
    crash(root, "decided")?;
    let journal = fs::read_to_string(root.join(PENDING))?;
    let intent: Intent = serde_json::from_str(journal.split_once('\n').unwrap().1)?;
    let first = &intent.entries[0];
    let path = root
        .join(&first.path)
        .with_file_name(&first.replacement.as_ref().unwrap().staged);
    fs::write(&path, "unrelated")?;
    assert!(store.recover_plan().is_err());
    assert_eq!(fs::read_to_string(&path)?, "unrelated");
    for id in [FIRST, SECOND] {
        assert_eq!(
            fs::read_to_string(before.source(id).unwrap())?,
            before.revisions[&id].source_bytes()
        );
    }
    fs::remove_file(path)?;
    let mut metrics = RecoveryTimings::default();
    assert!(store.recover_plan_with(&mut metrics)?);
    assert_eq!((metrics.remaining, metrics.reused), (2, 1));
    assert_eq!(Vault::load(root, UTC)?.graph.order(), [SECOND, FIRST]);
    Ok(())
}

pub(super) fn measure(trials: usize) -> Result<()> {
    let cases = ["decided", "replaced", "synced", "events", "missing-stage"];
    for (nodes, batch) in [(2u128, 2), (1024, 2), (1024, 16)] {
        for trial in 0..trials {
            for i in 0..cases.len() {
                let point = cases[(trial + i) % cases.len()];
                for j in 0..3 {
                    let mode = ["default", "open", "managed"][(trial + i + j) % 3];
                    let completion = mode != "default";
                    if !completion && (batch != 2 || matches!(point, "events" | "missing-stage")) {
                        continue;
                    }
                    let operation = if completion { "completion" } else { "plan" };
                    let dir = if completion {
                        incomplete_pair()?
                    } else {
                        fixture()?
                    };
                    let root = dir.path();
                    extend_fixture(root, nodes)?;
                    let before = Vault::load(root, UTC)?;
                    let missing = point == "missing-stage";
                    interrupt_batch(
                        root,
                        if missing { "decided" } else { point },
                        operation,
                        mode,
                        batch,
                    )?;
                    let intent = completion.then(|| completion_intent(root)).transpose()?;
                    if missing {
                        remove_first_stage(root, intent.as_ref().unwrap())?;
                    }

                    let store = VaultStore::new(root, UTC).with_session(session_for(mode));
                    let mut stages = RecoveryTimings::default();
                    let start = Instant::now();
                    assert!(store.recover_plan_with(&mut stages)?);
                    let total_ns = ns(start);

                    let remaining = match point {
                        "decided" | "missing-stage" => batch,
                        "replaced" => batch - 1,
                        _ => 0,
                    };
                    assert_eq!(stages.remaining, remaining);
                    assert_eq!(stages.reused, remaining - usize::from(missing));
                    assert!(!store.recover_plan()?);
                    if completion {
                        check_completion(root, &before, intent.as_ref(), batch)?;
                    } else {
                        let valid = Vault::load(root, UTC)?;
                        assert_eq!(valid.units.len(), nodes as usize);
                        assert_eq!(valid.units[&FIRST].data.depends_on, [SECOND]);
                        assert!(valid.units[&SECOND].data.depends_on.is_empty());
                        assert_eq!(valid.deadline(SECOND), Some(None));
                    }
                    println!(
                        "{}",
                        serde_json::json!({
                            "case":point, "mode":mode, "operation":operation, "nodes":nodes,
                            "trial":trial, "batch":batch, "total_ns":total_ns, "stages":stages,
                        })
                    );
                }
            }
        }
    }
    Ok(())
}

fn extend_fixture(root: &Path, nodes: u128) -> Result<()> {
    for j in 2..nodes {
        let id = Id::from_u128(0x31000000_0000_4000_8000_000000000000 + j);
        let parent = if j == 2 {
            FIRST
        } else {
            Id::from_u128(0x31000000_0000_4000_8000_000000000000 + j.div_ceil(2))
        };
        fs::write(
            root.join(UNITS).join(format!("unit-{j}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {PROJECT}\nparent_task_id: {TASK}\nstatus: todo\npriority: normal\ndepends_on: [{parent}]\n---\n# Generated {j}\n"
            ),
        )?;
    }
    Ok(())
}

fn completion_intent(root: &Path) -> Result<Intent> {
    let journal = fs::read_to_string(root.join(PENDING))?;
    Ok(serde_json::from_str(journal.split_once('\n').unwrap().1)?)
}

const THIRD: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000003);
const FOURTH: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000004);

// Relabel the fixture's prerequisite so 4 precedes 2 in the graph, while
// independent work 3 wins the first ready-node comparison with 4.
fn completion_trio(done: bool) -> Result<tempfile::TempDir> {
    let dir = if done { fixture()? } else { incomplete_pair()? };
    let units = dir.path().join(UNITS);
    let spec = fs::read_to_string(units.join("read-spec.md"))?;
    fs::write(
        units.join("independent.md"),
        spec.replace(&FIRST.to_string(), &THIRD.to_string())
            .replace("status: completed", "status: todo")
            .replace("Read Specification", "Independent"),
    )?;
    for filename in ["read-spec.md", "implement.md"] {
        let path = units.join(filename);
        fs::write(
            &path,
            fs::read_to_string(&path)?.replace(&FIRST.to_string(), &FOURTH.to_string()),
        )?;
    }
    Ok(dir)
}

#[test]
fn batch_completion_orders_events_globally_and_receipt_rows_by_input() -> Result<()> {
    for (done, input, expected) in [
        (true, vec![SECOND, THIRD], vec![THIRD, SECOND]),
        (true, vec![THIRD, SECOND], vec![THIRD, SECOND]),
        (
            false,
            vec![SECOND, THIRD, FOURTH],
            vec![THIRD, FOURTH, SECOND],
        ),
    ] {
        let dir = completion_trio(done)?;
        let root = dir.path();
        let session = VaultSession::default();
        let store = VaultStore::new(root, UTC);
        let submit = |ids| session.publish_completions(root, UTC, Id::max(), |_| Ok(ids));
        let before = Vault::load(root, UTC)?;
        assert!(matches!(
            submit(vec![THIRD, FIRST]),
            Err(WriteError::WorkUnitNotFound { id: FIRST })
        ));
        if !done {
            assert!(matches!(
                submit(vec![SECOND, THIRD]),
                Err(WriteError::Blocked { id: SECOND })
            ));
        }
        assert!(!pending(root)?);
        assert!(store.work_unit_completed_events()?.is_empty());
        assert_eq!(Vault::load(root, UTC)?.revisions, before.revisions);
        // Only an observed delta can carry a decision receipt. Establish the
        // session's baseline independently of the rejected preflight checks.
        assert_eq!(
            session.observe(root, UTC)?.vault.revisions,
            before.revisions
        );

        let (receipt, observation) = submit(input.clone())?;
        let changes = observation?.changes;
        assert_eq!(changes.publications, 1);
        assert_eq!(
            receipt.items.iter().map(|row| row.id).collect::<Vec<_>>(),
            input
        );
        let events = store.work_unit_completed_events()?;
        assert_eq!(
            events.iter().map(|e| e.work_unit_id).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            changes.receipt.unwrap().events,
            events.iter().map(|e| e.event_id).collect::<Vec<_>>()
        );
        for row in receipt.items {
            let event = events.iter().find(|e| e.work_unit_id == row.id).unwrap();
            assert_eq!(row.event_id, Some(event.event_id));
        }
        let (retry, observation) =
            VaultSession::default().publish_completions(root, UTC, Id::max(), |_| Ok(input))?;
        assert!(retry.items.iter().all(|row| row.event_id.is_none()));
        assert_eq!(observation?.changes.publications, 0);
        assert_eq!(store.work_unit_completed_events()?, events);
    }
    Ok(())
}

#[test]
fn batch_completion_recovery_preserves_a_legacy_subset_order() -> Result<()> {
    let dir = completion_trio(true)?;
    let root = dir.path();
    interrupt_writer(root, "decided", "completion", "open")?;
    let mut intent = completion_intent(root)?;
    assert_eq!(intent.completions[0].event.work_unit_id, THIRD);
    // Model a decision from the previous writer. The pending event list is
    // authoritative on recovery, including when the journal reappears.
    intent.completions.reverse();
    let json = serde_json::to_string(&intent)?;
    let hash = hex::encode(Sha256::digest(json.as_bytes()));
    let journal = format!("{hash}\n{json}");
    let store = VaultStore::new(root, UTC);
    let expected = intent.receipt(&hash);
    for _ in 0..2 {
        fs::write(root.join(PENDING), &journal)?;
        assert_eq!(store.recover_plan_receipt()?.unwrap(), expected);
        let events = store.work_unit_completed_events()?;
        assert_eq!(
            events.iter().map(|e| e.work_unit_id).collect::<Vec<_>>(),
            [SECOND, THIRD]
        );
        assert_eq!(
            events.iter().map(|e| e.event_id).collect::<Vec<_>>(),
            expected.events
        );
        assert!(!store.recover_plan()?);
    }
    Ok(())
}

fn remove_first_stage(root: &Path, intent: &Intent) -> Result<()> {
    let entry = &intent.entries[0];
    fs::remove_file(
        root.join(&entry.path)
            .with_file_name(&entry.replacement.as_ref().unwrap().staged),
    )?;
    Ok(())
}

// This fixture's expected bytes are independent of the production renderer.
fn check_completion(
    root: &Path,
    before: &Vault,
    intent: Option<&Intent>,
    batch: usize,
) -> Result<()> {
    let store = VaultStore::new(root, UTC);
    let after = Vault::load(root, UTC)?;
    assert_eq!(before.revisions.len(), after.revisions.len());
    let records = store.work_unit_completion_export_page(0)?;
    // This fixture orders each prerequisite before its dependents by id.
    let ids: BTreeSet<_> = before.units.keys().take(batch).copied().collect();
    assert_eq!(ids.len(), batch);
    assert_eq!(records.len(), batch);
    for (i, &id) in ids.iter().enumerate() {
        let record = &records[i];
        let old = if id == SECOND { "in_progress" } else { "todo" };
        let expected = before.revisions[&id]
            .source_bytes()
            .replace(&format!("status: {old}"), "status: completed");
        assert_eq!(after.revisions[&id].source_bytes(), expected);
        if let Some(decision) = intent {
            let fact = &decision.completions[i];
            assert_eq!(record.event, fact.event);
            assert_eq!(fact.after, after.revisions[&id].digest());
        }
        assert_eq!(record.event.work_unit_id, id);
        assert_eq!(record.event.previous_status, before.units[&id].data.status);
        assert_eq!(record.event.evidence, before.units[&id].data.evidence);
        assert_eq!(record.observed_revision, before.revisions[&id].digest());
        assert_eq!(record.origin_device_id, Some(Id::max()));
    }
    for (id, revision) in &before.revisions {
        if !ids.contains(id) {
            assert_eq!(&after.revisions[id], revision);
        }
    }
    assert_eq!(store.work_unit_completion_page(0)?.len(), batch);
    Ok(())
}

#[test]
fn interrupted_interactive_completion_retains_the_applicable_undo() -> Result<()> {
    for mode in ["open", "managed"] {
        for step in [
            "intent-staged",
            "decided",
            "undo-saved",
            "replaced",
            "events",
            "retired",
        ] {
            let home = tempfile::tempdir()?;
            let root = home.path().join("vault");
            let state = home.path().join("state");
            fs::create_dir(&state)?;
            fs::rename(incomplete_pair()?.path(), &root)?;
            let session = session_for(mode).with_history(state);
            let store = VaultStore::new(&root, UTC).with_session(session.clone());
            let before = Vault::load(&root, UTC)?;
            let original = &before.revisions[&FIRST];
            let previous = Revision::from_source(
                original
                    .source_bytes()
                    .replace("Read Specification", "Previous title"),
            );
            assert_ne!(previous, *original);
            session.undo.save(&root, FIRST, &previous, original)?;
            interrupt_writer(&root, step, "interactive", mode)?;
            if step == "decided" {
                interrupt_writer(&root, "recover-undo", "interactive", mode)?;
            }
            store.recover_plan()?;
            let current = Vault::load(&root, UTC)?;
            let completed = step != "intent-staged";
            assert_eq!(
                store.work_unit_completed_events()?.len(),
                usize::from(completed)
            );
            let prior = session
                .undo
                .read(&root, FIRST, &current.revisions[&FIRST])?;
            assert_eq!(
                prior.0,
                if completed { original } else { &previous }.source_bytes()
            );
        }
    }
    Ok(())
}

#[test]
fn batch_completion_crash_recovery_keeps_order_identity_and_exactly_one_fact_per_unit() -> Result<()>
{
    for mode in ["open", "managed"] {
        for step in [
            "stage-written",
            "staged",
            "intent-staged",
            "intent-renamed",
            "decided",
            "replaced",
            "last-replaced",
            "synced",
            "events",
            "retired",
            "settled",
        ] {
            let dir = incomplete_pair()?;
            let root = dir.path();
            let session = session_for(mode);
            let store = VaultStore::new(root, UTC).with_session(session.clone());
            let before = Vault::load(root, UTC)?;
            interrupt_writer(root, step, "completion", mode)?;
            if matches!(step, "stage-written" | "staged" | "intent-staged") {
                assert!(!store.recover_plan()?);
                assert!(store.work_unit_completed_events()?.is_empty());
                assert_eq!(before.revisions, Vault::load(root, UTC)?.revisions);
                continue;
            }
            // Process exit leaves successful renames visible, including a
            // journal whose parent hasn't synced yet. Power loss may differ.
            let active = !matches!(step, "retired" | "settled");
            assert_eq!(pending(root)?, active);
            let decision = active.then(|| completion_intent(root)).transpose()?;
            if let Some(intent) = &decision {
                assert!(Vault::load(root, UTC).is_err());
                assert!(store.work_unit_completed_events().is_err());
                assert_eq!(intent.completions.len(), 2);
                let replaced = match step {
                    "intent-renamed" | "decided" => 0,
                    "replaced" => 1,
                    _ => 2,
                };
                for (i, id) in [FIRST, SECOND].into_iter().enumerate() {
                    let bytes = fs::read_to_string(before.source(id).unwrap())?;
                    let fact = &intent.completions[i];
                    assert_eq!(
                        Revision::from_source(bytes).digest(),
                        if i < replaced {
                            &fact.after
                        } else {
                            &fact.before
                        }
                        .as_str()
                    );
                }
                assert_eq!(
                    CompletionJournal::open_for_recovery(root)?.events()?.len(),
                    if step == "events" { 2 } else { 0 }
                );
                if step == "decided" {
                    remove_first_stage(root, intent)?;
                    for again in [
                        "recover-decided",
                        "recovering",
                        "recover-synced",
                        "recovered-events",
                    ] {
                        interrupt_writer(root, again, "completion", mode)?;
                        assert!(pending(root)?);
                        assert!(Vault::load(root, UTC).is_err());
                    }
                }
                let journal = fs::read_to_string(root.join(PENDING))?;
                let receipt = store.recover_plan_receipt()?.unwrap();
                assert_eq!(receipt.decision_id, journal.lines().next().unwrap());
                assert_eq!(receipt.vault_id, projection::read_optional_vault_id(root)?);
                assert_eq!(
                    receipt.before,
                    [FIRST, SECOND]
                        .map(|id| (id, before.revisions[&id].digest()))
                        .into()
                );
                let after = Vault::load(root, UTC)?;
                assert_eq!(
                    receipt.documents,
                    [FIRST, SECOND]
                        .map(|id| (id, after.revisions[&id].digest()))
                        .into()
                );
                if step == "events" {
                    // Model reappearance of the old directory entry after
                    // deleting the journal but before syncing its parent.
                    fs::write(root.join(PENDING), journal)?;
                    assert_eq!(store.recover_plan_receipt()?.unwrap(), receipt);
                }
                assert_eq!(
                    receipt.events,
                    intent
                        .completions
                        .iter()
                        .map(|f| f.event.event_id)
                        .collect::<Vec<_>>()
                );
            }
            assert!(store.recover_plan_receipt()?.is_none());
            let (retry, obs) =
                session.publish_completions(root, UTC, Id::max(), |_| Ok(vec![SECOND, FIRST]))?;
            assert!(retry.items.iter().all(|item| item.event_id.is_none()));
            assert_eq!(obs?.changes.publications, 0);
            check_completion(root, &before, decision.as_ref(), 2)?;
        }
    }
    Ok(())
}

#[test]
fn single_target_crash_has_no_decision_and_exposes_one_complete_image() -> Result<()> {
    let reference = fixture()?;
    let expected = VaultStore::new(reference.path(), UTC)
        .set_current_deadline(SECOND, None)?
        .revision;
    for mode in ["open", "managed"] {
        for step in ["stage-written", "staged", "replaced", "settled"] {
            let dir = fixture()?;
            let root = dir.path();
            let mut want = Vault::load(root, UTC)?.revisions;
            if matches!(step, "replaced" | "settled") {
                want.insert(SECOND, expected.clone());
            }
            interrupt_writer(root, step, "deadline", mode)?;
            assert!(!VaultStore::new(root, UTC).recover_plan()?);
            assert_eq!(Vault::load(root, UTC)?.revisions, want);
        }
    }
    Ok(())
}

#[test]
fn plan_checks_for_an_external_edit_after_the_last_rename_before_retiring() -> Result<()> {
    for resume in [false, true] {
        let dir = fixture()?;
        let root = dir.path();
        let store = VaultStore::new(root, UTC);
        let initial = Vault::load(root, UTC)?;
        let path = initial.source(FIRST).unwrap();
        let target = path.to_owned();
        edit_at(
            if resume { "recover-synced" } else { "synced" },
            move || {
                let mut text = fs::read(&target).unwrap();
                text.extend_from_slice(b"\nExternal note\n");
                fs::write(target, text).unwrap();
            },
        );
        if resume {
            crash(root, "decided")?;
            assert!(store.recover_plan().is_err());
        } else {
            assert!(matches!(
                store.apply_plan(flip(&initial)),
                Err(WriteError::BatchUncertain(_))
            ));
        }
        assert!(pending(root)?);
        let text = fs::read_to_string(path)?;
        let prior = text.strip_suffix("\nExternal note\n").unwrap();
        assert!(store.recover_plan().is_err());
        assert_eq!(fs::read_to_string(path)?, text);
        fs::write(path, prior)?;
        assert!(store.recover_plan()?);
        assert_eq!(Vault::load(root, UTC)?.graph.order(), [SECOND, FIRST]);
    }
    Ok(())
}

#[test]
fn batch_completion_conflict_never_overwrites_a_third_image() -> Result<()> {
    for mode in ["open", "managed"] {
        for step in ["decided", "replaced", "synced", "events"] {
            let dir = incomplete_pair()?;
            let root = dir.path();
            let store = VaultStore::new(root, UTC).with_session(session_for(mode));
            let before = Vault::load(root, UTC)?;
            interrupt_writer(root, step, "completion", mode)?;
            let unit = root.join(UNITS).join("implement.md");
            let other = root.join(UNITS).join("read-spec.md");
            let prior = fs::read(&other)?;
            let old = fs::read_to_string(&unit)?;
            let external = old.replace("Implement", "Different");
            assert_ne!(external, old);
            fs::write(&unit, &external)?;
            let journal = fs::read(root.join(PENDING))?;
            assert!(store.recover_plan().is_err());
            assert_eq!(fs::read(root.join(PENDING))?, journal);
            assert_eq!(fs::read(&other)?, prior);
            assert_eq!(fs::read_to_string(&unit)?, external);
            assert_eq!(
                CompletionJournal::open_for_recovery(root)?.events()?.len(),
                if step == "events" { 2 } else { 0 }
            );
            fs::write(unit, old)?;
            let intent = completion_intent(root)?;
            assert!(store.recover_plan()?);
            check_completion(root, &before, Some(&intent), 2)?;
        }
    }
    Ok(())
}

#[test]
fn edit_during_event_commit_prevents_clean_retirement() -> Result<()> {
    for recovering in [false, true] {
        let dir = incomplete_pair()?;
        let root = dir.path();
        let store = VaultStore::new(root, UTC);
        let path = root.join(UNITS).join("read-spec.md");
        let target = path.clone();
        edit_at(
            if recovering {
                "recovered-events"
            } else {
                "events"
            },
            move || {
                let mut bytes = fs::read(&target).unwrap();
                bytes.extend_from_slice(b"external note\n");
                fs::write(target, bytes).unwrap();
            },
        );
        if recovering {
            interrupt_writer(root, "decided", "completion", "open")?;
            assert!(store.recover_plan().is_err());
        } else {
            assert!(matches!(
                VaultSession::local_incremental().publish_completions(
                    root,
                    UTC,
                    Id::max(),
                    |_| Ok(vec![FIRST, SECOND])
                ),
                Err(WriteError::BatchUncertain(_))
            ));
        }
        assert!(pending(root)?);
        let bytes = fs::read(&path)?;
        let original = bytes.strip_suffix(b"external note\n").unwrap();
        assert!(store.recover_plan().is_err());
        assert_eq!(fs::read(&path)?, bytes);
        fs::write(&path, original)?;
        assert!(store.recover_plan()?);
        assert_eq!(store.work_unit_completed_events()?.len(), 2);
    }
    Ok(())
}

#[test]
fn changed_authority_before_the_decision_rejects_the_batch_without_publication() -> Result<()> {
    for (step, name) in [
        ("stage-written", projection::VAULT_METADATA_FILE),
        ("intent-staged", projection::VAULT_METADATA_FILE),
        ("intent-staged", ".mcbtodo-events.sqlite3"),
    ] {
        let dir = incomplete_pair()?;
        let root = dir.path();
        let before = Vault::load(root, UTC)?;
        let other = incomplete_pair()?;
        drop(CompletionJournal::open(other.path(), true)?);
        fs::remove_file(other.path().join(projection::VAULT_METADATA_FILE))?;
        assert!(projection::initialize_vault_id(other.path())?.created);
        let target = root.join(name);
        let source = other.path().join(name);
        let expected = fs::read(&source)?;
        edit_at(step, move || fs::rename(source, target).unwrap());
        let session = VaultSession::local_incremental();
        let result = session.publish_completions(root, UTC, Id::max(), |_| Ok(vec![SECOND, FIRST]));
        assert!(result.is_err(), "accepted changed {name}");
        assert!(!pending(root)?);
        assert_eq!(fs::read(root.join(name))?, expected);
        assert_eq!(before.revisions, Vault::load(root, UTC)?.revisions);
        assert!(
            CompletionJournal::open_for_recovery(root)?
                .events()?
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn tightened_permissions_after_first_rename_survive_publication_and_recovery() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = incomplete_pair()?;
    let root = dir.path();
    let path = root.join(UNITS).join("implement.md");
    let original = fs::read(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    let target = path.clone();
    edit_at("replaced", move || {
        fs::set_permissions(target, fs::Permissions::from_mode(0o600)).unwrap()
    });
    let session = VaultSession::local_incremental();
    assert!(matches!(
        session.publish_completions(root, UTC, Id::max(), |_| Ok(vec![FIRST, SECOND])),
        Err(WriteError::BatchUncertain(_))
    ));
    assert!(pending(root)?);
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
    let intent = completion_intent(root)?;
    let store = VaultStore::new(root, UTC);
    if store.recover_plan().is_err() {
        assert!(pending(root)?);
        assert_eq!(fs::read(&path)?, original);
        let second = intent
            .entries
            .iter()
            .find(|entry| entry.id == SECOND)
            .unwrap();
        fs::remove_file(path.with_file_name(&second.replacement.as_ref().unwrap().staged))?;
        assert!(store.recover_plan()?);
    }
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
    assert_eq!(store.work_unit_completed_events()?.len(), 2);
    assert!(!store.recover_plan()?);
    Ok(())
}

#[test]
fn first_completion_refuses_a_different_but_valid_empty_event_database() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    let store = VaultStore::new(root, UTC);
    let other = incomplete_pair()?;
    drop(CompletionJournal::open(other.path(), true)?);
    let database = root.join(".mcbtodo-events.sqlite3");
    let original = root.join(UNITS).join("read-spec.md");
    let before = fs::read(&original)?;
    interrupt_batch(root, "decided", "completion", "managed", 1)?;
    let journal = fs::read(root.join(PENDING))?;
    let good = fs::read(&database)?;
    let other_db = other.path().join(".mcbtodo-events.sqlite3");
    // Only explicit offline maintenance may assign an identity to early v3 files.
    rusqlite::Connection::open(&other_db)?.execute_batch("DROP TABLE completion_ledger")?;
    let unbound = fs::read(&other_db)?;
    assert!(CompletionJournal::open_for_recovery(other.path()).is_err());
    assert!(CompletionJournal::open(other.path(), false).is_err());
    let other_store = VaultStore::new(other.path(), UTC);
    let preview = other_store.upgrade_completion_journal(false)?;
    assert_eq!(preview.source_version, 3);
    assert!(preview.requires_upgrade && !preview.applied);
    assert_eq!(unbound, fs::read(&other_db)?);
    assert!(other_store.upgrade_completion_journal(true)?.applied);
    assert!(!other_store.upgrade_completion_journal(true)?.applied);
    let binding = CompletionJournal::open(other.path(), false)?
        .unwrap()
        .bind_batch()?;
    assert_eq!(
        CompletionJournal::open_for_recovery(other.path())?.ledger_id()?,
        binding.0
    );
    assert_eq!(
        CompletionJournal::open(other.path(), false)?
            .unwrap()
            .bind_batch()?,
        binding
    );
    let bound = fs::read(&other_db)?;
    assert_ne!(bound, good);
    for replacement in [unbound, bound] {
        fs::write(&database, &replacement)?;
        assert!(store.upgrade_completion_journal(true).is_err());
        assert!(store.recover_plan_receipt().is_err());
        assert_eq!(fs::read(&original)?, before);
        assert_eq!(fs::read(&database)?, replacement);
        assert_eq!(fs::read(root.join(PENDING))?, journal);
    }
    fs::write(&database, good)?;
    let receipt = store.recover_plan_receipt()?.unwrap();
    assert_eq!(receipt.documents.len(), 1);
    let events = store.work_unit_completion_export_page(0)?;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.work_unit_id, FIRST);
    assert_eq!(receipt.events, [events[0].event.event_id]);
    assert!(!store.recover_plan()?);
    Ok(())
}

#[test]
fn recovery_reopens_the_database_and_checks_the_actual_committed_suffix() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    let store = VaultStore::new(root, UTC);
    let database = root.join(".mcbtodo-events.sqlite3");
    let db = CompletionJournal::open(root, true)?.unwrap();
    let (ledger, _) = db.bind_batch()?;
    drop(db);
    let empty = fs::read(&database)?;
    let before = Vault::load(root, UTC)?;
    interrupt_writer(root, "events", "completion", "open")?;
    let journal = fs::read(root.join(PENDING))?;
    let intent = completion_intent(root)?;
    let good = fs::read(&database)?;
    // Same identity, same sequence, same event ids, different payload.
    rusqlite::Connection::open(&database)?.execute(
        "UPDATE work_unit_completions SET origin_device_id=NULL WHERE sequence=1",
        [],
    )?;
    assert!(store.recover_plan_receipt().is_err());
    assert_eq!(fs::read(root.join(PENDING))?, journal);
    fs::write(&database, good)?;

    // Restore an earlier copy under the active name after validation.
    // A stale connection to the old inode already contains the suffix.
    let target = database.clone();
    edit_at("recover-synced", move || {
        let source = target.with_extension("replacement");
        fs::write(&source, empty).unwrap();
        fs::rename(source, target).unwrap();
    });
    assert!(store.recover_plan_receipt().is_err());
    assert_eq!(fs::read(root.join(PENDING))?, journal);
    let actual = CompletionJournal::open_for_recovery(root)?;
    assert_eq!(actual.ledger_id()?, ledger);
    assert!(actual.events()?.is_empty());
    drop(actual);
    assert!(store.recover_plan()?);
    check_completion(root, &before, Some(&intent), 2)
}

#[test]
fn batch_completion_recovery_checks_the_event_cursor_before_any_more_renames() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    let database = root.join(".mcbtodo-events.sqlite3");
    let store = VaultStore::new(root, UTC);
    drop(CompletionJournal::open(root, true)?);
    let old = fs::read(&database)?;
    VaultSession::default()
        .publish_completions(root, UTC, Id::max(), |_| Ok(vec![FIRST]))?
        .1?;
    let current = fs::read(&database)?;
    let other = incomplete_pair()?;
    VaultSession::default()
        .publish_completions(other.path(), UTC, Id::max(), |_| Ok(vec![FIRST]))?
        .1?;
    let wrong = fs::read(other.path().join(".mcbtodo-events.sqlite3"))?;
    let target = root.join(UNITS).join("implement.md");
    let before = fs::read(&target)?;
    interrupt_writer(root, "decided", "completion", "open")?;
    for broken in [old, wrong, Vec::new()] {
        fs::write(&database, &broken)?;
        assert!(store.recover_plan().is_err());
        assert_eq!(fs::read(&database)?, broken);
        assert_eq!(fs::read(&target)?, before);
        assert!(pending(root)?);
    }
    fs::write(&database, current)?;
    assert!(store.recover_plan()?);
    assert_eq!(store.work_unit_completed_events()?.len(), 2);
    assert!(!store.recover_plan()?);
    Ok(())
}

#[test]
fn batch_event_insert_failure_rolls_back_earlier_rows_and_keeps_decision() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    interrupt_writer(root, "synced", "completion", "open")?;
    let intent = completion_intent(root)?;
    let mut duplicate = intent.completions.clone();
    duplicate[1].event.event_id = duplicate[0].event.event_id;
    let db = CompletionJournal::open_for_recovery(root)?;
    assert!(
        db.append_batch(intent.event_base.unwrap(), &duplicate)
            .is_err()
    );
    assert!(db.events()?.is_empty());
    drop(db);
    let store = VaultStore::new(root, UTC);
    assert!(store.recover_plan()?);
    assert_eq!(store.work_unit_completed_events()?.len(), 2);
    Ok(())
}
