//! Separate the high-degree join, its last two predecessors and a mixed split.
//! Every measured write runs with a live graph/outline/calendar and a warm Next.
use super::*;
use mcbtodo_application::meros_graph::DailyRequest;
use mcbtodo_domain::{DailyQuery, DailyResult};
use mcbtodo_vault::VaultStore;
use serde_json::json;

fn key(i: usize) -> Id {
    Id::from_u128(i as u128)
}

fn run_case(width: usize, managed: bool, sample: usize) -> Result<()> {
    let graph = if managed {
        MerosWorkUnitGraph::managed()?
    } else {
        MerosWorkUnitGraph::local_incremental()?
    };
    let mut p = Partition::fixture(0, 0, graph)?;
    let root = p.dir.path();
    let join = width + 1;
    let split = width + 2;
    let gate = width + 3;
    let sparse = width + 4;
    let project = key(100_000);
    let task = key(100_001);
    for i in 1..=2 * width + 5 {
        let state = if i < width - 1 { "completed" } else { "todo" };
        let deps = if i == join {
            (1..=width)
                .map(|i| key(i).to_string())
                .collect::<Vec<_>>()
                .join(",")
        } else if i == sparse + 1 {
            key(sparse).to_string()
        } else if i > sparse + 1 {
            if i % 2 == 0 {
                key(split).to_string()
            } else {
                format!("{},{}", key(split), key(gate))
            }
        } else {
            String::new()
        };
        fs::write(
            root.join(format!("projects/test/units/{i}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {}\nproject_id: {project}\nparent_task_id: {task}\nstatus: {state}\ndepends_on: [{deps}]\n---\n# Unit {i}\n",
                key(i)
            ),
        )?;
    }
    let first = p.read(None, CaptureMode::Verify)?;
    let mut active = first.version;
    let mut published = first.timings.source_revision;
    let query = |p: &mut Partition, q, published| -> Result<_> {
        let hints = p
            .watcher
            .drain_changes()?
            .unwrap_or_else(|| WatchChange::Paths(Default::default()));
        Ok(p.graph
            .submit_daily(
                p.dir.path(),
                UTC,
                CaptureMode::Watch(hints),
                DailyRequest {
                    query: q,
                    version: None,
                    offset: 0,
                    limit: 100,
                },
                Some(published),
                None,
            )?
            .wait()??)
    };
    let next = query(&mut p, DailyQuery::Next, published)?;
    assert_eq!(next.page?.total, 5);
    let why = DailyQuery::Why {
        target: key(join).to_string(),
    };
    assert_eq!(query(&mut p, why.clone(), published)?.page?.total, 2);
    let mut events = vec![];
    for (case, i, count, blocked) in [
        ("sparse", sparse, 1, 2),
        ("retry", sparse, 0, 2),
        ("penultimate", width - 1, 0, 1),
        ("last", width, 1, 0),
        ("join", join, 0, 0),
        ("split", split, width / 2, 0),
    ] {
        let start = Instant::now();
        let result = p
            .graph
            .submit_done(
                p.dir.path(),
                UTC,
                Some((p.window, active)),
                key(i).to_string(),
                None,
                Id::max(),
            )?
            .wait()??;
        let ns = start.elapsed().as_nanos();
        let receipt = &result.feedback;
        assert_eq!(receipt.completed, case != "retry");
        assert_eq!(receipt.unlocked.len(), count);
        if let Some(event) = receipt.event_id {
            events.push(event);
        }
        let views = result.views().unwrap().unwrap();
        assert_eq!(views.base, Some(active));
        assert_eq!(views.timings.publications, usize::from(case != "retry"));
        assert_eq!(views.timings.mapped, usize::from(case != "retry"));
        assert_eq!(
            views.graph.len() + views.graph_state.len(),
            count + usize::from(receipt.completed)
        );
        assert!(views.graph.is_empty());
        assert_eq!(views.timings.blocked_rechecks, count);
        assert_eq!(
            views.timings.writes.prerequisite_checks,
            if case == "join" { width } else { 0 }
        );
        assert_eq!(views.timings.vault.parsed, 0);
        assert_eq!(views.timings.vault.scans, 0);
        active = views.version;
        published = views.timings.source_revision;
        let answer = query(&mut p, why.clone(), published)?;
        let page = answer.page?;
        assert_eq!(page.total, blocked);
        let DailyResult::Why { item, .. } = page.data else {
            unreachable!()
        };
        assert_eq!(item.blocked, blocked > 0);
        let ready = query(&mut p, DailyQuery::Next, published)?.page?;
        let DailyResult::Next { items } = ready.data else {
            unreachable!()
        };
        for unlocked in receipt.unlocked.iter().take(8) {
            assert!(items.iter().any(|item| item.id == unlocked.id));
        }
        println!(
            "{}",
            json!({"width":width,"managed":managed,"sample":sample,"case":case,
            "ns":ns,"write_ns":result.write_ns,"unlocked":count,"graph_rows":views.graph.len() + views.graph_state.len(),
            "outline_rows":views.outline.len(),"why_ns":answer.query_ns,"why_capture_ns":answer.capture_ns,
            "timings":views.timings})
        );
    }
    let journal = VaultStore::new(p.dir.path(), UTC).work_unit_completion_page(0)?;
    assert_eq!(
        journal
            .into_iter()
            .map(|(_, e)| e.event_id)
            .collect::<Vec<_>>(),
        events
    );
    p.check()?;
    Ok(())
}

#[test]
fn completion_shared_patches() -> Result<()> {
    run_case(8, false, 0)
}

#[test]
#[ignore = "release stage timings, emits JSON lines"]
fn width_matrix() -> Result<()> {
    for width in [32, 256, 2048] {
        for sample in 0..5 {
            for managed in [sample % 2 == 0, sample % 2 != 0] {
                run_case(width, managed, sample)?;
            }
        }
    }
    Ok(())
}
