//! Change one dependency through the real writer or an external file edit.
//! Replay graph patches into a separate client and compare with a fixed
//! topological oracle. Fixture creation and all checking are outside timing.
use super::workloads::support::Partition;
use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_application::{
    MerosWorkUnitGraph,
    meros_graph::{MerosGraphError, ViewUpdate},
};
use mcbtodo_domain::{Edit, GraphError, Id, WorkUnitGraphNode, WorkUnitStatus, time::Deadline};
use mcbtodo_vault::{CaptureMode, Vault, WriteError, projection::codes};
use serde_json::json;
use std::{fs, time::Instant};

pub(super) fn run() -> Result<()> {
    for size in [128, 1024] {
        for shape in [
            "sparse", "chain", "diamond", "fan-out", "fan-in", "local", "far",
        ] {
            run_case(shape, size, false)?;
        }
    }
    for shape in ["chain", "fan-in", "local", "far"] {
        run_case(shape, 1024, true)?;
    }
    Ok(())
}

fn apply(client: &mut Vec<WorkUnitGraphNode>, update: &ViewUpdate) {
    assert!(update.graph_state.is_empty());
    for &(i, id) in update.graph_removed.iter().rev() {
        assert_eq!(client.remove(i).id, id);
    }
    for (i, node) in &update.graph {
        if update.graph_inserted.contains(i) {
            client.insert(*i, node.clone());
        } else {
            assert_eq!(client[*i].id, node.id);
            client[*i] = node.clone();
        }
    }
}

// Build expected forward/reverse edges independently of the YAML fixture.
// All units are unfinished, so a nonempty declaration always blocks.
fn expected_graph(shape: &str, n: u128, target: u128, parent: u128) -> Vec<WorkUnitGraphNode> {
    let id = Id::from_u128;
    let mut graph: Vec<_> = (1..=n)
        .map(|i| WorkUnitGraphNode {
            id: id(i),
            title: format!("Unit 0/{}", id(i)),
            status: WorkUnitStatus::Todo,
            blocked: false,
            prerequisites: Vec::new(),
            dependents: Vec::new(),
        })
        .collect();
    let mut edge = |source: u128, child: u128| {
        graph[source as usize - 1].dependents.push(id(child));
        let row = &mut graph[child as usize - 1];
        row.prerequisites.push(id(source));
        row.blocked = true;
    };
    match shape {
        "chain" => (1..n).for_each(|i| edge(i, i + 1)),
        "fan-in" => (1..n).for_each(|i| edge(i, n)),
        "fan-out" => (2..=n).for_each(|i| edge(1, i)),
        "diamond" => [(1, 2), (1, 3), (2, n), (3, n)]
            .into_iter()
            .for_each(|(i, j)| edge(i, j)),
        _ => edge(parent, target),
    }
    graph
}

fn run_case(shape: &str, size: usize, managed: bool) -> Result<()> {
    let id = Id::from_u128;
    let n = size as u128;
    // Removing the backward dependency rotates the affected interval back
    // to ascending UUIDs. Every other case is already in ascending order.
    let (target, parent) = match shape {
        "local" => (n / 2, n / 2 + 1),
        "far" => (1, n),
        "chain" => (n, n - 1),
        "diamond" => (n, 2),
        _ => (n, 1),
    };
    let service = if managed {
        MerosWorkUnitGraph::managed()?
    } else {
        MerosWorkUnitGraph::local_incremental()?
    };
    let p = Partition::with_dependencies(0, size, service, |i| match shape {
        "chain" if i > 1 => id(i - 1).to_string(),
        "diamond" if i == n => format!("{},{}", id(2), id(3)),
        "diamond" if i == 2 || i == 3 => id(1).to_string(),
        "fan-in" if i == n => (1..i)
            .map(|j| id(j).to_string())
            .collect::<Vec<_>>()
            .join(","),
        "fan-out" if i > 1 => id(1).to_string(),
        _ if i == target => id(parent).to_string(),
        _ => String::new(),
    })?;
    let initial = p.read(None, CaptureMode::Verify)?;
    let mut version = initial.version;
    let mut full = expected_graph(shape, n, target, parent);
    let mut reduced = full.clone();
    if target < parent {
        full[target as usize - 1..parent as usize].rotate_left(1);
    }
    assert!(initial.graph.iter().map(|(_, row)| row).eq(&full));
    let row = &mut reduced[target as usize - 1];
    let original = row.prerequisites.clone();
    assert_eq!(row.prerequisites.remove(0), id(parent));
    row.blocked = !row.prerequisites.is_empty();
    let rest = row.prerequisites.clone();
    reduced[parent as usize - 1]
        .dependents
        .retain(|&i| i != id(target));

    let root = p.dir.path();
    let writer = p.graph.commands(root, UTC);
    let mut revision = Vault::load(root, UTC)?
        .revision(id(target))
        .unwrap()
        .clone();
    let mut client = full.clone();
    let file = root.join(format!("projects/test/units/{target}.md"));
    // Replay byte-identical after-images from warmup so revision checks on
    // the next writer still refer to the file actually present on disk.
    let mut external = [Vec::new(), Vec::new()];
    for trial in 0..=9 {
        let external_changes = ["external-delete", "external-restore", "overwrite"];
        for stage in ["delete", "restore", "cancel"]
            .into_iter()
            .chain(external_changes.into_iter().filter(|_| !managed))
        {
            let delete = stage.ends_with("delete");
            let expected = if delete { &reduced } else { &full };
            let desired = if delete { &rest } else { &original };
            let mut write_ns = 0;
            let mut edit_ns = 0;
            let is_external = stage.starts_with("external");
            if stage == "overwrite" {
                // A writer commits a deletion. Before the next observation an
                // editor puts the previous bytes back. Do not trust the staged
                // DAG or the writer's revision for this observation.
                let deps = rest.clone();
                let rev = revision.clone();
                let start = Instant::now();
                writer.set_work_unit_dependencies(id(target), deps, rev)?;
                write_ns = start.elapsed().as_nanos();
            }
            let mode = if is_external || stage == "overwrite" {
                let start = Instant::now();
                fs::write(&file, &external[usize::from(delete)])?;
                edit_ns = start.elapsed().as_nanos();
                CaptureMode::Incremental
            } else {
                for deps in (stage == "cancel")
                    .then_some(&rest)
                    .into_iter()
                    .chain([desired])
                {
                    let deps = deps.clone();
                    let start = Instant::now();
                    revision = writer
                        .set_work_unit_dependencies(id(target), deps, revision)?
                        .revision;
                    write_ns += start.elapsed().as_nanos();
                }
                CaptureMode::Committed
            };
            let start = Instant::now();
            let delta = p.read(Some(version), mode)?;
            let read_ns = start.elapsed().as_nanos();
            let start = Instant::now();
            let replay = p.read(Some(version), CaptureMode::Incremental)?;
            let replay_ns = start.elapsed().as_nanos();
            assert_eq!(delta.base, Some(version));
            assert_eq!(replay.version, delta.version);
            assert_eq!(replay.graph, delta.graph);
            assert_eq!(replay.graph_state, delta.graph_state);
            assert_eq!(replay.graph_removed, delta.graph_removed);
            assert_eq!(replay.graph_inserted, delta.graph_inserted);
            assert!(replay.timings.store_commit.is_none());
            apply(&mut client, &delta);
            assert_eq!(&client, expected);
            let t = &delta.timings;
            assert!(!t.topology_rebuilt);
            let no_change = matches!(stage, "cancel" | "overwrite");
            assert_eq!(t.trusted_edges, Some(usize::from(!no_change)));
            assert_eq!((t.mapped, t.vault.graph_builds), (0, 0));
            assert_eq!(t.vault.edge_edits, usize::from(is_external));
            if !is_external {
                let plan = t.writes.batch.as_ref().unwrap();
                assert_eq!((plan.graph_builds, plan.edge_edits), (0, 1));
            }
            if no_change {
                assert!(delta.graph.is_empty() && t.store_commit.is_none());
                assert_eq!(t.publications, if stage == "cancel" { 2 } else { 1 });
            } else {
                assert_eq!(t.external, usize::from(is_external));
                assert!(t.store_commit.is_some());
                assert_eq!(delta.graph.len(), 2);
                assert_eq!(delta.graph_removed.len(), usize::from(target < parent));
            }
            if trial > 0 {
                println!(
                    "{}",
                    json!({
                        "shape":shape,"nodes":size,"stage":stage,"trial":trial,"managed":managed,
                        "old_degree":if stage.ends_with("restore") {rest.len()} else {original.len()},
                        "new_degree":desired.len(),"rows":delta.graph.len(),"moves":delta.graph_inserted.len(),
                        "adjacency_ids":delta.graph.iter().map(|(_, row)| row.prerequisites.len()+row.dependents.len()).sum::<usize>(),
                        "timings":t, "write_ns":write_ns, "edit_ns":edit_ns, "read_ns":read_ns,
                        "replay_ns":replay_ns,"replay_scans":replay.timings.vault.scans,
                        "replay_response_ns":replay.timings.response_ns,
                    })
                );
            } else if stage == "delete" || stage == "restore" {
                external[usize::from(delete)] = fs::read(&file)?;
            }
            version = delta.version;
        }
    }
    // Keep deadline-only and exact command controls on the same document.
    // Daily write_ns includes its pinned observation. Compare total_ns.
    if size == 1024 && (shape == "fan-in" || !managed && matches!(shape, "chain" | "far")) {
        for trial in 0..=9 {
            for add in [true, false] {
                let deadline = add.then_some(Deadline::Date {
                    value: p.window.start(),
                });
                let start = Instant::now();
                revision = writer
                    .set_deadline(id(target), deadline, revision)?
                    .revision;
                let write_ns = start.elapsed().as_nanos();
                let at = Instant::now();
                let delta = p.read(Some(version), CaptureMode::Committed)?;
                let read_ns = at.elapsed().as_nanos();
                let total_ns = start.elapsed().as_nanos();
                assert_eq!(delta.base, Some(version));
                assert!(delta.graph.is_empty());
                assert_eq!(delta.timings.publications, 1);
                assert_eq!(delta.timings.writes.batch.as_ref().unwrap().guard_reads, 1);
                version = delta.version;
                if trial > 0 {
                    println!(
                        "{}",
                        json!({
                            "shape":shape,"nodes":n,"trial":trial,"stage":if add{"due"}else{"clear"},"managed":managed,
                            "write_ns":write_ns,"read_ns":read_ns,"total_ns":total_ns,"timings":delta.timings
                        })
                    );
                }
            }
        }
        for trial in 0..=9 {
            for add in [false, true] {
                let edit = Edit::Dependency {
                    target: id(target).to_string(),
                    prerequisite: id(parent).to_string(),
                    revision: None,
                    add,
                };
                let start = Instant::now();
                let result = p
                    .graph
                    .submit_edit(root, UTC, Some((p.window, version)), edit)?
                    .wait()??;
                let total_ns = start.elapsed().as_nanos();
                assert!(result.feedback.changed);
                let delta = result.views().unwrap().unwrap();
                assert_eq!(delta.base, Some(version));
                assert_eq!(delta.timings.publications, 1);
                assert_eq!(delta.timings.trusted_edges, Some(1));
                assert_eq!(delta.timings.writes.dag_compared, 0);
                assert_eq!(delta.timings.vault.graph_reused, 1);
                assert_eq!(delta.graph.len(), 2);
                let target_row = delta
                    .graph
                    .iter()
                    .find(|(_, node)| node.id == id(target))
                    .unwrap();
                assert_eq!(target_row.1.prerequisites.contains(&id(parent)), add);
                assert_eq!(target_row.1.blocked, add || shape == "fan-in");
                assert_eq!(delta.graph_inserted.len(), usize::from(target < parent));
                version = delta.version;
                if trial > 0 {
                    println!(
                        "{}",
                        json!({
                            "shape":shape,"nodes":n,"trial":trial,"stage":if add{"daily-add"}else{"daily-drop"},"managed":managed,
                            "write_ns":result.write_ns,"total_ns":total_ns,"timings":delta.timings,
                            "rows":delta.graph.len(),"moves":delta.graph_inserted.len()
                        })
                    );
                }
            }
        }
    }
    assert_eq!(p.check()?, version);
    if shape == "chain" && !managed {
        reject_cycle(&p, &full, version)?;
    }
    Ok(())
}

// Closing the entire chain must be rejected before publication. An external
// cycle is already on disk, so the reader must reject and recover on repair.
fn reject_cycle(p: &Partition, expected: &[WorkUnitGraphNode], mut version: Id) -> Result<()> {
    let root = p.dir.path();
    let first = expected[0].id;
    let last = expected.last().unwrap().id;
    let file = root.join("projects/test/units/1.md");
    let original = fs::read_to_string(&file)?;
    let cyclic = original.replace("depends_on: []", &format!("depends_on: [{last}]"));
    let revision = Vault::load(root, UTC)?.revision(first).unwrap().clone();
    let writer = p.graph.commands(root, UTC);
    for trial in 0..=9 {
        let start = Instant::now();
        let rejected = writer.set_work_unit_dependencies(first, vec![last], revision.clone());
        let reject_ns = start.elapsed().as_nanos();
        assert!(matches!(rejected,Err(WriteError::InvalidDocument(error))
            if matches!(error.downcast_ref::<GraphError>(), Some(GraphError::Cycle { .. }))));
        assert_eq!(fs::read_to_string(&file)?, original);
        let same = p.read(Some(version), CaptureMode::Incremental)?;
        assert_eq!(same.version, version);
        assert!(same.graph.is_empty() && same.timings.store_commit.is_none());
        fs::write(&file, &cyclic)?;
        let start = Instant::now();
        let error = p.read(Some(version), CaptureMode::Incremental).unwrap_err();
        let invalid_ns = start.elapsed().as_nanos();
        assert_eq!(
            error
                .downcast_ref::<MerosGraphError>()
                .and_then(MerosGraphError::code),
            Some(codes::INVALID_VAULT_DOCUMENT),
            "{error}"
        );
        assert!(error.to_string().contains("cycle"), "{error}");
        fs::write(&file, &original)?;
        let start = Instant::now();
        let recovered = p.read(Some(version), CaptureMode::Incremental)?;
        let repair_ns = start.elapsed().as_nanos();
        assert_eq!(recovered.base, None);
        assert!(recovered.graph.iter().map(|(_, row)| row).eq(expected));
        version = recovered.version;
        if trial > 0 {
            println!(
                "{}",
                json!({
                "shape":"chain","nodes":expected.len(),"trial":trial,"stage":"cycle","managed":false,
                    "reject_ns":reject_ns,"invalid_ns":invalid_ns,"repair_ns":repair_ns,
                    "timings":recovered.timings,
                })
            );
        }
    }
    Ok(())
}
