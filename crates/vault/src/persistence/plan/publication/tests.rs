pub(super) fn interrupt(point: &str) {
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
    assert_eq!(
        (
            result.timings.candidates,
            result.timings.changes,
            result.timings.graph_builds,
            result.timings.directories
        ),
        (3, 5, 1, 2)
    );
    let writes = session.take_write_timings();
    assert_eq!(
        (writes.scans, writes.parsed, writes.graph_builds),
        (1, 0, 0)
    );
    let observed = session.observe_local(root, UTC, CaptureMode::Committed)?;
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
    assert_eq!(result.documents[0].revision, v.revisions[&SECOND]);
    assert_eq!(session.observe(root, UTC)?.changes.publications, 0);
    assert!(serde_json::from_str::<PlanChange>(r#"{"field":"deadline"}"#).is_err());
    assert!(matches!(
        serde_json::from_str::<PlanChange>(r#"{"field":"deadline","value":null}"#)?,
        PlanChange::Deadline(None)
    ));
    Ok(())
}

fn crash(root: &Path, step: &str) -> Result<()> {
    crash_during(root, step, false)
}

fn crash_during(root: &Path, step: &str, complete: bool) -> Result<()> {
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "persistence::plan::publication::tests::resume_after_process_exit",
        ])
        .env("MCBTODO_TEST_INTERRUPT", step)
        .env("MCBTODO_TEST_PLAN_ROOT", root)
        .env("MCBTODO_TEST_COMPLETE", if complete { "1" } else { "0" })
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(73),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn resume_after_process_exit() -> Result<()> {
    if let Some(path) = std::env::var_os("MCBTODO_TEST_PLAN_ROOT") {
        let store = VaultStore::new(&path, UTC);
        if std::env::var("MCBTODO_TEST_INTERRUPT")?.starts_with("recover") {
            store.recover_plan()?;
        } else if std::env::var("MCBTODO_TEST_COMPLETE")? == "1" {
            VaultSession::default()
                .publish_completions(Path::new(&path), UTC, Id::max(), |_| {
                    Ok(vec![SECOND, FIRST])
                })?
                .1?;
        } else {
            store.apply_plan(flip(&Vault::load(Path::new(&path), UTC)?))?;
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

#[test]
#[ignore = "release measurements on isolated copies, including child process termination"]
fn measure_plan_recovery() -> Result<()> {
    let trials = std::env::var("MCBTODO_RECOVERY_TRIALS")
        .unwrap_or_else(|_| "5".to_owned())
        .parse::<usize>()?;
    for nodes in [2u128, 1024] {
        for trial in 0..trials {
            for i in 0..3 {
                let point = ["decided", "replaced", "synced"][(trial + i) % 3];
                let dir = fixture()?;
                let root = dir.path();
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
                crash(root, point)?;
                let store = VaultStore::new(root, UTC);
                let mut stages = RecoveryTimings::default();
                let start = Instant::now();
                assert!(store.recover_plan_with(&mut stages)?);
                let total_ns = ns(start);
                assert_eq!(stages.remaining, stages.reused);
                assert_eq!(
                    stages.remaining,
                    2 - ["decided", "replaced", "synced"]
                        .iter()
                        .position(|&v| v == point)
                        .unwrap()
                );
                let valid = Vault::load(root, UTC)?;
                assert_eq!(valid.units.len(), nodes as usize);
                assert_eq!(valid.units[&FIRST].data.depends_on, [SECOND]);
                assert!(valid.units[&SECOND].data.depends_on.is_empty());
                assert_eq!(valid.deadline(SECOND), Some(None));
                assert!(!store.recover_plan()?);
                println!(
                    "{}",
                    serde_json::json!({"case":point,"nodes":nodes,"trial":trial,"total_ns":total_ns,"stages":stages})
                );
            }
        }
    }
    Ok(())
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
fn batch_completion_crash_recovery_keeps_order_identity_and_exactly_one_fact_per_unit() -> Result<()>
{
    for step in ["staged", "decided", "replaced", "synced", "events"] {
        let dir = incomplete_pair()?;
        let root = dir.path();
        let store = VaultStore::new(root, UTC);
        let before = Vault::load(root, UTC)?;
        crash_during(root, step, true)?;
        if step == "staged" {
            assert!(!store.recover_plan()?);
            assert!(store.work_unit_completed_events()?.is_empty());
            assert_eq!(before.revisions, Vault::load(root, UTC)?.revisions);
            continue;
        }
        assert!(pending(root)?);
        assert!(Vault::load(root, UTC).is_err());
        assert!(store.work_unit_completed_events().is_err());
        let journal = fs::read_to_string(root.join(PENDING))?;
        let intent: Intent = serde_json::from_str(journal.split_once('\n').unwrap().1)?;
        let facts = intent.completions;
        assert_eq!(facts.len(), 2);
        assert_eq!(
            CompletionJournal::open(root, false)?
                .unwrap()
                .events()?
                .len(),
            if step == "events" { 2 } else { 0 }
        );
        if step == "decided" {
            let entry = &intent.entries[0];
            fs::remove_file(
                root.join(&entry.path)
                    .with_file_name(&entry.replacement.as_ref().unwrap().staged),
            )?;
            crash_during(root, "recovering", true)?;
            crash_during(root, "recovered-events", true)?;
        }
        assert!(store.recover_plan()?);
        assert!(!store.recover_plan()?);
        let after = Vault::load(root, UTC)?;
        let records = store.work_unit_completion_export_page(0)?;
        assert_eq!(records.len(), 2);
        for (i, id) in [FIRST, SECOND].into_iter().enumerate() {
            let record = &records[i];
            assert_eq!(after.units[&id].data.status, WorkUnitStatus::Completed);
            assert_eq!(record.event, facts[i].event);
            assert_eq!(record.event.work_unit_id, id);
            assert_eq!(record.event.previous_status, before.units[&id].data.status);
            assert_eq!(record.event.evidence, before.units[&id].data.evidence);
            assert_eq!(record.observed_revision, before.revisions[&id].digest());
            assert_eq!(record.origin_device_id, Some(Id::max()));
            assert_eq!(facts[i].after, after.revisions[&id].digest());
        }
        assert_eq!(store.work_unit_completion_page(0)?.len(), 2);
    }
    Ok(())
}

#[test]
fn batch_completion_conflict_never_overwrites_a_third_image() -> Result<()> {
    for step in ["decided", "replaced", "synced"] {
        let dir = incomplete_pair()?;
        let root = dir.path();
        let store = VaultStore::new(root, UTC);
        crash_during(root, step, true)?;
        let unit = root.join(UNITS).join("implement.md");
        let other = root.join(UNITS).join("read-spec.md");
        let prior = fs::read(&other)?;
        let external = fs::read_to_string(&unit)?.replace("Implement", "Different");
        fs::write(&unit, &external)?;
        assert!(store.recover_plan().is_err());
        assert!(pending(root)?);
        assert_eq!(fs::read(&other)?, prior);
        assert_eq!(fs::read_to_string(&unit)?, external);
        assert!(
            CompletionJournal::open(root, false)?
                .unwrap()
                .events()?
                .is_empty()
        );
    }
    Ok(())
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
    crash_during(root, "decided", true)?;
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
    assert_eq!(obs?.changes.publications, 1);
    assert_eq!(two.items.len(), 2);
    assert_eq!(two.items[1].revision, one.items[0].revision);
    assert_eq!(two.items[1].event_id, None);
    assert!(two.unlocked.is_empty());
    let (again, obs) = submit(vec![FIRST, SECOND])?;
    assert_eq!(obs?.changes.publications, 0);
    assert!(again.items.iter().all(|item| item.event_id.is_none()));
    assert_eq!(store.work_unit_completed_events()?.len(), 2);
    Ok(())
}

#[test]
fn batch_event_insert_failure_rolls_back_earlier_rows_and_keeps_decision() -> Result<()> {
    let dir = incomplete_pair()?;
    let root = dir.path();
    crash_during(root, "synced", true)?;
    let journal = fs::read_to_string(root.join(PENDING))?;
    let intent: Intent = serde_json::from_str(journal.split_once('\n').unwrap().1)?;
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
        let (published, obs) = request(apply(&fixed))?;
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
        assert!(moved_zone.issues.iter().any(|s| s.contains("Time zone")));
        let (other, _) = request(draft(vec![reserve(SECOND)]))?;
        request(apply(&other))?;
        assert!(request(apply(&p)).is_err());
        let (fresh, _) = request(PlanRequest::Show { id: p.id })?;
        assert_eq!(fresh.conflicts.len(), 1);
        assert!(fresh.issues.is_empty());
        assert_eq!(request(apply(&fresh))?.0.status, PlanStatus::Applied);
        Ok(())
    }

    #[test]
    fn resume_reviewed_plan() -> Result<()> {
        if let Some(path) = std::env::var_os("MCBTODO_REVIEW_TEST_ROOT") {
            let state = PathBuf::from(std::env::var_os("MCBTODO_REVIEW_TEST_STATE").unwrap());
            let p: DayPlan = serde_json::from_str(&std::env::var("MCBTODO_REVIEW_TEST_PLAN")?)?;
            run(Path::new(&path), &state, apply(&p))?;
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
            let output = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "persistence::plan::publication::tests::reviewed::resume_reviewed_plan",
                ])
                .env("MCBTODO_REVIEW_TEST_ROOT", root)
                .env("MCBTODO_REVIEW_TEST_STATE", state.path())
                .env("MCBTODO_REVIEW_TEST_PLAN", serde_json::to_string(&p)?)
                .env("MCBTODO_TEST_INTERRUPT", step)
                .output()?;
            assert_eq!(output.status.code(), Some(73), "{step} {:?}", output);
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
}
