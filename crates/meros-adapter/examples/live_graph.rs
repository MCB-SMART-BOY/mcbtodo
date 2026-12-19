//! Compare full versus omitted dependency declarations in one transaction API.
//! Inputs are prepared before timing. Run with cargo xtask bench live-graph.

use std::{hint::black_box, time::Instant};

use mcbtodo_meros_adapter::{DependencyChanges, LiveGraph, LiveUnit, Result};
use serde_json::json;
use uuid::Uuid;

fn main() -> Result<()> {
    for size in [128, 1024, 8192] {
        for fan_in in [false, true] {
            measure(size, fan_in)?;
        }
    }
    Ok(())
}

fn measure(size: usize, fan_in: bool) -> Result<()> {
    let key = |i: usize| Uuid::from_u128(i as u128);
    let last = size - 1;
    let rows: Vec<Vec<_>> = (0..size)
        .map(|i| match i {
            0 => vec![],
            _ if i == last && fan_in => (0..last).map(key).collect(),
            _ => vec![key((i - 1) / 2)],
        })
        .collect();
    let units: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, deps)| LiveUnit {
            id: key(i),
            status: if i == last { "todo" } else { "completed" },
            depends_on: Some(deps),
        })
        .collect();
    let mut graph = LiveGraph::default();
    let initial = graph.apply(&units, &[])?;
    assert_eq!(
        initial.value.added.len(),
        rows.iter().map(Vec::len).sum::<usize>()
    );
    drop(initial);
    let original = units[last];
    let completed = LiveUnit {
        status: "completed",
        ..original
    };
    for depends_on in [None, original.depends_on] {
        for unit in [completed, original] {
            let update = graph.apply(&[LiveUnit { depends_on, ..unit }], &[])?;
            assert!(update.changed());
            assert_eq!(update.value, DependencyChanges::default());
            assert_eq!(graph.status(unit.id)?, unit.status);
        }
    }
    let rounds = if fan_in { 1 + 65536 / size } else { 8192 };
    for trial in 0..=10 {
        let mut elapsed = [0; 2];
        for first in [0, 1] {
            let mode = (first + trial) % 2;
            let updates = [completed, original].map(|mut unit| {
                if mode == 1 {
                    unit.depends_on = None;
                }
                unit
            });
            let start = Instant::now();
            for _ in 0..rounds {
                for unit in &updates {
                    black_box(graph.apply(black_box(std::slice::from_ref(unit)), &[])?);
                }
            }
            elapsed[mode] = start.elapsed().as_nanos() as u64;
            assert_eq!(graph.status(original.id)?, "todo");
        }
        if trial > 0 {
            println!(
                "{}",
                json!({
                    "nodes": size,
                    "prerequisites": rows[last].len(),
                    "trial": trial,
                    "updates_per_mode": rounds * 2,
                    "upsert_total_ns": elapsed[0],
                    "status_total_ns": elapsed[1]
                })
            );
        }
    }
    Ok(())
}
