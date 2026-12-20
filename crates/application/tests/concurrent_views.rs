#![cfg(feature = "meros-graph")]

use std::{fs, sync::Barrier, thread};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_application::{
    MerosWorkUnitGraph, meros_graph::ViewUpdate, project_calendar, project_outline,
    project_work_unit_graph,
};
use mcbtodo_domain::{Id, time::DateSpan};
use mcbtodo_vault::{CaptureMode, Vault, projection::initialize_vault_id};
use tempfile::TempDir;

// The dependent has the same business UUID in both Vaults. Its prerequisite,
// title, source revision, and calendar entry must belong to the selected Vault.
const SHARED: Id = Id::from_u128(99);

struct Partition {
    root: TempDir,
    service: MerosWorkUnitGraph,
    window: DateSpan,
    prerequisite: Id,
}

impl Partition {
    fn new(n: u128, units: usize) -> Result<Self> {
        let root = tempfile::tempdir()?;
        initialize_vault_id(root.path())?;
        let dir = root.path().join("projects/local");
        fs::create_dir_all(dir.join("tasks"))?;
        fs::create_dir_all(dir.join("units"))?;
        let project = Id::from_u128(10 + n);
        let task = Id::from_u128(20 + n);
        let prerequisite = Id::from_u128(n);
        fs::write(
            dir.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project {n}\n"),
        )?;
        fs::write(
            dir.join("tasks/task.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {project}\n---\n# Task {n}\n"
            ),
        )?;
        let extra = (2..units).map(|i| Id::from_u128(1000 + i as u128));
        for id in [prerequisite, SHARED].into_iter().chain(extra) {
            fs::write(
                dir.join(format!("units/{id}.md")),
                format!(
                    "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\ndeadline: {{kind: date, value: 2026-12-18}}\n---\n# Vault {n} unit {id}\n"
                ),
            )?;
        }
        let day = "2026-12-18".parse()?;
        Ok(Self {
            root,
            service: MerosWorkUnitGraph::new()?,
            window: DateSpan::new(day, day)?,
            prerequisite,
        })
    }

    fn read(&self, base: Option<Id>) -> Result<ViewUpdate, mcbtodo_application::MerosGraphError> {
        self.service.views(
            self.root.path(),
            UTC,
            self.window,
            base,
            CaptureMode::Verify,
        )
    }

    fn check_reset(&self, reset: &ViewUpdate) -> Result<()> {
        let vault = Vault::load(self.root.path(), UTC)?;
        assert_eq!(reset.base, None);
        assert_eq!(
            reset.graph,
            project_work_unit_graph(&vault)
                .nodes
                .into_iter()
                .enumerate()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            reset.outline,
            project_outline(&vault)
                .into_iter()
                .enumerate()
                .collect::<Vec<_>>()
        );
        assert_eq!(reset.calendar, Some(project_calendar(&vault, self.window)?));
        Ok(())
    }

    fn run_writer(&self, initial: &ViewUpdate, foreign: Id) -> Result<Id> {
        let mut base = Some(initial.version);
        let commands = self.service.commands(self.root.path(), UTC);
        let mut revision = Vault::load(self.root.path(), UTC)?
            .revision(SHARED)
            .unwrap()
            .clone();
        for deps in [vec![self.prerequisite], vec![]] {
            revision = commands
                .set_work_unit_dependencies(SHARED, deps.clone(), revision)?
                .revision;
            // Readers share the service and the same immutable starting point.
            // Either request can consume the sole batch. Both must see it.
            let (a, b) = together(|| self.read(base), || self.read(base));
            let (a, b) = (a?, b?);
            assert_eq!((a.base, b.base), (base, base));
            assert_eq!(a.version, b.version);
            assert_ne!(base, Some(a.version));
            assert_eq!(a.timings.publications + b.timings.publications, 1);
            assert_eq!(a.timings.source_revision, b.timings.source_revision);
            assert_eq!(a.graph, b.graph);
            assert_eq!(a.outline, b.outline);
            assert!(a.calendar.is_none() && b.calendar.is_none());
            let reset = self.read(Some(foreign))?;
            self.check_reset(&reset)?;
            assert_eq!(reset.version, a.version);
            assert_eq!(reset.graph, a.graph);
            assert_eq!(a.graph[1].1.id, SHARED);
            assert_eq!(a.graph[1].1.prerequisites, deps);
            assert_eq!(a.outline, reset.outline[3..]);
            assert_eq!(a.outline[0].1.revision, revision.digest());
            base = Some(a.version);
        }
        let stale = self.read(Some(initial.version))?;
        self.check_reset(&stale)?;
        assert_eq!(Some(stale.version), base);
        assert_eq!(stale.graph, initial.graph);
        Ok(stale.version)
    }
}

fn together<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    let start = Barrier::new(2);
    thread::scope(|scope| {
        let left = scope.spawn(|| {
            start.wait();
            a()
        });
        start.wait();
        let right = b();
        (left.join().unwrap(), right)
    })
}

#[test]
fn independent_owners_isolate_reused_ids_and_replay_to_shared_readers() -> Result<()> {
    let (a, b) = (Partition::new(1, 2)?, Partition::new(2, 2)?);
    let (first, second) = (a.read(None)?, b.read(None)?);
    let (left, right) = together(
        || a.run_writer(&first, second.version),
        || b.run_writer(&second, first.version),
    );
    assert_ne!(left?, right?);
    Ok(())
}

#[test]
fn queued_command_shares_committed_and_external_changes_in_fifo_order() -> Result<()> {
    use mcbtodo_vault::WriteError;

    let p = Partition::new(1, 2)?;
    let root = p.root.path();
    let before = p.read(None)?;
    let active = Some((p.window, before.version));
    let revision = before.outline[3].1.revision.clone();
    let prerequisite = p.prerequisite;
    let external = root.join(format!("projects/local/units/{prerequisite}.md"));
    let content = fs::read_to_string(&external)?.replace("Vault 1", "Edited");
    fs::write(&external, content)?;
    let submit = || {
        let digest = revision.clone();
        p.service
            .submit_command(root, UTC, active, move |commands| {
                commands.try_set_work_unit_dependencies(SHARED, vec![prerequisite], &digest)
            })
    };
    let publication = submit()?;
    let stale = submit()?;
    let replay = p.service.submit_views(
        root,
        UTC,
        p.window,
        Some(before.version),
        CaptureMode::Verify,
    )?;
    let replay = replay.wait()??;
    assert!(matches!(
        stale.wait()?,
        Err(WriteError::StaleRevision { .. })
    ));
    let result = publication.wait()??;
    let patch = result.views().unwrap().unwrap();
    assert_eq!(patch.base, Some(before.version));
    assert_eq!(patch.version, replay.version);
    assert_eq!(patch.graph, replay.graph);
    assert_eq!(patch.outline, replay.outline);
    assert!(patch.graph[0].1.title.starts_with("Edited "));
    assert_eq!(patch.graph[1].1.prerequisites, [prerequisite]);
    assert_eq!(
        patch.outline[1].1.revision,
        result.feedback.revision.digest()
    );
    assert_eq!(result.writes.scans, 1);
    let t = &patch.timings;
    assert_eq!((t.publications, t.committed, t.external), (1, 1, 1));
    assert_eq!(
        (t.vault.scans, t.vault.reused_edits, t.vault.parsed),
        (0, 1, 0)
    );
    assert_eq!(replay.timings.writes.scans, 0);
    assert!(replay.timings.store_commit.is_none());
    p.check_reset(&p.read(None)?)?;
    Ok(())
}

#[test]
fn workflow_binds_current_project_under_one_writer_preflight() -> Result<()> {
    use mcbtodo_vault::WriteError;
    let p = Partition::new(1, 2)?;
    let root = p.root.path();
    let before = p.read(None)?;
    let project = before.outline[0].1.id;
    let task = Id::new_v4();
    let capture = |parent, title: &'static str| {
        p.service
            .submit_command(root, UTC, Some((p.window, before.version)), move |cmd| {
                cmd.try_capture_current_task(task, parent, title)
            })
    };
    assert!(matches!(
        capture(project, " ")?.wait()?,
        Err(WriteError::InvalidDocument(_))
    ));
    assert!(matches!(
        capture(SHARED, "New task")?.wait()?,
        Err(WriteError::ProjectNotFound { .. })
    ));

    let held = fs::File::open(root.join(".mcbtodo-vault.lock"))?;
    held.lock()?;
    let blocked = capture(project, "New task")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let waiter = thread::spawn(move || tx.send(blocked.wait()));
    let result = rx.recv_timeout(std::time::Duration::from_secs(2));
    held.unlock()?;
    waiter.join().unwrap().unwrap();
    assert!(matches!(result??, Err(WriteError::Storage(_))));

    let published = capture(project, "New task")?.wait()??;
    assert_eq!(published.feedback.id, task);
    assert_eq!(published.writes.scans, 1);
    let patch = published.views().unwrap().unwrap();
    assert!(
        patch
            .outline
            .iter()
            .any(|(_, item)| item.id == task && item.title == "New task")
    );
    p.check_reset(&p.read(None)?)?;
    Ok(())
}

#[test]
fn local_no_op_command_carries_external_edits_without_rescanning_afterwards() -> Result<()> {
    let mut p = Partition::new(1, 2)?;
    p.service = MerosWorkUnitGraph::local_incremental()?;
    let root = p.root.path();
    let before = p.read(None)?;
    let digest = before.outline[3].1.revision.clone();
    let path = root.join(format!("projects/local/units/{}.md", p.prerequisite));
    let old = fs::read_to_string(&path)?;
    fs::write(&path, old.replace("Vault 1", "Edited"))?;

    // The dependencies are already empty. Preflight still observed a title
    // change that has to be projected for this reader.
    let result = p
        .service
        .submit_command(root, UTC, Some((p.window, before.version)), move |cmd| {
            cmd.try_set_work_unit_dependencies(SHARED, vec![], &digest)
        })?
        .wait()??;
    let patch = result.views().unwrap().unwrap();
    assert_eq!(patch.base, Some(before.version));
    assert_eq!(patch.graph.len(), 1);
    assert!(patch.graph[0].1.title.starts_with("Edited "));
    let t = &patch.timings;
    assert_eq!((t.publications, t.committed, t.external), (0, 0, 1));
    assert_eq!(
        (t.vault.scans, t.vault.path_reads, t.vault.parsed),
        (0, 0, 0)
    );
    assert!(t.store_commit.is_none());

    // A later read can't reuse the no-op's write preflight.
    fs::write(&path, old)?;
    let next = p.service.views(
        root,
        UTC,
        p.window,
        Some(patch.version),
        CaptureMode::Committed,
    )?;
    assert_eq!(next.graph, before.graph[..1]);
    p.check_reset(&p.read(None)?)?;
    Ok(())
}

#[test]
fn queued_command_preserves_success_without_a_window_or_on_projection_failure() -> Result<()> {
    let p = Partition::new(1, 2)?;
    let root = p.root.path();
    let window = p.window;
    let event = Id::new_v4();
    let create = move |cmd: mcbtodo_application::VaultCommands| {
        cmd.try_create_all_day_event(event, window, "Schedule".into())
    };
    assert!(
        MerosWorkUnitGraph::snapshot()?
            .submit_command(root, UTC, None, create)
            .is_err()
    );
    let publication = p
        .service
        .submit_command(root, UTC, None, create)?
        .wait()??;
    assert_eq!(publication.feedback.id, event);
    assert_eq!(publication.writes.scans, 1);
    let Ok(mcbtodo_application::meros_graph::CommandUpdate::Reminders(snapshot)) =
        &publication.update
    else {
        panic!("expected a reminder snapshot without a calendar");
    };
    assert_eq!(snapshot.capture.scans, 0);
    assert!(snapshot.reminders.is_empty());
    let before = p.read(None)?;
    p.check_reset(&before)?;
    assert_eq!(before.timings.writes.scans, 0);
    assert!(before.calendar.unwrap().iter().any(|row| row.id == event));
    let invalid = DateSpan::new(window.start(), "2028-12-18".parse()?)?;
    let revision = before.outline[3].1.revision.clone();
    let published = p
        .service
        .submit_command(root, UTC, Some((invalid, before.version)), move |cmd| {
            cmd.try_set_deadline(SHARED, None, &revision)
        })?
        .wait()??;
    assert_eq!(published.feedback.id, SHARED);
    assert_eq!(published.writes.scans, 1);
    assert!(published.update.is_err());
    let reset = p.read(Some(before.version))?;
    p.check_reset(&reset)?;
    assert_eq!(
        reset.outline[3].1.revision,
        published.feedback.revision.digest()
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn one_publication_serves_five_readers_and_rejects_stale_writes() -> Result<()> {
    use std::sync::Arc;

    use mcbtodo_vault::{PlanChange, PlanEdit, WriteError};

    let p = Partition::new(1, 2)?;
    let root = p.root.path();
    let before = p.read(None)?;
    let base = Some(before.version);
    let edits = || {
        vec![
            PlanEdit {
                id: p.prerequisite,
                expected_revision: before.outline[2].1.revision.clone(),
                changes: vec![PlanChange::Deadline(None)],
            },
            PlanEdit {
                id: SHARED,
                expected_revision: before.outline[3].1.revision.clone(),
                changes: vec![PlanChange::DependsOn(vec![p.prerequisite])],
            },
        ]
    };

    // Snapshot-only workers must reject a write before admission.
    assert!(
        MerosWorkUnitGraph::snapshot()?
            .submit_plan(root, UTC, p.window, base, edits())
            .is_err()
    );
    let plan = p.service.submit_plan(root, UTC, p.window, base, edits())?;
    let invalid = p.service.submit_plan(root, UTC, p.window, base, edits())?;
    let replay = p
        .service
        .submit_views(root, UTC, p.window, base, CaptureMode::Verify)?;
    // Receiving in the opposite order must not reorder the work.
    let replay = replay.wait()??;
    assert!(matches!(
        invalid.wait()?,
        Err(WriteError::StaleRevision { .. })
    ));
    let published = plan.wait()??;
    assert_eq!(published.plan.documents.len(), 2);
    assert_eq!(published.plan.timings.graph_builds, 0);
    assert!(published.plan.timings.edge_edits > 0);
    let delta = published.views.as_ref().unwrap();
    assert_eq!((delta.base, delta.version), (base, replay.version));
    assert_eq!(delta.outline, replay.outline);
    assert_eq!(delta.graph, replay.graph);
    assert_eq!(replay.timings.store_commit, None);
    let t = &delta.timings;
    assert_eq!((t.publications, t.committed, t.writes.scans), (1, 2, 1));
    assert_eq!(
        (t.vault.scans, t.vault.parsed, t.vault.reused_edits),
        (0, 0, 2)
    );
    let (old, new) = t.store_commit.unwrap();
    assert_eq!(before.timings.store_commit.unwrap().1, old);
    assert_eq!(new, old + 1);
    thread::scope(|scope| {
        let readers = (0..5)
            .map(|i| {
                let receipt = Arc::clone(&published);
                scope.spawn(move || {
                    let views = receipt.views.as_ref().unwrap();
                    match i {
                        0 => assert!(views.graph[1].1.blocked),
                        1 => assert_eq!(views.calendar.as_ref().unwrap().len(), 1),
                        2 => assert!(views.reminders.as_ref().is_none_or(Vec::is_empty)),
                        3 => assert_eq!(views.outline.len(), 2),
                        _ => assert!(
                            views
                                .outline
                                .iter()
                                .any(|(_, row)| row.title.contains(&SHARED.to_string()))
                        ),
                    }
                    receipt
                })
            })
            .collect::<Vec<_>>();
        for reader in readers {
            assert!(Arc::ptr_eq(&published, &reader.join().unwrap()));
        }
    });
    p.check_reset(&p.read(None)?)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_invalid_projection_window_never_turns_publication_into_a_failed_write() -> Result<()> {
    use mcbtodo_vault::{PlanChange, PlanEdit, WriteError};
    let p = Partition::new(1, 2)?;
    let root = p.root.path();
    let before = p.read(None)?;
    let old = Some(before.version);
    let edit = || PlanEdit {
        id: SHARED,
        expected_revision: before.outline[3].1.revision.clone(),
        changes: vec![PlanChange::DependsOn(vec![p.prerequisite])],
    };
    let invalid = DateSpan::new(p.window.start(), "2028-12-18".parse()?)?;
    let receipt = p
        .service
        .submit_plan(root, UTC, invalid, old, vec![edit()])?
        .wait()??;
    assert_eq!(receipt.plan.documents.len(), 1);
    assert!(
        receipt
            .views
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("366 days")
    );
    let reset = p.read(old)?;
    p.check_reset(&reset)?;
    assert!(reset.graph[1].1.blocked);
    assert_eq!(
        reset.outline[3].1.revision,
        receipt.plan.documents[0].revision.digest()
    );
    assert!(matches!(
        p.service.commands(root, UTC).apply_plan(vec![edit()]),
        Err(WriteError::StaleRevision { .. })
    ));
    Ok(())
}

#[cfg(unix)] // Multi-file plans require directory sync.
#[test]
fn same_vault_read_racing_a_writer_is_atomic_or_retries_from_a_reset() -> Result<()> {
    use mcbtodo_vault::{PlanChange, PlanEdit, projection::codes};

    let partition = Partition::new(1, 2)?;
    let lock = fs::File::create(partition.root.path().join(".mcbtodo-vault.lock"))?;
    let before = partition.read(None)?;
    let base = Some(before.version);
    let commands = partition.service.commands(partition.root.path(), UTC);
    // Two documents affect different views in the same durable publication.
    // A new graph and an old calendar (or vice versa) would be a torn read.
    let plan = vec![
        PlanEdit {
            id: partition.prerequisite,
            expected_revision: before.outline[2].1.revision.clone(),
            changes: vec![PlanChange::Deadline(None)],
        },
        PlanEdit {
            id: SHARED,
            expected_revision: before.outline[3].1.revision.clone(),
            changes: vec![PlanChange::DependsOn(vec![partition.prerequisite])],
        },
    ];
    let (write, racing) = together(|| commands.apply_plan(plan), || partition.read(base));
    assert_eq!(write?.documents.len(), 2);
    let after = partition.read(base)?;
    assert_ne!(base, Some(after.version));
    match racing {
        Ok(read) if read.version == before.version => {
            assert_eq!(read.base, base);
            assert!(read.graph.is_empty() && read.outline.is_empty() && read.calendar.is_none());
            assert_eq!(after.base, base);
        }
        Ok(read) => {
            assert_eq!((read.base, after.base), (base, base));
            assert_eq!(read.version, after.version);
            assert_eq!(read.graph, after.graph);
            assert_eq!(read.outline, after.outline);
            assert_eq!(read.calendar, after.calendar);
        }
        Err(error) => {
            assert_eq!(error.code(), Some(codes::VAULT_LOCK_FAILED));
            partition.check_reset(&after)?;
        }
    }
    let full = partition.read(None)?;
    partition.check_reset(&full)?;
    assert_eq!(full.version, after.version);
    assert_eq!(after.graph, full.graph);
    if after.base.is_some() {
        assert_eq!(after.outline, full.outline[2..]);
    }
    assert_eq!(after.calendar, full.calendar);
    assert_eq!(before.calendar.unwrap().len(), 2);
    assert_eq!(full.calendar.unwrap().len(), 1);
    assert!(full.graph[1].1.blocked && !before.graph[1].1.blocked);

    // Force contention even if the racing read happened entirely before or
    // after publication. A failed capture invalidates the client's old base.
    lock.lock()?;
    let latest = Some(after.version);
    let blocked = partition.read(latest);
    assert!(Vault::load(partition.root.path(), UTC).is_err());
    drop(lock);
    assert_eq!(blocked.unwrap_err().code(), Some(codes::VAULT_LOCK_FAILED));
    let recovered = partition.read(latest)?;
    partition.check_reset(&recovered)?;
    assert_ne!(recovered.version, after.version);
    Ok(())
}

// One pair is one dependency write and committed read in each Vault. Keep
// setup and the complete independent verification outside the timed interval.
#[test]
#[ignore = "release timing experiment, emits CSV with --nocapture"]
fn measure_independent_partitions() -> Result<()> {
    use std::time::Instant;

    fn prepare(p: &Partition, pairs: usize) -> Result<impl FnOnce() -> Result<Id> + '_> {
        let root = p.root.path();
        let mut version = p.read(None)?.version;
        let mut revision = Vault::load(root, UTC)?.revision(SHARED).unwrap().clone();
        let commands = p.service.commands(root, UTC);
        Ok(move || {
            for i in 0..pairs {
                let deps = if i % 2 == 0 {
                    vec![p.prerequisite]
                } else {
                    vec![]
                };
                revision = commands
                    .set_work_unit_dependencies(SHARED, deps, revision)?
                    .revision;
                let delta =
                    p.service
                        .views(root, UTC, p.window, Some(version), CaptureMode::Committed)?;
                assert_eq!(delta.base, Some(version));
                assert_ne!(delta.version, version);
                assert_eq!(delta.graph.len(), 2);
                assert_eq!(delta.graph[1].1.id, SHARED);
                assert_eq!(delta.graph[1].1.blocked, i % 2 == 0);
                assert_eq!(delta.outline.len(), 1);
                assert_eq!(
                    (delta.timings.publications, delta.timings.committed),
                    (1, 1)
                );
                version = delta.version;
            }
            Ok(version)
        })
    }

    println!("units_per_partition,round,mode,two_partition_pairs,total_ns");
    for (units, pairs) in [(2, 48), (128, 12)] {
        let (a, b) = (Partition::new(1, units)?, Partition::new(2, units)?);
        // Warm up both modes once, then alternate which mode runs first.
        for round in 0..=12 {
            for parallel in [round % 2 == 0, round % 2 != 0] {
                let (left, right) = (prepare(&a, pairs)?, prepare(&b, pairs)?);
                let start = Instant::now();
                let (x, y) = if parallel {
                    together(left, right)
                } else {
                    (left(), right())
                };
                let ns = start.elapsed().as_nanos();
                for (p, version) in [(&a, x?), (&b, y?)] {
                    let full = p.read(None)?;
                    assert_eq!(full.version, version);
                    assert_eq!(full.graph.len(), units);
                    p.check_reset(&full)?;
                }
                if round > 0 {
                    let mode = if parallel { "parallel" } else { "sequential" };
                    println!("{units},{round},{mode},{pairs},{ns}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn daily_pages_survive_an_unrelated_projection_failure() -> Result<()> {
    use mcbtodo_application::meros_graph::{CommandUpdate, DailyRequest};
    use mcbtodo_domain::DailyQuery;
    let partition = Partition::new(1, 3)?;
    let request = |offset, version, published, active| {
        partition
            .service
            .submit_daily(
                partition.root.path(),
                UTC,
                CaptureMode::Verify,
                DailyRequest {
                    query: DailyQuery::Next,
                    limit: 1,
                    offset,
                    version,
                },
                published,
                active,
            )?
            .wait()?
    };
    let invalid = DateSpan::new(partition.window.start(), "2028-01-01".parse()?)?;
    let first = request(0, None, None, Some((invalid, Id::new_v4())))?;
    assert!(matches!(
        first.subscribers,
        Some(CommandUpdate::Reminders(_))
    ));
    let page = first.page?;
    assert_eq!(page.total, 3);
    let next = request(1, Some(page.version), Some(first.source_revision), None)?;
    assert!(next.subscribers.is_none());
    assert_eq!(next.page?.next_offset, Some(2));
    partition.check_reset(&partition.read(None)?)?;
    Ok(())
}

#[test]
fn daily_batch_shares_one_capture_and_an_immutable_detail_version() -> Result<()> {
    use mcbtodo_application::meros_graph::{DailyError, DailyRequest};
    use mcbtodo_domain::{DailyBatchKind, DailyQuery, DailyResult};
    let watch = || CaptureMode::Watch(mcbtodo_vault::WatchChange::Paths(Default::default()));
    let partition = Partition::new(1, 104)?;
    let root = partition.root.path();
    let vault = Vault::load(root, UTC)?;
    let deps: Vec<_> = vault
        .work_units()
        .map(|unit| unit.data.id)
        .filter(|&id| id != SHARED)
        .collect();
    partition
        .service
        .commands(root, UTC)
        .set_work_unit_dependencies(SHARED, deps, vault.revision(SHARED).unwrap().clone())?;
    let request = |mode, query, offset, version, published| {
        partition
            .service
            .submit_daily(
                root,
                UTC,
                mode,
                DailyRequest {
                    query,
                    limit: 100,
                    offset,
                    version,
                },
                published,
                None,
            )?
            .wait()?
    };
    let batch = |kind, offset| DailyQuery::Batch {
        kind,
        targets: vec![
            SHARED.to_string(),
            format!("Vault 1 unit {SHARED}"),
            partition.prerequisite.to_string(),
        ],
        offset,
        limit: 50,
    };
    let first = request(
        CaptureMode::Verify,
        batch(DailyBatchKind::Show, 0),
        0,
        None,
        None,
    )?;
    assert_eq!(first.capture.scans, 1);
    let published = Some(first.source_revision);
    let page = first.page?;
    let version = Some(page.version);
    assert_eq!((page.total, page.next_offset), (3, None));
    let wide = DailyQuery::Batch {
        kind: DailyBatchKind::Show,
        targets: vec![SHARED.to_string(); 12],
        offset: 0,
        limit: 100,
    };
    let head = request(watch(), wide.clone(), 0, version, published)?.page?;
    let cursor = head.next_offset.expect("bounded relation budget");
    assert_eq!(head.data.rows(), cursor as usize);
    let tail = request(watch(), wide, cursor, version, published)?.page?;
    assert_eq!(
        (tail.data.rows() + head.data.rows(), tail.next_offset),
        (12, None)
    );
    let DailyResult::Batch { pages } = page.data else {
        unreachable!()
    };
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0], pages[1]);
    assert_eq!(pages[0].version, page.version);
    assert_eq!((pages[0].total, pages[0].next_offset), (103, Some(50)));
    let single = request(
        watch(),
        DailyQuery::Show {
            target: SHARED.to_string(),
        },
        0,
        version,
        published,
    )?
    .page?;
    let DailyResult::Show {
        revision,
        prerequisites,
        ..
    } = single.data
    else {
        unreachable!()
    };
    let DailyResult::Show {
        revision: batch_revision,
        prerequisites: batch_deps,
        ..
    } = &pages[0].data
    else {
        unreachable!()
    };
    assert_eq!(batch_revision, &revision);
    assert_eq!(batch_deps, &prerequisites[..50]);
    let next = request(
        watch(),
        batch(DailyBatchKind::Show, 0),
        2,
        version,
        published,
    )?;
    assert_eq!((next.capture.scans, next.capture.parsed), (0, 0));
    assert!(next.subscribers.is_none());
    let next = next.page?;
    assert_eq!((next.next_offset, next.data.rows()), (None, 1));
    let skinny = request(
        watch(),
        batch(DailyBatchKind::Summary, 0),
        0,
        version,
        published,
    )?
    .page?;
    assert_eq!((skinny.next_offset, skinny.data.rows()), (None, 3));
    let why = request(
        watch(),
        batch(DailyBatchKind::Why, 0),
        0,
        version,
        published,
    )?
    .page?;
    let DailyResult::Batch { pages } = why.data else {
        unreachable!()
    };
    assert_eq!(pages[0].total, 103);
    assert!(matches!(&pages[0].data, DailyResult::Why { blockers, .. } if blockers == batch_deps));
    let id_page = request(
        watch(),
        DailyQuery::WhyIds {
            target: SHARED.to_string(),
        },
        0,
        version,
        published,
    )?
    .page?;
    assert_eq!(id_page.next_offset, Some(100));
    assert_eq!(
        id_page.data,
        DailyResult::WhyIds {
            target: SHARED,
            ids: prerequisites.iter().map(|item| item.id).collect(),
        }
    );
    let error = request(
        watch(),
        batch(DailyBatchKind::Why, 100),
        0,
        version,
        published,
    )?
    .page
    .unwrap_err();
    assert!(matches!(error, DailyError::Target { position: 3, .. }));
    let path = root.join(format!("projects/local/units/{SHARED}.md"));
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("Vault 1 unit", "Renamed"),
    )?;
    let stale = request(
        CaptureMode::Verify,
        batch(DailyBatchKind::Show, 0),
        2,
        version,
        published,
    )?;
    assert!(matches!(stale.page, Err(DailyError::Stale)));
    assert!(stale.subscribers.is_some());
    Ok(())
}

#[test]
fn daily_ready_ids_seek_is_optional_and_scoped_to_one_version() -> Result<()> {
    use mcbtodo_application::meros_graph::{DailyError, DailyRequest};
    use mcbtodo_domain::{DailyQuery, DailyResult};
    let partition = Partition::new(1, 2051)?;
    let root = partition.root.path();
    let request = |offset, limit, version, mode| {
        partition
            .service
            .submit_daily(
                root,
                UTC,
                mode,
                DailyRequest {
                    query: DailyQuery::NextIds,
                    limit,
                    offset,
                    version,
                },
                None,
                None,
            )?
            .wait()?
    };
    let watch = || CaptureMode::Watch(mcbtodo_vault::WatchChange::Paths(Default::default()));
    let first = request(0, 1500, None, CaptureMode::Verify)?.page?;
    let version = Some(first.version);
    assert_eq!((first.total, first.next_offset), (2051, Some(1500)));
    let DailyResult::NextIds { mut ids } = first.data else {
        unreachable!()
    };
    let tail = request(1500, 1500, version, watch())?.page?;
    assert_eq!((tail.next_offset, tail.data.rows()), (None, 551));
    let DailyResult::NextIds { ids: last } = tail.data else {
        unreachable!()
    };
    ids.extend(last);
    let vault = Vault::load(root, UTC)?;
    assert!(
        ids.iter()
            .copied()
            .eq(vault.task_graph().actionable_units())
    );
    assert!(matches!(
        request(0, 1501, version, watch())?.page,
        Err(DailyError::Invalid(_))
    ));
    let random = request(5, 10, version, watch())?.page?;
    assert_eq!(
        random.data,
        DailyResult::NextIds {
            ids: ids[5..15].to_vec()
        }
    );
    // Remove the first key. Continuing at rank 15 in the new version
    // must not seek directly after the old rank 14 key.
    let path = root.join(format!("projects/local/units/{}.md", ids[0]));
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("status: todo", "status: cancelled"),
    )?;
    assert!(matches!(
        request(15, 1, version, CaptureMode::Verify)?.page,
        Err(DailyError::Stale)
    ));
    // Pin the new version without first overwriting the cached UUID cursor.
    let refreshed = partition
        .service
        .submit_daily(
            root,
            UTC,
            watch(),
            DailyRequest {
                query: DailyQuery::Next,
                limit: 1,
                offset: 0,
                version: None,
            },
            None,
            None,
        )?
        .wait()??
        .page?;
    assert_eq!(refreshed.total, 2050);
    let random = request(15, 1, Some(refreshed.version), watch())?.page?;
    assert_eq!(random.data, DailyResult::NextIds { ids: vec![ids[16]] });
    Ok(())
}

#[test]
fn a_still_blocked_unit_reports_only_its_remaining_prerequisites() -> Result<()> {
    use mcbtodo_application::work_unit_completion_context;
    use mcbtodo_domain::WorkItemReadiness;

    let p = Partition::new(1, 3)?;
    let remaining = Id::from_u128(1002);
    let commands = p.service.commands(p.root.path(), UTC);
    let before = Vault::load(p.root.path(), UTC)?;
    commands.set_work_unit_dependencies(
        SHARED,
        vec![p.prerequisite, remaining],
        before.revision(SHARED).unwrap().clone(),
    )?;
    let first = p.read(None)?;
    let vault = Vault::load(p.root.path(), UTC)?;
    commands.complete_work_unit(
        work_unit_completion_context(&vault, p.prerequisite).unwrap(),
        &[],
        |_, _| Ok(()),
    )?;
    let update = p.read(Some(first.version))?;
    assert_eq!(update.base, Some(first.version));
    let (_, row) = update
        .outline
        .iter()
        .find(|(_, row)| row.id == SHARED)
        .expect("the remaining blockers changed");
    assert!(row.blocked);
    assert_eq!(
        row.work_item.as_ref().unwrap().readiness,
        WorkItemReadiness::Blocked {
            prerequisite_ids: vec![remaining]
        }
    );
    Ok(())
}

#[test]
fn shared_blockers_withdraw_only_after_the_last_edge_and_cancel_between_reads() -> Result<()> {
    let p = Partition::new(1, 3)?;
    let root = p.root.path();
    let target = SHARED;
    let other = Id::from_u128(1002);
    let commands = p.service.commands(root, UTC);
    let mut revision = Vault::load(root, UTC)?.revision(target).unwrap().clone();
    let first = p.read(None)?;
    let mut version = first.version;
    let mut write = |deps| -> Result<()> {
        revision = commands
            .set_work_unit_dependencies(target, deps, revision.clone())?
            .revision;
        Ok(())
    };
    use mcbtodo_application::meros_graph::DailyRequest;
    use mcbtodo_domain::{DailyQuery, DailyResult};
    for (deps, changed_edges, flips) in [
        (vec![p.prerequisite, other], 2, 1),
        (vec![p.prerequisite], 1, 0),
        (vec![other], 2, 0),
        (vec![], 1, 1),
    ] {
        write(deps.clone())?;
        let delta = p.read(Some(version))?;
        assert_eq!(delta.base, Some(version));
        assert_eq!(delta.timings.blocked_rechecks, flips);
        assert_eq!(delta.timings.trusted_edges, Some(changed_edges));
        assert_eq!(delta.graph.len(), changed_edges + 1);
        let row = &delta
            .graph
            .iter()
            .find(|(_, node)| node.id == target)
            .unwrap()
            .1;
        assert_eq!(row.blocked, !deps.is_empty());
        assert_eq!(row.prerequisites, deps);
        let replay = p.read(Some(version))?;
        assert_eq!(replay.graph, delta.graph);
        assert_eq!(replay.version, delta.version);
        assert_eq!(replay.timings.store_commit, None);
        version = delta.version;
        let page = p
            .service
            .submit_daily(
                root,
                UTC,
                CaptureMode::Verify,
                DailyRequest {
                    query: DailyQuery::WhyIds {
                        target: target.to_string(),
                    },
                    limit: 100,
                    offset: 0,
                    version: None,
                },
                None,
                None,
            )?
            .wait()??
            .page?;
        assert_eq!(page.data, DailyResult::WhyIds { target, ids: deps });
    }
    // Two committed publications, one final observation. Do not transiently
    // block target or manufacture a new relation or store revision.
    write(vec![p.prerequisite])?;
    write(vec![])?;
    let delta = p.read(Some(version))?;
    assert_eq!(delta.timings.publications, 2);
    assert_eq!(delta.timings.trusted_edges, Some(0));
    assert_eq!(delta.timings.store_commit, None);
    assert!(delta.graph.is_empty() && delta.graph_state.is_empty());
    let stale = p.read(Some(first.version))?;
    p.check_reset(&stale)?;
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn dropped_runtime_reply_can_be_retried_across_owner_restart() -> Result<()> {
    use mcbtodo_application::workspace::Workspace;
    use mcbtodo_domain::workspace::{Action, Request};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("项目 Research");
    let mut db = Workspace::create(&root, "Research")?;
    let home = db.head().root;
    let ids = [Id::from_u128(42), Id::from_u128(43), Id::from_u128(44)];
    db.submit(&Request {
        base: db.head().clone(),
        request_id: Id::new_v4(),
        actions: (0..3)
            .map(|i| Action::Add {
                id: ids[i],
                home,
                title: format!("Work {i}"),
                requires: if i > 0 { vec![ids[i - 1]] } else { vec![] },
            })
            .collect(),
    })?;
    let request = Request {
        base: db.head().clone(),
        request_id: Id::new_v4(),
        actions: vec![Action::Done {
            items: vec![ids[1], ids[0], ids[1]],
        }],
    };
    let owner = mcbtodo_application::workspace::serve(db, 2)?;
    assert!(Workspace::open(&root).is_err());
    let lost = request.clone();
    drop(owner.submit(move |db| db.submit(&lost))?);
    owner.shutdown()?;
    let db = Workspace::open(&root)?;
    let expected = db.receipt(request.request_id)?.unwrap();
    assert_eq!(expected.completed, ids[..2]);
    assert_eq!(expected.unlocked, ids[2..]);
    assert_eq!(expected.cursor.seq, 2);
    let owner = mcbtodo_application::workspace::serve(db, 2)?;
    let retry = request.clone();
    let a = owner.submit(move |db| db.submit(&retry))?;
    let b = owner.submit(move |db| db.submit(&request))?;
    assert_eq!(a.wait()??, expected);
    assert_eq!(b.wait()??, expected);
    let undo = Request {
        base: expected.cursor,
        request_id: Id::new_v4(),
        actions: vec![Action::Undo {
            commit: expected.commit.unwrap(),
        }],
    };
    assert_eq!(
        owner.execute(move |db| db.submit(&undo))??.reopened,
        [ids[1], ids[0]]
    );
    owner.shutdown()?;
    let image = Workspace::open(&root)?.snapshot()?;
    assert_eq!(image.cursor.seq, 3);
    assert_eq!(image.events.len(), 4);
    Ok(())
}
