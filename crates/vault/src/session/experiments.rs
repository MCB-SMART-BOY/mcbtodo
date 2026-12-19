//! Same publication API, fixture and checks across all preflight strategies.
use super::*;
use crate::{PlanChange, PlanEdit, VaultStore, WatchChange, watch::Checks};
use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_domain::time::Deadline;
use std::{env, fs};

pub(super) fn fixture(root: &Path, units: usize, per_project: usize) -> Result<()> {
    projection::initialize_vault_id(root)?;
    for index in 0..units.div_ceil(per_project) {
        let path = root.join(format!("projects/p{index}"));
        fs::create_dir_all(path.join("tasks"))?;
        fs::create_dir_all(path.join("units"))?;
        let project = Id::from_u128(u128::MAX - 2 * index as u128);
        let task = Id::from_u128(project.as_u128() - 1);
        fs::write(
            path.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project {index}\n"),
        )?;
        fs::write(
            path.join("tasks/task.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {project}\n---\n# Task\n"
            ),
        )?;
        let offset = index * per_project;
        for n in offset + 1..=units.min(offset + per_project) {
            let id = Id::from_u128(n as u128);
            let deps = if n == offset + 1 {
                String::new()
            } else {
                Id::from_u128((offset + (n - offset) / 2) as u128).to_string()
            };
            fs::write(
                path.join(format!("units/{n}.md")),
                format!(
                    "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\ndeadline: null\ndepends_on: [{deps}]\n---\n# Unit {n}\n"
                ),
            )?;
        }
    }
    Ok(())
}

fn policy(checks: Checks) -> VaultSession {
    VaultSession {
        local: Some(checks),
        ..VaultSession::default()
    }
}

const A: &str = "projects/p0/units/1.md";
const B: &str = "projects/p0/units/2.md";

fn verify(root: &Path, v: &Vault) -> Result<()> {
    let fresh = Vault::load(root, UTC)?;
    ensure!(v.has_same_documents(&fresh), "diverged from fresh Vault");
    assert_eq!(v.task_graph().order(), fresh.task_graph().order());
    assert!(v.task_graph().edges().eq(fresh.task_graph().edges()));
    Ok(())
}

fn ns(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

#[test]
#[ignore = "Linux release experiment, emits JSON lines"]
fn capture_cost() -> Result<()> {
    let sizes = env::var("MCBTODO_CAPTURE_SIZES").unwrap_or_else(|_| "128,1024,10000".into());
    let samples: usize = env::var("MCBTODO_CAPTURE_SAMPLES")
        .unwrap_or_else(|_| "12".into())
        .parse()?;
    let rounds: usize = env::var("MCBTODO_CAPTURE_ROUNDS")
        .unwrap_or_else(|_| "2".into())
        .parse()?;
    ensure!(samples >= 2 && samples.is_multiple_of(2) && rounds > 0);
    for size in sizes.split(',') {
        let units: usize = size.parse()?;
        ensure!(units >= 2);
        for width in [units, 256]
            .into_iter()
            .take(if units > 256 { 2 } else { 1 })
        {
            let tmp = tempfile::tempdir()?;
            let root = tmp.path().canonicalize()?;
            fixture(&root, units, width)?;
            let target = root.join(A);
            let outside = root.join(format!(
                "projects/p{}/units/{units}.md",
                (units - 1) / width
            ));
            let before = fs::read_to_string(&outside)?;
            let after = before.replace("# Unit ", "# Edit ");
            let mut variants = vec![
                ("metadata", Checks::Metadata, false),
                ("dirty", Checks::Managed, false),
                ("directory", Checks::Directories, false),
                ("record_dirty", Checks::Managed, true),
                ("open", Checks::Open, false),
                ("record_open", Checks::Open, true),
            ];
            if let Ok(filter) = env::var("MCBTODO_CAPTURE_VARIANTS") {
                variants.retain(|&(name, _, _)| filter.split(',').any(|v| v == name));
                ensure!(!variants.is_empty(), "no matching variants");
            }
            for round in 0..rounds {
                if round > 0 {
                    variants.reverse();
                }
                for &(variant, checks, persist) in &variants {
                    let state = tempfile::tempdir()?;
                    let mut log = if persist {
                        Some(super::record::RecordLog::create(state.path(), &root)?)
                    } else {
                        None
                    };
                    let session = policy(checks);
                    let initial = session.observe_local(&root, UTC, CaptureMode::Verify)?;
                    let id = Id::from_u128(1);
                    let mut digest = initial.vault.revision(id).unwrap().digest();
                    ensure!(initial.vault.deadline(id) == Some(None));
                    println!(
                        "{}",
                        serde_json::json!({"kind":"cold","units":units,"width":width,"variant":variant,
                        "round":round,"ns":initial.capture_ns,"timings":initial.timings})
                    );
                    drop(initial);
                    let other = Id::from_u128(units as u128);
                    for step in 0..samples + 2 {
                        let mut cases = ["write", "inplace", "rename"];
                        // Alternate the position of the pure write. Never invert edit order.
                        if step % 2 == 1 {
                            cases.rotate_left(1);
                        }
                        for (offset, case) in cases.into_iter().enumerate() {
                            // Keep in-place and rename cases equally expensive by changing bytes each time.
                            let edit = if case == "inplace" { &after } else { &before };
                            match case {
                                "inplace" => fs::write(&outside, edit)?,
                                "rename" => {
                                    let temp = outside.with_extension("tmp");
                                    fs::write(&temp, edit)?;
                                    fs::rename(temp, &outside)?;
                                }
                                _ => (),
                            }
                            let deadline =
                                ((3 * step + offset) % 2 == 0).then_some(Deadline::Date {
                                    value: "2027-01-01".parse()?,
                                });
                            let edits = vec![PlanEdit {
                                id,
                                expected_revision: digest,
                                changes: vec![PlanChange::Deadline(deadline)],
                            }];
                            let start = Instant::now();
                            let mut intent = 0;
                            let mut commit = 0;
                            if let Some(log) = &mut log {
                                log.begin(&target)?;
                                intent = ns(start);
                            }
                            let publication = session.publish_plan(&root, UTC, edits)?;
                            let plan = publication.plan;
                            let observation = publication.observation?;
                            let revision = &plan.documents[0].revision;
                            if let Some(log) = &mut log {
                                let t = Instant::now();
                                log.commit(&target, revision.source_bytes().as_bytes())?;
                                commit = ns(t);
                            }
                            let elapsed = ns(start);
                            let counters = session.take_write_timings();
                            digest = revision.digest();
                            assert_eq!(observation.vault.deadline(id), Some(deadline));
                            assert_eq!(plan.timings.candidates, 1);
                            assert_eq!(
                                observation.vault.revision(other).unwrap().source_bytes(),
                                fs::read_to_string(&outside)?
                            );
                            if step >= 2 {
                                println!(
                                    "{}",
                                    serde_json::json!({"kind":"write","units":units,"width":width,"case":case,
                                  "round":round,"sample":step-2,"variant":variant,"ns":elapsed,"intent_ns":intent,"commit_ns":commit,
                                  "plan":plan.timings,"writes":counters,"capture_ns":observation.capture_ns,"capture":observation.timings,
                                  "external":observation.changes.external,"committed":observation.changes.committed})
                                );
                            }
                            if step == samples + 1 && offset == 2 {
                                verify(&root, &observation.vault)?;
                            }
                        }
                    }
                    assert_eq!(fs::read_to_string(&outside)?, before);
                    if let Some(log) = &log {
                        assert_eq!(log.check()?, "recorded_paths_match");
                        let bytes =
                            fs::read_dir(state.path())?.try_fold(0u64, |total, entry| {
                                Ok::<_, std::io::Error>(total + entry?.metadata()?.len())
                            })?;
                        println!(
                            "{}",
                            serde_json::json!({"kind":"storage","units":units,"width":width,"variant":variant,"round":round,"edits":(samples+2)*3,"bytes":bytes})
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn pause_for_timestamp() {
    // Avoid mistaking two writes in one coarse filesystem tick for evidence.
    std::thread::sleep(std::time::Duration::from_millis(12));
}

fn lose_private_batch(session: &VaultSession) -> bool {
    // can_replay() consumes hints and reports busy watchers as unavailable.
    // Simulate loss on the cursor itself before any read can queue a hint.
    let mut state = session.state.lock().unwrap();
    let Some(cursor) = &mut state.preflight else {
        return false;
    };
    cursor.discard_events();
    true
}

fn tomorrow() -> Deadline {
    Deadline::Date {
        value: "2027-01-01".parse().unwrap(),
    }
}

#[test]
fn lost_events_and_audit() -> Result<()> {
    for checks in [
        Checks::Open,
        Checks::Metadata,
        Checks::Managed,
        Checks::Directories,
    ] {
        for case in ["add", "move", "overwrite", "inplace", "delete"] {
            let tmp = tempfile::tempdir()?;
            let root = tmp.path().canonicalize()?;
            fixture(&root, 2, 2)?;
            let session = policy(checks);
            drop(session.observe_local(&root, UTC, CaptureMode::Verify)?);
            let path = root.join(B);
            let dst = path.with_file_name("new.md");
            let text = fs::read_to_string(&path)?;
            let mtime = fs::metadata(&path)?.modified()?;
            pause_for_timestamp();
            match case {
                "add" => fs::write(
                    &dst,
                    text.replace(&Id::from_u128(2).to_string(), &Id::from_u128(3).to_string()),
                )?,
                "move" => fs::rename(&path, dst)?,
                "delete" => fs::remove_file(&path)?,
                _ => {
                    let target = if case == "inplace" { &path } else { &dst };
                    fs::write(target, text.replace("# Unit", "# Edit"))?;
                    fs::File::options()
                        .write(true)
                        .open(target)?
                        .set_modified(mtime)?;
                    if case == "overwrite" {
                        fs::rename(dst, &path)?;
                    }
                }
            }
            if !lose_private_batch(&session) {
                continue;
            }
            let store = VaultStore::new(&root, UTC).with_session(session.clone());
            store.set_current_deadline(Id::from_u128(1), Some(tomorrow()))?;
            let observed = session.observe_local(&root, UTC, CaptureMode::Committed)?;
            let fresh = Vault::load(&root, UTC)?;
            let caught = observed.vault.has_same_documents(&fresh);
            if checks == Checks::Open {
                assert!(caught, "{case}");
                verify(&root, &observed.vault)?;
            }
            drop(observed);
            let audit = session.observe_local(&root, UTC, CaptureMode::Verify)?;
            verify(&root, &audit.vault)?;
            println!(
                "{}",
                serde_json::json!({"kind":"loss","variant":format!("{checks:?}"),"case":case,"caught":caught,"audit_scans":audit.timings.scans,"audit_ns":audit.capture_ns})
            );
            drop(audit);
            store.set_current_deadline(Id::from_u128(1), None)?;
            verify(
                &root,
                &session
                    .observe_local(&root, UTC, CaptureMode::Committed)?
                    .vault,
            )?;
        }
    }
    Ok(())
}

#[test]
fn lost_addition_in_empty_directory_invalidates_preflight() -> Result<()> {
    for name in ["notes/bad.MD", "calendar"] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fixture(&root, 2, 2)?;
        fs::create_dir(root.join("notes"))?;
        let session = VaultSession::local_incremental();
        drop(session.observe_local(&root, UTC, CaptureMode::Verify)?);
        let original = fs::read(root.join(A))?;
        pause_for_timestamp();
        fs::write(root.join(name), &original)?;
        lose_private_batch(&session);
        let store = VaultStore::new(&root, UTC).with_session(session.clone());
        assert!(
            store
                .set_current_deadline(Id::from_u128(1), Some(tomorrow()))
                .is_err()
        );
        assert!(!session.can_replay());
        assert_eq!(fs::read(root.join(A))?, original);
    }
    Ok(())
}

#[test]
fn managed_still_checks_revisions_even_after_loss() -> Result<()> {
    for lose in [true, false] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fixture(&root, 2, 2)?;
        let session = VaultSession::managed();
        let id = Id::from_u128(1);
        let digest = session
            .observe_local(&root, UTC, CaptureMode::Verify)?
            .vault
            .revision(id)
            .unwrap()
            .digest();
        let external = fs::read_to_string(root.join(A))?.replace("# Unit", "# Edit");
        fs::write(root.join(A), &external)?;
        if lose {
            lose_private_batch(&session);
        }
        let edits = vec![PlanEdit {
            id,
            expected_revision: digest,
            changes: vec![PlanChange::Deadline(Some(tomorrow()))],
        }];
        assert!(session.publish_plan(&root, UTC, edits).is_err());
        assert_eq!(fs::read_to_string(root.join(A))?, external);
        verify(
            &root,
            &session
                .observe_local(&root, UTC, CaptureMode::Verify)?
                .vault,
        )?;
    }
    Ok(())
}

#[test]
fn private_barrier_retains_changes_and_rescans_on_gaps() -> Result<()> {
    for session in [VaultSession::managed(), VaultSession::local_incremental()] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fixture(&root, 2, 2)?;
        drop(session.observe_local(&root, UTC, CaptureMode::Verify)?);
        let supported = session.can_replay();
        fs::write(
            root.join(B),
            fs::read_to_string(root.join(B))?.replace("# Unit", "# Edit"),
        )?;
        assert!(!session.can_replay());
        assert!(!session.can_replay());
        let observed = session.observe_local(
            &root,
            UTC,
            CaptureMode::Watch(WatchChange::Paths(Default::default())),
        )?;
        verify(&root, &observed.vault)?;
        if supported {
            assert_eq!(observed.timings.path_reads, 1);
        }
        let audit = session.observe_local(&root, UTC, CaptureMode::Watch(WatchChange::Rescan))?;
        assert!(audit.timings.scans > 0);
        verify(&root, &audit.vault)?;
    }
    Ok(())
}

#[test]
#[ignore = "fill real Linux queue using alternating MODIFY events"]
fn overflow_rebuild() -> Result<()> {
    use std::io::Write;
    let limit: usize = fs::read_to_string("/proc/sys/fs/inotify/max_queued_events")?
        .trim()
        .parse()?;
    ensure!((1..=1_000_000).contains(&limit));
    for checks in [Checks::Managed, Checks::Open] {
        for read_first in [true, false] {
            let tmp = tempfile::tempdir()?;
            let root = tmp.path().canonicalize()?;
            fixture(&root, 2, 2)?;
            let mut left = fs::File::create(root.join("left"))?;
            let mut right = fs::File::create(root.join("right"))?;
            let watcher = crate::VaultWatcher::new(&root)?;
            let session = policy(checks).with_watcher(Some(watcher));
            drop(session.observe_local(&root, UTC, CaptureMode::Verify)?);
            ensure!(session.can_replay());
            // The production cursor can hit its 4096-event cap first. An
            // independent descriptor verifies the actual kernel overflow marker.
            use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
            let observer = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
            inotify::add_watch(&observer, &root, WatchFlags::MODIFY)?;
            for _ in 0..=limit / 2 {
                left.write_all(b"x")?;
                right.write_all(b"x")?;
            }
            fs::write(
                root.join(B),
                fs::read_to_string(root.join(B))?.replace("# Unit", "# Edit"),
            )?;
            let mut buffer = [std::mem::MaybeUninit::uninit(); 8192];
            let mut reader = inotify::Reader::new(&observer, &mut buffer);
            let mut events = 0;
            loop {
                let event = reader.next()?;
                if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                    break;
                }
                events += 1;
            }
            if read_first {
                let observed = session.observe_local(&root, UTC, CaptureMode::Incremental)?;
                verify(&root, &observed.vault)?;
                ensure!(observed.timings.scans > 0 && observed.changes.external == 1);
                let source = observed.changes.revision;
                let source_capture = observed.timings;
                let source_capture_ns = observed.capture_ns;
                drop(observed.vault);
                let again = session.observe_local(&root, UTC, CaptureMode::Incremental)?;
                ensure!(
                    again.changes.revision == source
                        && again.timings.scans == 0
                        && again.timings.path_reads == 0
                );
                println!(
                    "{}",
                    serde_json::json!({"kind":"overflow-read","variant":format!("{checks:?}"),"limit":limit,"before_overflow":events,"capture_ns":source_capture_ns,"capture":source_capture,"repeat":again.timings})
                );
                continue;
            }
            let store = VaultStore::new(&root, UTC).with_session(session.clone());
            store.set_current_deadline(Id::from_u128(1), Some(tomorrow()))?;
            let evidence = session.take_write_timings();
            assert!(evidence.scans > 0 && evidence.incremental_checks == 0);
            let observed = session.observe_local(&root, UTC, CaptureMode::Committed)?;
            verify(&root, &observed.vault)?;
            println!(
                "{}",
                serde_json::json!({"kind":"overflow","variant":format!("{checks:?}"),"limit":limit,"before_overflow":events,"writes":evidence})
            );
        }
    }
    Ok(())
}

#[test]
fn full_audit_disarms_an_incomplete_inventory() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    fixture(&root, 2, 2)?;
    // A writer that predates the first scan can close after the watch is armed.
    let late_close = fs::OpenOptions::new().append(true).open(root.join(B))?;
    let session = VaultSession::local_incremental();
    drop(session.observe_local(&root, UTC, CaptureMode::Verify)?);
    drop(late_close);
    let added = root.join(B).with_file_name("added.md");
    fs::rename(root.join(B), &added)?;
    if lose_private_batch(&session) {
        let state = session.state.lock().unwrap();
        let cursor = state.preflight.as_ref().unwrap();
        assert!(cursor.covers(&root.join(B)));
        assert!(!cursor.covers(&added));
    }
    let audit = session.observe_local(&root, UTC, CaptureMode::Verify)?;
    verify(&root, &audit.vault)?;
    drop(audit);
    assert!(!session.can_replay());
    fs::write(
        &added,
        fs::read_to_string(&added)?.replace("# Unit", "# Edit"),
    )?;
    let store = VaultStore::new(&root, UTC).with_session(session.clone());
    store.set_current_deadline(Id::from_u128(1), Some(tomorrow()))?;
    assert_eq!(session.take_write_timings().scans, 1);
    verify(
        &root,
        &session
            .observe_local(&root, UTC, CaptureMode::Committed)?
            .vault,
    )
}
