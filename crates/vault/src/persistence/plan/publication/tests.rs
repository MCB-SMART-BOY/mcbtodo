// Inject a non-cooperating editor into just this test's writer thread.
struct EditAt(&'static str, Box<dyn FnOnce()>);
thread_local! {
    static EDIT: std::cell::Cell<Option<EditAt>> = const { std::cell::Cell::new(None) };
}

fn edit_at(point: &'static str, edit: impl FnOnce() + 'static) {
    EDIT.set(Some(EditAt(point, Box::new(edit))));
}

pub(super) fn interrupt(point: &str) {
    if let Some(EditAt(trigger, action)) = EDIT.take() {
        if point == trigger {
            action();
        } else {
            EDIT.set(Some(EditAt(trigger, action)));
        }
    }
    if std::env::var("MCBTODO_TEST_INTERRUPT").as_deref() == Ok(point) {
        std::process::exit(73);
    }
}

use super::*;
use crate::{CaptureMode, VaultSession, projection};
use chrono_tz::UTC;
use std::process::Command;

const FIRST: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000001);
const SECOND: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000002);
const UNITS: &str = "projects/demo/units";
const PROJECT: Id = Id::from_u128(0x10000000_0000_4000_8000_000000000001);
const TASK: Id = Id::from_u128(0x02051d37_d7d9_4331_88f5_ce38a1a36f05);

fn fixture() -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
    for file in [
        projection::VAULT_METADATA_FILE,
        "projects/demo/project.md",
        "projects/demo/tasks/template.md",
        "projects/demo/tasks/occurrence.md",
        "projects/demo/units/implement.md",
        "projects/demo/units/read-spec.md",
    ] {
        let dst = dir.path().join(file);
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::copy(source.join(file), dst)?;
    }
    Ok(dir)
}

fn edit(v: &Vault, id: Id, changes: Vec<PlanChange>) -> PlanEdit {
    PlanEdit {
        id,
        expected_revision: v.revisions[&id].digest(),
        changes,
    }
}

fn flip(v: &Vault) -> Vec<PlanEdit> {
    vec![
        edit(v, FIRST, vec![PlanChange::DependsOn(vec![SECOND])]),
        edit(
            v,
            SECOND,
            vec![PlanChange::DependsOn(vec![]), PlanChange::Deadline(None)],
        ),
    ]
}

#[test]
fn failing_sync_stops_the_next_group_and_each_successful_target_is_synced_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let items: Vec<_> = (0..WIDTH + 1).collect();
    for failed in [Some(1), None] {
        let calls: [_; WIDTH + 1] = std::array::from_fn(|_| AtomicUsize::new(0));
        let outcome = barrier(&items, true, |&index| {
            calls[index].fetch_add(1, Ordering::Relaxed);
            ensure!(Some(index) != failed, "injected sync failure");
            Ok(())
        });
        assert_eq!(outcome.is_err(), failed.is_some());
        let counts = calls.map(AtomicUsize::into_inner);
        assert!(counts.iter().all(|&n| n <= 1));
        assert_eq!(counts[1], 1);
        assert_eq!(counts[WIDTH], usize::from(failed.is_none()));
        if failed.is_none() {
            assert_eq!(counts, [1; WIDTH + 1]);
        }
    }
}

#[test]
fn changing_the_session_source_invalidates_managed_write_evidence() -> Result<()> {
    let a = fixture()?;
    let b = fixture()?;
    let session = VaultSession::managed();
    let store = VaultStore::new(a.path(), UTC).with_session(session.clone());
    let (lock, base) = store.locked_snapshot()?;
    let other = VaultStore::new(b.path(), UTC).with_session(session);
    let (_other_lock, _other_base) = other.locked_snapshot()?;
    assert!(!lock.owns_dependencies(&base));
    Ok(())
}

#[test]
fn planning_uses_one_snapshot_one_final_graph_and_one_receipt() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let session = VaultSession::default();
    let store = VaultStore::new(root, UTC).with_session(session.clone());
    let snapshot = session.observe(root, UTC)?;
    let v = &snapshot.vault;
    let mut edits = flip(v);
    let task = v.tasks.keys().copied().find(|&id| id != TASK).unwrap();
    edits.push(edit(v, SECOND, vec![PlanChange::ParentTask(task)]));
    edits.push(edit(v, PROJECT, vec![PlanChange::Deadline(None)]));
    drop(snapshot);
    let result = store.apply_plan(edits)?;
    assert_eq!(result.documents.len(), 3);
    let receipt = result.receipt.as_ref().unwrap();
    assert!(receipt.events.is_empty());
    assert_eq!(
        receipt.documents,
        result
            .documents
            .iter()
            .map(|d| (d.id, d.revision.digest()))
            .collect()
    );
    assert_eq!(
        result.timings.decision_id.as_ref(),
        Some(&receipt.decision_id)
    );
    assert_eq!(
        (
            result.timings.candidates,
            result.timings.changes,
            result.timings.graph_builds,
            result.timings.directories
        ),
        (3, 5, 0, 2)
    );
    assert_eq!(result.timings.edge_edits, 2);
    let writes = session.take_write_timings();
    assert_eq!(
        (writes.scans, writes.parsed, writes.graph_builds),
        (1, 0, 0)
    );
    let observed = session.observe_local(root, UTC, CaptureMode::Committed)?;
    assert_eq!(observed.changes.receipt.as_ref(), Some(receipt));
    assert_eq!(
        (observed.changes.publications, observed.changes.committed),
        (1, 3)
    );
    assert_eq!(
        (
            observed.timings.scans,
            observed.timings.parsed,
            observed.timings.reused_edits,
            observed.timings.graph_reused
        ),
        (0, 0, 3, 1)
    );
    assert!(observed.vault.has_same_documents(&Vault::load(root, UTC)?));
    assert_eq!(observed.vault.units[&SECOND].data.parent_task_id, task);
    assert_eq!(observed.vault.deadline(SECOND), Some(None));
    assert_eq!(observed.vault.graph.order(), [SECOND, FIRST]);
    assert!(!pending(root)?);
    Ok(())
}

#[test]
fn pinned_plan_handles_noop_and_retains_its_postimage_across_later_writes() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let session = VaultSession::default();
    let before = session.observe(root, UTC)?;
    let noop = edit(
        &before.vault,
        SECOND,
        vec![PlanChange::Deadline(before.vault.deadline(SECOND).unwrap())],
    );
    let edges = flip(&before.vault);
    let baseline = before.changes.revision;
    drop(before);
    let unchanged = session.publish_plan(root, UTC, vec![noop])?;
    assert_eq!(unchanged.plan.timings.candidates, 0);
    let observation = unchanged.observation?;
    assert_eq!(observation.changes.revision, baseline);
    assert!(observation.changes.receipt.is_none());
    assert_eq!(
        (observation.timings.scans, observation.changes.publications),
        (0, 0)
    );
    assert_eq!(session.take_write_timings().scans, 1);
    drop(observation);

    // Force the parallel preparation path without relying on device latency.
    session.record_sync(&root.canonicalize()?, true);
    let published = session.publish_plan(root, UTC, edges)?;
    assert_eq!(published.plan.timings.parallelism, 2);
    let observation = published.observation?;
    assert!(published.plan.receipt.is_some());
    assert_eq!(observation.changes.receipt, published.plan.receipt);
    assert_eq!(observation.timings.graph_reused, 1);
    assert_eq!(observation.vault.graph.order(), [SECOND, FIRST]);
    let reverse = vec![
        edit(
            &observation.vault,
            FIRST,
            vec![PlanChange::DependsOn(vec![])],
        ),
        edit(
            &observation.vault,
            SECOND,
            vec![PlanChange::DependsOn(vec![FIRST])],
        ),
    ];
    let next = session.publish_plan(root, UTC, reverse)?.observation?;
    assert_eq!(next.vault.graph.order(), [FIRST, SECOND]);
    assert_eq!(observation.vault.graph.order(), [SECOND, FIRST]);
    assert!(next.vault.has_same_documents(&Vault::load(root, UTC)?));
    Ok(())
}

#[test]
fn observation_never_attributes_multiple_versions_or_an_overwrite_to_one_decision() -> Result<()> {
    for mode in ["open", "managed"] {
        for kind in ["coalesced", "overwrite", "gap"] {
            let dir = fixture()?;
            let root = dir.path();
            let session = session_for(mode);
            let store = VaultStore::new(root, UTC).with_session(session.clone());
            let initial = session.observe(root, UTC)?;
            let plan = store.apply_plan(flip(&initial.vault))?;
            let first_proof = plan.receipt.unwrap();
            match kind {
                "coalesced" => {
                    let base = Vault::load(root, UTC)?;
                    let second = store.apply_plan(vec![
                        edit(&base, FIRST, vec![PlanChange::DependsOn(vec![])]),
                        edit(&base, SECOND, vec![PlanChange::DependsOn(vec![FIRST])]),
                    ])?;
                    let receipt = second.receipt.unwrap();
                    assert_ne!(first_proof.decision_id, receipt.decision_id);
                    assert_eq!(first_proof.documents, receipt.before);
                }
                "overwrite" => {
                    let path = initial.vault.source(FIRST).unwrap();
                    fs::write(
                        path,
                        format!("{}\nOutside edit\n", fs::read_to_string(path)?),
                    )?;
                }
                _ => {
                    // A failed observation breaks the chain even if the
                    // original postimage is restored before the next read.
                    let path = initial.vault.source(SECOND).unwrap();
                    let after = fs::read(path)?;
                    fs::write(path, "broken")?;
                    assert!(session.observe(root, UTC).is_err());
                    fs::write(path, after)?;
                }
            }
            let current = session.observe(root, UTC)?;
            assert!(current.changes.receipt.is_none());
            assert!(current.vault.has_same_documents(&Vault::load(root, UTC)?));
            match kind {
                "coalesced" => assert_eq!(current.changes.publications, 2),
                "overwrite" => assert_eq!(current.changes.external, 1),
                _ => assert!(current.changes.base.is_none()),
            }
            let quiet = session.observe(root, UTC)?;
            assert!(quiet.changes.receipt.is_none());
            assert!(quiet.changes.documents.is_empty());
        }
    }
    Ok(())
}

#[test]
fn immediate_deadline_uses_one_locked_read_and_retains_reviewed_revision_checks() -> Result<()> {
    let dir = fixture()?;
    let session = VaultSession::default();
    let store = VaultStore::new(dir.path(), UTC).with_session(session.clone());
    let before = session.observe(dir.path(), UTC)?;
    let stale = edit(&before.vault, SECOND, vec![PlanChange::Deadline(None)]);
    let result = store.set_current_deadline(SECOND, None)?;
    assert_ne!(result.revision, before.vault.revisions[&SECOND]);
    let writes = session.take_write_timings();
    assert_eq!((writes.scans, writes.parsed), (1, 0));
    assert!(matches!(
        store.apply_plan(vec![stale]),
        Err(WriteError::StaleRevision { .. })
    ));
    Ok(())
}

#[test]
fn invalid_late_edit_stale_revision_and_cancelled_fields_do_not_publish() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let session = VaultSession::default();
    let store = VaultStore::new(root, UTC).with_session(session.clone());
    let v = Vault::load(root, UTC)?;
    drop(session.observe(root, UTC)?);
    let mut stale = flip(&v);
    stale[1].expected_revision = "f".repeat(64);
    let mut cycle = flip(&v);
    cycle[1].changes = vec![PlanChange::Deadline(None)];
    let mut missing = flip(&v);
    missing[1].changes = vec![PlanChange::ParentTask(Id::new_v4())];
    for plan in [stale, cycle, missing, vec![]] {
        assert!(store.apply_plan(plan).is_err());
        assert!(v.has_same_documents(&Vault::load(root, UTC)?));
        assert!(!pending(root)?);
    }
    let noop = edit(
        &v,
        SECOND,
        vec![
            PlanChange::Deadline(None),
            PlanChange::Deadline(v.deadline(SECOND).unwrap()),
        ],
    );
    let result = store.apply_plan(vec![noop])?;
    assert_eq!(result.timings.candidates, 0);
    assert!(result.receipt.is_none());
    assert_eq!(result.documents[0].revision, v.revisions[&SECOND]);
    assert_eq!(session.observe(root, UTC)?.changes.publications, 0);
    assert!(serde_json::from_str::<PlanChange>(r#"{"field":"deadline"}"#).is_err());
    assert!(matches!(
        serde_json::from_str::<PlanChange>(r#"{"field":"deadline","value":null}"#)?,
        PlanChange::Deadline(None)
    ));
    Ok(())
}

fn session_for(mode: &str) -> VaultSession {
    match mode {
        "default" => VaultSession::default(),
        "open" => VaultSession::local_incremental(),
        "managed" => VaultSession::managed(),
        _ => panic!("unknown writer mode"),
    }
}

fn incomplete_pair() -> Result<tempfile::TempDir> {
    let dir = fixture()?;
    let file = dir.path().join(UNITS).join("read-spec.md");
    fs::write(
        &file,
        fs::read_to_string(&file)?.replace("status: completed", "status: todo"),
    )?;
    Ok(dir)
}

#[test]
fn batch_completion_rejects_cancelled_and_preserves_a_mixed_noop() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    let second = root.join(UNITS).join("implement.md");
    let text = fs::read_to_string(&second)?;
    fs::write(
        &second,
        text.replace("status: in_progress", "status: cancelled"),
    )?;
    let session = VaultSession::default();
    let submit = |ids: Vec<Id>| session.publish_completions(root, UTC, Id::max(), |_| Ok(ids));
    assert!(matches!(
        submit(vec![FIRST, SECOND]),
        Err(WriteError::Cancelled { id: SECOND })
    ));
    assert!(!pending(root)?);
    let store = VaultStore::new(root, UTC);
    assert!(store.work_unit_completed_events()?.is_empty());
    fs::write(&second, text)?;
    let (one, obs) = submit(vec![FIRST])?;
    assert_eq!(obs?.changes.publications, 1);
    assert_eq!(one.unlocked[0].id, SECOND);
    let (two, obs) = submit(vec![SECOND, FIRST, SECOND])?;
    let delta = obs?.changes;
    assert_eq!(delta.publications, 1);
    let proof = delta.receipt.unwrap();
    assert_eq!(proof.events, [two.items[0].event_id.unwrap()]);
    // The prerequisite was rechecked but its content wasn't changed.
    assert_eq!(
        proof.documents,
        [(SECOND, two.items[0].revision.clone())].into()
    );
    assert_eq!(two.items.len(), 2);
    assert_eq!(two.items[1].revision, one.items[0].revision);
    assert_eq!(two.items[1].event_id, None);
    assert!(two.unlocked.is_empty());
    let (again, obs) = submit(vec![FIRST, SECOND])?;
    let unchanged = obs?.changes;
    assert_eq!(unchanged.publications, 0);
    assert!(unchanged.receipt.is_none());
    assert!(again.items.iter().all(|item| item.event_id.is_none()));
    assert_eq!(store.work_unit_completed_events()?.len(), 2);
    Ok(())
}

#[test]
#[ignore = "release measurements on isolated copies, including child process termination"]
fn measure_plan_recovery() -> Result<()> {
    let trials = std::env::var("MCBTODO_RECOVERY_TRIALS")
        .unwrap_or_else(|_| "5".to_owned())
        .parse::<usize>()?;
    ensure!(trials > 0, "positive trial count required");
    recovery::measure(trials)
}

mod recovery;

mod reviewed {
    use super::*;
    use crate::VaultObservation;
    use mcbtodo_domain::{Edit, planning::*};

    fn run(root: &Path, state: &Path, action: PlanRequest) -> Result<(DayPlan, VaultObservation)> {
        let session = VaultSession::default().with_history(state.to_owned());
        let (plan, observed) =
            session.day_plan(root, UTC, action, |_, name| Ok(name.parse()?), |_| Ok(()))?;
        Ok((plan, observed?))
    }
    fn draft(edits: Vec<Edit>) -> PlanRequest {
        PlanRequest::Draft {
            source: "CLI".into(),
            edits,
        }
    }
    fn apply(p: &DayPlan) -> PlanRequest {
        PlanRequest::Apply {
            id: p.id,
            proof: p.proof.clone(),
        }
    }
    fn rename(id: Id) -> Edit {
        Edit::Rename {
            target: id.to_string(),
            revision: None,
            title: format!("Renamed {id}"),
        }
    }
    fn reserve(id: Id) -> Edit {
        Edit::Schedule {
            target: id.to_string(),
            revision: None,
            replace: None,
            start: "2026-12-18T09:00".into(),
            end: "10:00".into(),
            preview: false,
        }
    }
    #[cfg(unix)]
    mod portable {
        use super::*;
        use crate::{export_daily_state, import_daily_state, validate_daily_state};
        use std::os::unix::fs::{PermissionsExt, symlink};

        fn private() -> Result<tempfile::TempDir> {
            let dir = tempfile::tempdir()?;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
            Ok(dir)
        }

        #[test]
        fn rebinds_all_plans_preserves_order_and_requires_new_approval() -> Result<()> {
            let staged = incomplete_pair()?;
            let root = staged.path();
            let state = private()?;
            let out = state.path().join("backup");
            let new_state = private()?;
            let target = new_state.path().join("new-vault");
            let session = |dir: &Path| VaultSession::default().with_history(dir.to_owned());

            let initial = Vault::load(root, UTC)?;
            let (plan, _) = run(root, state.path(), draft(vec![rename(FIRST)]))?;
            let (published, observation) = run(root, state.path(), apply(&plan))?;
            let after = &observation.vault.revisions[&FIRST];
            undo::History::persistent(state.path().into()).save(
                root,
                FIRST,
                &initial.revisions[&FIRST],
                after,
            )?;
            for _ in 0..50 {
                run(root, state.path(), draft(vec![rename(SECOND)]))?;
            }
            let (last, _) = run(root, state.path(), draft(vec![reserve(SECOND)]))?;
            let listed = session(state.path()).day_plans(root)?;
            assert_eq!(listed.len(), 50);

            export_daily_state(state.path(), root, root, &out)?;
            validate_daily_state(&out)?;
            assert_eq!(fs::read_dir(&out)?.count(), 53);
            import_daily_state(&out, new_state.path(), root, &target)?;
            assert!(!target.exists());
            fs::rename(root, &target)?;
            assert_eq!(session(new_state.path()).day_plans(&target)?, listed);
            assert_eq!(
                undo::History::persistent(new_state.path().into())
                    .read(&target, FIRST, after)?
                    .0,
                initial.revisions[&FIRST].source_bytes()
            );
            let request = |action| run(&target, new_state.path(), action);
            assert!(request(apply(&last)).is_err());
            let (fresh, _) = request(PlanRequest::Show { id: last.id })?;
            assert_eq!(fresh.rows, last.rows);
            assert_ne!(fresh.proof, last.proof);

            let undo = |p: DayPlan| PlanRequest::Undo {
                id: p.id,
                proof: p.proof,
            };
            let (restored, _) = request(PlanRequest::Show { id: published.id })?;
            assert!(request(undo(published)).is_err());
            let (undone, obs) = request(undo(restored))?;
            assert_eq!(undone.status, PlanStatus::Undone);
            assert_eq!(initial.revisions, obs.vault.revisions);
            let again = new_state.path().join("next-backup");
            export_daily_state(new_state.path(), &target, &target, &again)?;
            validate_daily_state(&again)?;
            Ok(())
        }

        #[test]
        fn excludes_other_vaults_and_rejects_pending_or_ambiguous_identity() -> Result<()> {
            let dir = incomplete_pair()?;
            let root = dir.path();
            let state = private()?;
            let out = state.path().join("backup");
            let backup = || export_daily_state(state.path(), root, root, &out);
            backup()?;
            assert!(!out.exists());
            let other = incomplete_pair()?;
            fs::remove_file(other.path().join(projection::VAULT_METADATA_FILE))?;
            let different = || export_daily_state(state.path(), root, other.path(), &out);
            assert!(different().is_err());
            assert!(projection::initialize_vault_id(other.path())?.created);
            assert!(different().is_err());
            assert!(!out.exists());
            run(other.path(), state.path(), draft(vec![rename(FIRST)]))?;
            let unrelated = state.path().join("daily-undo");
            fs::create_dir(&unrelated)?;
            fs::write(
                unrelated.join(format!("{}-{FIRST}.json", undo::scope(other.path()))),
                "unrelated",
            )?;
            backup()?;
            assert!(!out.exists());

            fs::write(root.join(PENDING), "unsettled")?;
            assert!(backup().is_err());
            fs::remove_file(root.join(PENDING))?;
            fs::remove_file(root.join(projection::VAULT_METADATA_FILE))?;
            let (plan, _) = run(root, state.path(), draft(vec![rename(FIRST)]))?;
            let scope = state.path().join("day-plans").join(day::scope(root, None));
            fs::write(scope.join("publishing"), "unsettled")?;
            // A staging attempt can encounter valid records first. As in
            // backup, retry in a fresh directory regardless of readdir order.
            let staging = private()?;
            let error =
                export_daily_state(state.path(), root, root, &staging.path().join("failed"))
                    .unwrap_err();
            assert!(format!("{error:#}").contains("unfinished day plan"));
            fs::remove_file(scope.join("publishing"))?;
            backup()?;
            assert_eq!(fs::read_dir(&out)?.count(), 1);
            let new_state = private()?;
            let target = new_state.path().join("restored-vault");
            import_daily_state(&out, new_state.path(), root, &target)?;
            fs::remove_dir_all(&out)?;
            assert!(projection::initialize_vault_id(root)?.created);
            let error = backup().unwrap_err();
            assert!(format!("{error:#}").contains("before Vault identity"));
            assert!(!out.exists());
            fs::remove_file(root.join(projection::VAULT_METADATA_FILE))?;
            fs::rename(root, &target)?;
            let (fresh, _) = run(&target, new_state.path(), PlanRequest::Show { id: plan.id })?;
            assert_eq!(fresh.rows, plan.rows);
            Ok(())
        }

        #[test]
        fn rejects_bad_checksums_links_leaked_permissions_and_forged_targets() -> Result<()> {
            let dir = incomplete_pair()?;
            let root = dir.path();
            let state = private()?;
            let out = state.path().join("backup");
            let (plan, _) = run(root, state.path(), draft(vec![rename(FIRST)]))?;
            let identity = projection::read_optional_vault_id(root)?;
            let catalog = state
                .path()
                .join("day-plans")
                .join(day::scope(root, identity.as_deref()));
            let path = catalog.join(format!("{}.json", plan.id));
            let saved = fs::read_to_string(&path)?;
            let backup = || export_daily_state(state.path(), root, root, &out);
            fs::set_permissions(&catalog, fs::Permissions::from_mode(0o775))?;
            fs::set_permissions(state.path(), fs::Permissions::from_mode(0o755))?;
            assert!(backup().is_err());
            fs::set_permissions(state.path(), fs::Permissions::from_mode(0o700))?;
            fs::write(&path, format!("wrong{saved}"))?;
            assert!(backup().is_err());
            fs::remove_file(&path)?;
            symlink("/dev/null", &path)?;
            assert!(backup().is_err());
            fs::remove_file(&path)?;
            fs::write(&path, &saved)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            let hard = state.path().join("hardlink");
            fs::hard_link(&path, &hard)?;
            assert!(backup().is_err());
            fs::remove_file(&hard)?;
            backup()?;

            let invalid = || {
                assert!(validate_daily_state(&out).is_err());
                let new_state = private()?;
                assert!(import_daily_state(&out, new_state.path(), root, root).is_err());
                Ok::<_, anyhow::Error>(())
            };
            let file = out.join(format!("plan-{}.json", plan.id));
            let portable = fs::read_to_string(&file)?;
            fs::write(
                &file,
                portable.replacen(
                    &format!("\"target\":\"{FIRST}\""),
                    &format!("\"target\":\"{SECOND}\""),
                    1,
                ),
            )?;
            invalid()?;
            fs::write(&file, &portable)?;
            let stranger = out.join("unknown");
            fs::write(&stranger, "extra")?;
            invalid()?;
            fs::remove_file(stranger)?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
            invalid()?;
            fs::remove_file(&file)?;
            symlink(&path, &file)?;
            invalid()?;
            fs::remove_file(file)?;
            invalid()?;

            let vault = Vault::load(root, UTC)?;
            let rev = &vault.revisions[&FIRST];
            undo::History::persistent(state.path().into()).save(root, SECOND, rev, rev)?;
            fs::remove_file(path)?;
            fs::remove_dir(&out)?;
            assert!(backup().is_err());
            Ok(())
        }
    }
    #[test]
    fn grouped_edits_locate_the_actual_duplicate_row() -> Result<()> {
        let root = incomplete_pair()?;
        let state = tempfile::tempdir()?;
        let (plan, _) = run(
            root.path(),
            state.path(),
            draft(vec![rename(FIRST), rename(SECOND), rename(FIRST)]),
        )?;
        assert_eq!(plan.issues, [PlanIssueReason::DuplicateField.at(3)]);
        assert!(run(root.path(), state.path(), apply(&plan)).is_err());
        Ok(())
    }

    #[test]
    fn revalidate_subset_and_publish_once_per_document() -> Result<()> {
        let dir = incomplete_pair()?;
        let state = tempfile::tempdir()?;
        let root = dir.path();
        let request = |action| run(root, state.path(), action);
        let flip = |id: Id, other: Id, add| Edit::Dependency {
            target: id.to_string(),
            revision: None,
            prerequisite: other.to_string(),
            add,
        };
        let initial = Vault::load(root, UTC)?;
        let (p, _) = request(draft(vec![
            flip(FIRST, SECOND, true),
            flip(SECOND, FIRST, false),
            reserve(FIRST),
            rename(FIRST),
            Edit::Due {
                target: SECOND.to_string(),
                revision: None,
                date: None,
            },
        ]))?;
        assert!(p.issues.is_empty(), "{:?}", p.issues);
        let mut rows = p.choices();
        rows[1].selected = false;
        let (partial, _) = request(PlanRequest::Revise {
            id: p.id,
            proof: p.proof.clone(),
            rows,
        })?;
        assert!(!partial.issues.is_empty());
        assert!(request(apply(&partial)).is_err());
        assert!(request(apply(&p)).is_err());
        assert!(initial.has_same_documents(&Vault::load(root, UTC)?));
        let (fixed, _) = request(PlanRequest::Revise {
            id: p.id,
            proof: partial.proof,
            rows: p.choices(),
        })?;
        let owner = VaultSession::default().with_history(state.path().to_owned());
        drop(owner.observe(root, UTC)?);
        let (published, obs) = owner.day_plan(
            root,
            UTC,
            apply(&fixed),
            |_, name| Ok(name.parse()?),
            |_| Ok(()),
        )?;
        let obs = obs?;
        let timings = owner.take_write_timings().batch.unwrap();
        assert_eq!(
            (
                timings.edge_edits,
                timings.dag_compared,
                timings.graph_builds
            ),
            (2, 0, 0)
        );
        assert_eq!(obs.timings.graph_reused, 1);
        let delta = obs.changes.dependencies.as_ref().unwrap();
        assert_eq!(delta.added, [(FIRST, SECOND)].into());
        assert_eq!(delta.removed, [(SECOND, FIRST)].into());
        assert_eq!(published.status, PlanStatus::Applied);
        assert_eq!((obs.changes.publications, obs.changes.committed), (1, 2));
        assert_eq!(obs.vault.units[&FIRST].data.depends_on, [SECOND]);
        assert!(obs.vault.units[&SECOND].data.depends_on.is_empty());
        assert!(obs.vault.units[&SECOND].data.deadline.is_none());
        assert_eq!(obs.vault.units[&FIRST].data.time_blocks.len(), 1);
        let (undone, obs) = request(PlanRequest::Undo {
            id: p.id,
            proof: published.proof,
        })?;
        assert_eq!(undone.status, PlanStatus::Undone);
        assert!(initial.has_same_documents(&obs.vault));
        Ok(())
    }

    #[test]
    fn undo_rechecks_the_prerequisite_of_an_added_dependency() -> Result<()> {
        let dir = incomplete_pair()?;
        let state = tempfile::tempdir()?;
        let request = |action| run(dir.path(), state.path(), action);
        let publish = |edit| request(apply(&request(draft(vec![edit]))?.0));
        let dependency = |add| Edit::Dependency {
            target: SECOND.to_string(),
            revision: None,
            prerequisite: FIRST.to_string(),
            add,
        };
        publish(dependency(false))?;
        let (applied, _) = publish(dependency(true))?;
        let undo = |plan: &DayPlan| PlanRequest::Undo {
            id: plan.id,
            proof: plan.proof.clone(),
        };
        publish(reserve(FIRST))?;
        let (changed, _) = request(PlanRequest::Show { id: applied.id })?;
        assert_eq!(changed.rows, applied.rows);
        assert_ne!(changed.proof, applied.proof);
        assert!(request(undo(&applied)).is_err());
        publish(rename(FIRST))?;
        assert!(request(undo(&changed)).is_err());
        let (fresh, obs) = request(PlanRequest::Show { id: applied.id })?;
        assert!(fresh.rows[0].after.contains("Renamed"));
        assert_eq!(obs.vault.units[&SECOND].data.depends_on, [FIRST]);
        let (undone, obs) = request(undo(&fresh))?;
        assert_eq!(undone.rows, applied.rows);
        assert!(obs.vault.units[&SECOND].data.depends_on.is_empty());
        assert_eq!(obs.vault.units[&FIRST].title, format!("Renamed {FIRST}"));
        Ok(())
    }

    #[test]
    fn invalid_combinations_and_new_conflicts_cannot_pass_old_review() -> Result<()> {
        let dir = incomplete_pair()?;
        let state = tempfile::tempdir()?;
        let root = dir.path();
        let request = |action| run(root, state.path(), action);
        for edit in [reserve(FIRST), rename(FIRST)] {
            let (p, _) = request(draft(vec![edit.clone(), edit]))?;
            assert!(!p.issues.is_empty());
            assert!(request(apply(&p)).is_err());
        }
        let (p, _) = request(draft(vec![reserve(FIRST)]))?;
        assert!(p.conflicts.is_empty());
        let session = VaultSession::default().with_history(state.path().to_owned());
        let (moved_zone, _) = session.day_plan(
            root,
            chrono_tz::Asia::Shanghai,
            PlanRequest::Show { id: p.id },
            |_, name| Ok(name.parse()?),
            |_| Ok(()),
        )?;
        assert!(
            moved_zone
                .issues
                .iter()
                .any(|s| s.reason == mcbtodo_domain::planning::PlanIssueReason::TimezoneChanged)
        );
        let (other, _) = request(draft(vec![reserve(SECOND)]))?;
        request(apply(&other))?;
        assert!(request(apply(&p)).is_err());
        let (fresh, _) = request(PlanRequest::Show { id: p.id })?;
        assert_eq!(fresh.conflicts.len(), 1);
        assert!(fresh.issues.is_empty());
        assert_eq!(request(apply(&fresh))?.0.status, PlanStatus::Applied);
        Ok(())
    }

    fn interrupt_review(root: &Path, state: &Path, action: PlanRequest, step: &str) -> Result<()> {
        let output = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "persistence::plan::publication::tests::reviewed::resume_reviewed_plan",
            ])
            .env("MCBTODO_REVIEW_TEST_ROOT", root)
            .env("MCBTODO_REVIEW_TEST_STATE", state)
            .env(
                "MCBTODO_REVIEW_TEST_REQUEST",
                serde_json::to_string(&action)?,
            )
            .env("MCBTODO_TEST_INTERRUPT", step)
            .output()?;
        assert_eq!(output.status.code(), Some(73), "{step} {output:?}");
        Ok(())
    }

    #[test]
    fn resume_reviewed_plan() -> Result<()> {
        if let Some(path) = std::env::var_os("MCBTODO_REVIEW_TEST_ROOT") {
            let state = PathBuf::from(std::env::var_os("MCBTODO_REVIEW_TEST_STATE").unwrap());
            let request = serde_json::from_str(&std::env::var("MCBTODO_REVIEW_TEST_REQUEST")?)?;
            run(Path::new(&path), &state, request)?;
            panic!("expected interrupted plan");
        }
        for step in ["staged", "decided", "replaced", "synced", "recorded"] {
            let dir = incomplete_pair()?;
            let state = tempfile::tempdir()?;
            let root = dir.path();
            let initial = Vault::load(root, UTC)?;
            let (p, _) = run(
                root,
                state.path(),
                draft(vec![rename(FIRST), rename(SECOND)]),
            )?;
            interrupt_review(root, state.path(), apply(&p), step)?;
            let store = VaultStore::new(root, UTC)
                .with_session(VaultSession::default().with_history(state.path().to_owned()));
            if step == "staged" {
                assert!(!store.recover_day_plan()?);
                assert!(initial.has_same_documents(&Vault::load(root, UTC)?));
                continue;
            }
            let wrong = tempfile::tempdir()?;
            assert!(
                VaultStore::new(root, UTC)
                    .with_session(VaultSession::default().with_history(wrong.path().to_owned()))
                    .recover_day_plan()
                    .is_err()
            );
            assert!(store.recover_day_plan()?);
            assert!(!store.recover_day_plan()?);
            let (resumed, _) = run(root, state.path(), PlanRequest::Show { id: p.id })?;
            assert_eq!(resumed.status, PlanStatus::Applied);
            run(
                root,
                state.path(),
                PlanRequest::Undo {
                    id: p.id,
                    proof: resumed.proof,
                },
            )?;
            assert!(initial.has_same_documents(&Vault::load(root, UTC)?));
        }
        Ok(())
    }

    #[test]
    fn interrupted_apply_rebuilds_missing_images_and_undo_refuses_a_late_conflict() -> Result<()> {
        let dir = incomplete_pair()?;
        let root = dir.path();
        let state = tempfile::tempdir()?;
        let third = Id::from_u128(0x30000000_0000_4000_8000_000000000003);
        let units = root.join(UNITS);
        let template = fs::read_to_string(units.join("read-spec.md"))?;
        fs::write(
            units.join("send.md"),
            template.replace(&FIRST.to_string(), &third.to_string()),
        )?;
        let initial = Vault::load(root, UTC)?;
        let files = [FIRST, SECOND, third].map(|id| initial.source(id).unwrap());
        let snapshot = || files.iter().map(fs::read).collect::<io::Result<Vec<_>>>();
        let before = snapshot()?;
        let (plan, _) = run(
            root,
            state.path(),
            draft(vec![
                reserve(FIRST),
                reserve(SECOND),
                Edit::Due {
                    target: third.to_string(),
                    revision: None,
                    date: Some("2026-12-21".parse()?),
                },
            ]),
        )?;
        let store = VaultStore::new(root, UTC)
            .with_session(VaultSession::default().with_history(state.path().to_owned()));
        let show = || run(root, state.path(), PlanRequest::Show { id: plan.id }).map(|v| v.0);
        interrupt_review(root, state.path(), apply(&plan), "replaced")?;
        let partial = snapshot()?;
        assert_eq!(
            partial.iter().zip(&before).filter(|(a, b)| a != b).count(),
            1
        );
        assert!(Vault::load(root, UTC).is_err());
        // Lose both remaining staged files. Only the approved private images can finish the plan.
        let mut removed = 0;
        for file in fs::read_dir(&units)? {
            let file = file?;
            if file
                .file_name()
                .to_string_lossy()
                .starts_with(".mcbtodo-plan-")
            {
                fs::remove_file(file.path())?;
                removed += 1;
            }
        }
        assert_eq!(removed, 2);
        assert!(store.recover_day_plan()?);
        let approved = show()?;
        assert_eq!(approved.status, PlanStatus::Applied);
        assert!(approved.issues.is_empty());
        let recovered = Vault::load(root, UTC)?;
        let start: chrono::DateTime<chrono::Utc> = "2026-12-18T09:00:00Z".parse()?;
        let end: chrono::DateTime<chrono::Utc> = "2026-12-18T10:00:00Z".parse()?;
        for id in [FIRST, SECOND] {
            let mut blocks = recovered.units[&id].data.time_blocks.clone();
            let previous = &initial.units[&id].data.time_blocks;
            assert_eq!(blocks.len(), previous.len() + 1);
            blocks.retain(|b| b.when.start_utc() != start || b.when.end_utc() != end);
            assert_eq!(&blocks, previous);
        }
        assert_eq!(
            recovered.units[&third].data.deadline,
            Some(mcbtodo_domain::time::Deadline::Date {
                value: "2026-12-21".parse()?
            })
        );
        let applied = snapshot()?;
        assert!(applied.iter().zip(&before).all(|(a, b)| a != b));
        interrupt_review(
            root,
            state.path(),
            PlanRequest::Undo {
                id: plan.id,
                proof: approved.proof,
            },
            "replaced",
        )?;
        let partial = snapshot()?;
        assert_eq!(
            partial.iter().zip(&applied).filter(|(a, b)| a != b).count(),
            1
        );
        // Choose the last unprocessed target. An eager recovery could overwrite
        // the other one before discovering this third-party change.
        let i = partial
            .iter()
            .zip(&applied)
            .rposition(|(a, b)| a == b)
            .unwrap();
        let mut external = partial[i].clone();
        external.extend_from_slice(b"\nExternal note\n");
        fs::write(files[i], external)?;
        let conflicted = snapshot()?;
        let journal = fs::read(root.join(PENDING))?;
        assert!(
            store
                .recover_day_plan()
                .unwrap_err()
                .to_string()
                .contains("conflict")
        );
        assert_eq!(snapshot()?, conflicted);
        assert_eq!(fs::read(root.join(PENDING))?, journal);
        fs::write(files[i], &partial[i])?;
        assert!(store.recover_day_plan()?);
        assert!(!store.recover_day_plan()?);
        assert_eq!(show()?.status, PlanStatus::Undone);
        assert_eq!(snapshot()?, before);
        assert!(initial.has_same_documents(&Vault::load(root, UTC)?));
        Ok(())
    }
}
