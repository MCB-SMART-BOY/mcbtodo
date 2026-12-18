//! Compare two ways to commit one changed status on a synthetic graph.
//! Run cargo run --release --locked -p mcbtodo-meros-adapter --example live_graph
//! to emit one JSON line per graph and paired trial. Inputs are prebuilt.

use std::{hint::black_box, time::Instant};

use mcbtodo_meros_adapter::{CandidateUnit, LiveGraph, Result};
use serde_json::json;

fn main() -> Result<()> {
    for size in [128, 1024, 8192] {
        for fan_in in [false, true] {
            measure(size, fan_in)?;
        }
    }
    Ok(())
}

fn measure(size: usize, fan_in: bool) -> Result<()> {
    let key = |i: usize| format!("00000000-0000-4000-8000-{i:012}");
    let mut units: Vec<_> = (0..size)
        .map(|i| CandidateUnit {
            id: key(i),
            status: if i + 1 == size { "todo" } else { "completed" }.into(),
            depends_on: if i == 0 {
                vec![]
            } else {
                vec![key((i - 1) / 2)]
            },
        })
        .collect();
    let last = size - 1;
    if fan_in {
        units[last].depends_on = (0..last).map(key).collect();
    }
    let mut graph = LiveGraph::default();
    assert!(graph.apply(&units, &[])?.value);
    let original = &units[last];
    let completed = CandidateUnit {
        status: "completed".into(),
        ..original.clone()
    };
    let expected = graph.work_unit_graph().unwrap();
    assert!(!expected.blocked(&original.id));
    let update = graph.apply(std::slice::from_ref(&completed), &[])?;
    assert!(update.changed() && !update.value);
    let finished = graph.work_unit_graph().unwrap();
    assert_eq!(finished.statuses[&original.id], "completed");
    assert!(!graph.apply(std::slice::from_ref(original), &[])?.value);
    assert!(
        graph
            .apply_statuses(&[(&original.id, "completed")])?
            .changed()
    );
    assert_eq!(graph.work_unit_graph().unwrap(), finished);
    assert!(graph.apply_statuses(&[(&original.id, "todo")])?.changed());
    assert_eq!(graph.work_unit_graph().unwrap(), expected);
    let rounds = if fan_in { 1 + 65536 / size } else { 8192 };
    // Each pair exercises both paths on the same store. The first trial
    // warms the cache. Alternate order to reduce bias between paths.
    for trial in 0..=10 {
        let mut elapsed = [0; 2];
        for first in [0, 1] {
            let mode = (first + trial) % 2;
            let start = Instant::now();
            for _ in 0..rounds {
                for unit in [&completed, original] {
                    if mode == 0 {
                        let commit = graph.apply(black_box(std::slice::from_ref(unit)), &[])?;
                        assert!(!commit.value);
                    } else {
                        graph.apply_statuses(black_box(&[(&unit.id, &unit.status)]))?;
                    }
                }
            }
            elapsed[mode] = start.elapsed().as_nanos() as u64;
            assert_eq!(graph.status(&original.id)?, "todo");
        }
        if trial > 0 {
            println!(
                "{}",
                json!({
                    "nodes": size,
                    "prerequisites": original.depends_on.len(),
                    "trial": trial,
                    "updates_per_mode": rounds * 2,
                    "upsert_total_ns": elapsed[0],
                    "status_total_ns": elapsed[1]
                })
            );
        }
    }
    assert_eq!(graph.work_unit_graph().unwrap(), expected);
    Ok(())
}
