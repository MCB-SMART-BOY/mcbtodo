//! Real publication via the resident command owner, including the first
//! subscriber response. Separate replay and cold checks stay outside total_ns.
use super::workloads::support::Partition;
use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_application::MerosWorkUnitGraph;
use mcbtodo_domain::{Id, WorkUnitStatus, time::Deadline};
use mcbtodo_vault::{CaptureMode, PlanChange, PlanEdit, Vault, VaultStore};
use serde_json::json;
use std::{fs, time::Instant};

const PROJECTS: usize = 4;
const SIZE: usize = 512;
const SAMPLES: usize = 7;

pub(super) fn run() -> Result<()> {
    for (n, dirs) in [(1, 1), (4, 1), (16, 1), (16, 4)] {
        for action in ["plan", "batch", "single"] {
            if action == "single" && n != 1 {
                continue;
            }
            for managed in [false, true] {
                measure(action, n, dirs, managed, false)?;
                if action == "single" {
                    measure(action, n, dirs, managed, true)?;
                }
            }
        }
    }
    Ok(())
}

fn id(i: usize) -> Id {
    Id::from_u128(i as u128)
}

// Round-robin membership. The same payload, project count and number of
// untouched documents apply to all edits within one fixture.
fn fixture(managed: bool, history: Option<&std::path::Path>) -> Result<Partition> {
    let mut session = if managed {
        mcbtodo_vault::VaultSession::managed()
    } else {
        mcbtodo_vault::VaultSession::local_incremental()
    };
    if let Some(dir) = history {
        session = session.with_history(dir.to_owned());
    }
    let graph = MerosWorkUnitGraph::start_live(session)?;
    let p = Partition::with_dependencies(0, SIZE, graph, |_| String::new())?;
    let projects = p.dir.path().join("projects");
    for d in 1..PROJECTS {
        let dir = projects.join(format!("test{d}"));
        fs::create_dir_all(dir.join("tasks"))?;
        fs::create_dir_all(dir.join("units"))?;
        let move_ids = |name: &str| -> Result<()> {
            let from = projects.join("test").join(name);
            let text = fs::read_to_string(&from)?
                .replace(&id(100_000).to_string(), &id(100_000 + 2 * d).to_string())
                .replace(&id(100_001).to_string(), &id(100_001 + 2 * d).to_string());
            fs::write(dir.join(name), text)?;
            if name.starts_with("units/") {
                fs::remove_file(from)?;
            }
            Ok(())
        };
        move_ids("project.md")?;
        move_ids("tasks/test.md")?;
        for i in (1 + d..=SIZE).step_by(PROJECTS) {
            move_ids(&format!("units/{i}.md"))?;
        }
    }
    Ok(p)
}

fn measure(action: &str, n: usize, dirs: usize, managed: bool, persistent: bool) -> Result<()> {
    let state = tempfile::tempdir()?;
    let p = fixture(managed, persistent.then_some(state.path()))?;
    let root = p.dir.path();
    let initial = p.read(None, CaptureMode::Verify)?;
    let mut version = initial.version;
    let mut events = Vec::new();
    let mut decisions = std::collections::BTreeSet::new();
    let mut revisions = std::collections::BTreeMap::new();
    let deadline = Deadline::Date {
        value: p.window.start(),
    };
    for trial in 0..=SAMPLES {
        // Each target changes exactly once. Trial 0 warms the owner and DB.
        let keys = (trial * n..(trial + 1) * n).map(|i| id(i * (PROJECTS / dirs) + 1));
        let active = Some((p.window, version));
        let (plan, batch, single);
        let (views, total_ns, write_ns) = match action {
            "plan" => {
                let edits = keys
                    .clone()
                    .map(|key| PlanEdit {
                        id: key,
                        expected_revision: initial
                            .outline
                            .iter()
                            .find(|(_, item)| item.id == key)
                            .unwrap()
                            .1
                            .revision
                            .clone(),
                        changes: vec![PlanChange::Deadline(Some(deadline))],
                    })
                    .collect();
                let start = Instant::now();
                plan = p
                    .graph
                    .submit_plan(root, UTC, p.window, Some(version), edits)?
                    .wait()??;
                let total = start.elapsed().as_nanos();
                assert_eq!(plan.plan.documents.len(), n);
                (plan.views.as_ref().unwrap(), total, None)
            }
            "batch" => {
                let targets = keys.clone().rev().map(|id| id.to_string()).collect();
                let start = Instant::now();
                batch = p
                    .graph
                    .submit_done_batch(root, UTC, active, targets, Id::max())?
                    .wait()??;
                let total = start.elapsed().as_nanos();
                assert_eq!(batch.feedback.items.len(), n);
                for (item, key) in batch.feedback.items.iter().rev().zip(keys.clone()) {
                    assert_eq!(item.id, key);
                    events.push((key, item.event_id.unwrap()));
                }
                (batch.views().unwrap().unwrap(), total, Some(batch.write_ns))
            }
            "single" => {
                let key = keys.clone().next().unwrap();
                let target = key.to_string();
                let start = Instant::now();
                single = p
                    .graph
                    .submit_done(root, UTC, active, target, None, Id::max())?
                    .wait()??;
                let total = start.elapsed().as_nanos();
                assert_eq!(single.feedback.id, key);
                events.push((key, single.feedback.event_id.unwrap()));
                (
                    single.views().unwrap().unwrap(),
                    total,
                    Some(single.write_ns),
                )
            }
            _ => unreachable!(),
        };
        let start = Instant::now();
        let replay = p.read(Some(version), CaptureMode::Incremental)?;
        let replay_ns = start.elapsed().as_nanos();
        let t = &views.timings;
        assert_eq!(views.base, Some(version));
        assert_ne!(views.version, version);
        assert_eq!((t.publications, t.committed, t.external), (1, n, 0));
        assert_eq!(
            (t.vault.parsed, t.vault.scans, t.vault.reused_edits),
            (0, 0, n)
        );
        assert!(!t.topology_rebuilt);
        assert_eq!(views.outline.len(), n);
        for (_, row) in &views.outline {
            assert!(revisions.insert(row.id, row.revision.clone()).is_none());
        }
        assert_eq!(t.trusted_edges, Some(0));
        assert!(
            keys.clone()
                .all(|k| views.outline.iter().any(|(_, x)| x.id == k))
        );
        if action != "plan" {
            let (old, new) = t.store_commit.unwrap();
            assert_eq!(new, old + 1);
            assert_eq!(views.graph_state.len(), n);
        }
        let w = t.writes.batch.as_ref().expect("one publication");
        assert_eq!((w.changes, w.directories), (n, dirs));
        assert_eq!(w.events, if action == "plan" { 0 } else { n });
        assert_eq!(t.decision_id, w.decision_id);
        assert_eq!(w.decision_id.is_some(), action != "plan" || n > 1);
        if let Some(decision) = &w.decision_id {
            assert!(decisions.insert(decision.clone()));
        }
        assert_eq!(replay.base, Some(version));
        assert_eq!(replay.version, views.version);
        assert_eq!(replay.graph_state, views.graph_state);
        assert_eq!(replay.outline, views.outline);
        assert_eq!(replay.calendar, views.calendar);
        assert!(replay.timings.store_commit.is_none());
        version = views.version;
        // Trial zero records first publication (including any SQLite setup).
        println!(
            "{}",
            json!({"action":action,"size":SIZE,"n":n,"dirs":dirs,"managed":managed,
                "persistent_undo":persistent,"trial":trial,"total_ns":total_ns,"write_ns":write_ns,"replay_ns":replay_ns,"t":t})
        );
    }
    let completed = VaultStore::new(root, UTC).work_unit_completed_events()?;
    assert!(
        completed
            .iter()
            .map(|e| (e.work_unit_id, e.event_id))
            .eq(events)
    );
    let vault = Vault::load(root, UTC)?;
    for i in 1..=SIZE {
        let unit = &vault.work_unit(id(i)).unwrap().data;
        let edited = (i - 1).is_multiple_of(PROJECTS / dirs)
            && (i - 1) / (PROJECTS / dirs) < n * (SAMPLES + 1);
        assert_eq!(
            revisions.get(&id(i)).cloned(),
            edited.then(|| vault.revision(id(i)).unwrap().digest())
        );
        assert_eq!(
            unit.status,
            if edited && action != "plan" {
                WorkUnitStatus::Completed
            } else {
                WorkUnitStatus::Todo
            }
        );
        assert_eq!(
            unit.deadline.as_ref(),
            (edited && action == "plan").then_some(&deadline)
        );
    }
    let history = state.path().join("daily-undo");
    if persistent {
        let mut files = fs::read_dir(history)?.collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(files.len(), revisions.len());
        for (key, rev) in revisions {
            let suffix = format!("-{key}.json");
            let pos = files
                .iter()
                .position(|f| f.file_name().to_str().unwrap().ends_with(&suffix))
                .unwrap();
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(files.swap_remove(pos).path())?)?;
            assert_eq!(record["after"], rev);
            assert_ne!(record["before"], record["after"]);
            assert!(
                record["source"]
                    .as_str()
                    .unwrap()
                    .contains(&key.to_string())
            );
        }
    } else {
        assert!(!history.exists());
    }
    assert_eq!(version, p.check()?);
    Ok(())
}
