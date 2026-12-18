//! Open editing. Compare the same business outcome with a warm owner and
//! four live projections plus Next. Setup and cold oracle are outside timing.
use super::*;
use mcbtodo_application::meros_graph::DailyRequest;
use mcbtodo_domain::{DailyQuery, DailyResult};
use mcbtodo_vault::VaultStore;
use serde_json::json;

fn key(i: usize) -> Id {
    Id::from_u128(i as u128)
}

fn case(n: usize, size: usize, batch: bool, sample: usize) -> Result<()> {
    let p = Partition::fixture(0, 0, MerosWorkUnitGraph::local_incremental()?)?;
    let root = p.dir.path();
    let project = key(100_000);
    let task = key(100_001);
    // 1 -> parallel children -> n -> two successors, a third needs an
    // outstanding external input. A separate join needs the whole batch.
    for i in 1..=size {
        let deps = match i {
            i if i == n || i == n + 3 => (1..i.min(n + 1))
                .map(|j| key(j).to_string())
                .collect::<Vec<_>>()
                .join(","),
            2.. if i < n => key(1).to_string(),
            i if i == n + 1 || i == n + 2 => key(n).to_string(),
            i if i == n + 4 => format!("{},{}", key(n), key(n + 5)),
            _ => String::new(),
        };
        fs::write(
            root.join(format!("projects/test/units/{i}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\ndepends_on: [{deps}]\n---\n# Unit {i}\n",
                key(i)
            ),
        )?;
    }
    let first = p.read(None, CaptureMode::Verify)?;
    let warm = p
        .graph
        .submit_done(
            root,
            UTC,
            Some((p.window, first.version)),
            key(size).to_string(),
            None,
            Id::max(),
        )?
        .wait()??;
    let mut active = warm.views().unwrap().unwrap().version;
    let next = || -> Result<_> {
        Ok(p.graph
            .submit_daily(
                root,
                UTC,
                CaptureMode::Committed,
                DailyRequest {
                    query: DailyQuery::Next,
                    version: None,
                    offset: 0,
                    limit: 100,
                },
                None,
                None,
            )?
            .wait()??
            .page?)
    };
    let before = next()?;
    let mut results = vec![];
    let mut events = vec![];
    let mut unlocked = vec![];
    for i in 1..=if batch { 1 } else { n } {
        let args = Some((p.window, active));
        let start = Instant::now();
        let (many, one);
        let (elapsed, write_ns, views) = if batch {
            let targets = (1..=n).rev().map(|j| key(j).to_string()).collect();
            many = p
                .graph
                .submit_done_batch(root, UTC, args, targets, Id::max())?
                .wait()??;
            let result = &many;
            let elapsed = start.elapsed().as_nanos();
            for (j, item) in result.feedback.items.iter().rev().enumerate() {
                assert_eq!(item.id, key(j + 1));
                events.push(item.event_id.unwrap());
            }
            unlocked.extend(result.feedback.unlocked.iter().map(|u| u.id));
            (elapsed, result.write_ns, result.views().unwrap().unwrap())
        } else {
            one = p
                .graph
                .submit_done(root, UTC, args, key(i).to_string(), None, Id::max())?
                .wait()??;
            let result = &one;
            let elapsed = start.elapsed().as_nanos();
            events.push(result.feedback.event_id.unwrap());
            unlocked.extend(
                result
                    .feedback
                    .unlocked
                    .iter()
                    .map(|u| u.id)
                    .filter(|id| *id > key(n)),
            );
            (elapsed, result.write_ns, result.views().unwrap().unwrap())
        };
        let times = &views.timings;
        assert_eq!(views.base, Some(active));
        assert_eq!(times.publications, 1);
        assert_eq!(times.mapped, if batch { n } else { 1 });
        assert_eq!(times.vault.parsed, 0);
        assert_eq!(times.vault.scans, 0);
        assert_eq!(times.vault.reused_edits, if batch { n } else { 1 });
        let (old, new) = times.store_commit.expect("one Meros transaction");
        assert_eq!(new, old + 1);
        if let Some(plan) = &times.writes.batch {
            assert!(batch);
            assert_eq!(plan.events, n);
            assert_eq!(plan.directories, 1);
        } else {
            assert!(!batch);
        }
        active = views.version;
        results.push(json!({"ns":elapsed,"write_ns":write_ns,"t":times}));
    }
    unlocked.sort();
    assert_eq!(unlocked, [key(n + 1), key(n + 2), key(n + 3)]);
    let after = next()?;
    assert_eq!(after.total, before.total + 2);
    let DailyResult::Next { items } = after.data else {
        unreachable!()
    };
    for id in unlocked {
        assert!(items.iter().any(|item| item.id == id));
    }
    let journal = VaultStore::new(root, UTC).work_unit_completed_events()?;
    assert_eq!(journal.len(), n + 1);
    assert_eq!(
        journal[1..].iter().map(|e| e.event_id).collect::<Vec<_>>(),
        events
    );
    let mut cursor = 0;
    let mut delivered = vec![];
    loop {
        let page = VaultStore::new(root, UTC).work_unit_completion_page(cursor)?;
        let Some((sequence, _)) = page.last() else {
            break;
        };
        assert!(*sequence > cursor);
        cursor = *sequence;
        delivered.extend(page.into_iter().map(|(_, event)| event.event_id));
    }
    assert_eq!(&delivered[1..], events.as_slice());
    p.check()?;
    println!(
        "{}",
        json!({"n":n,"size":size,"batch":batch,"sample":sample,"commands":results})
    );
    Ok(())
}

#[test]
fn completion_batch_oracle() -> Result<()> {
    case(65, 80, true, 0)?;
    case(8, 32, false, 0)
}

#[test]
#[ignore = "real storage timings"]
fn completion_batch_stages() -> Result<()> {
    for sample in 0..3 {
        for n in [1, 4, 16, 64] {
            for batch in [sample % 2 == 0, sample % 2 != 0] {
                if batch || std::env::var_os("MCB_BATCH_ONLY").is_none() {
                    case(n, 1024, batch, sample)?;
                }
            }
        }
    }
    Ok(())
}
