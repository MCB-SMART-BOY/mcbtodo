//! Small indicative timing probe for the phase 3 Meros adapter prototype.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use chrono_tz::UTC;
use mcbtodo_domain::{Id, Priority, TaskGraph, WorkUnit, WorkUnitStatus};
use mcbtodo_meros_adapter::model::{EntityKind, RefRel};
use mcbtodo_meros_adapter::snapshot::{
    Exporter, Manifest, Snapshot, SnapshotRecord, SnapshotRef, Source, canonical_record_json,
};
use mcbtodo_meros_adapter::{ProjectionIndex, validate_candidate};
use mcbtodo_vault::Vault;
use mcbtodo_vault::projection::export_projection;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(|left, right| left.total_cmp(right));
    samples[samples.len() / 2]
}

fn measure<F: FnMut()>(iterations: usize, mut operation: F) -> f64 {
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        operation();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    median_ms(&mut samples)
}

fn synthetic_snapshot(unit_count: usize) -> Snapshot {
    let project = "10000000-0000-4000-8000-000000000001".to_owned();
    let task = "20000000-0000-4000-8000-000000000001".to_owned();
    let mut records = vec![
        SnapshotRecord {
            kind: EntityKind::Project,
            id: project.clone(),
            attributes: serde_json::json!({
                "status": "active",
                "active_period": null,
                "deadline": null,
                "tags": []
            }),
            refs: Vec::new(),
        },
        SnapshotRecord {
            kind: EntityKind::Task,
            id: task.clone(),
            attributes: serde_json::json!({
                "status": "todo",
                "priority": "normal",
                "active_period": null,
                "deadline": null,
                "tags": []
            }),
            refs: vec![SnapshotRef {
                rel: RefRel::Project,
                target_kind: EntityKind::Project,
                target_id: project.clone(),
            }],
        },
    ];
    let ids: Vec<String> = (0..unit_count)
        .map(|index| {
            Id::from_u128(0x3000_0000_0000_4000_8000_0000_0000_0000 | (index as u128 + 1))
                .to_string()
        })
        .collect();
    for (index, id) in ids.iter().enumerate() {
        let mut refs = vec![
            SnapshotRef {
                rel: RefRel::Project,
                target_kind: EntityKind::Project,
                target_id: project.clone(),
            },
            SnapshotRef {
                rel: RefRel::ParentTask,
                target_kind: EntityKind::Task,
                target_id: task.clone(),
            },
        ];
        if index > 0 {
            refs.push(SnapshotRef {
                rel: RefRel::DependsOn,
                target_kind: EntityKind::WorkUnit,
                target_id: ids[index - 1].clone(),
            });
        }
        records.push(SnapshotRecord {
            kind: EntityKind::WorkUnit,
            id: id.clone(),
            attributes: serde_json::json!({
                "status": "todo",
                "priority": "normal",
                "estimated_minutes": null,
                "deadline": null,
                "time_blocks": [],
                "workflow_revision": null,
                "tags": []
            }),
            refs,
        });
    }
    let mut snapshot = Snapshot {
        manifest: Manifest {
            contract: "mcbtodo.projection".to_owned(),
            contract_version: 1,
            vault_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            snapshot_id: format!("sha256:{}", "0".repeat(64)),
            observed_at: "2026-11-20T00:00:00Z".to_owned(),
            exporter: Exporter {
                name: "mcbtodo".to_owned(),
                version: "0.1.0".to_owned(),
            },
            sources: Vec::new(),
        },
        records,
    };
    let mut records_bytes = Vec::new();
    for record in &snapshot.records {
        // The synthetic probe has no Markdown files. Use a deterministic
        // placeholder digest for each mock source in projection order.
        let path = match record.kind {
            EntityKind::Project => "projects/probe/project.md".to_owned(),
            EntityKind::Task => format!("projects/probe/tasks/{}.md", record.id),
            EntityKind::WorkUnit => format!("projects/probe/units/{}.md", record.id),
            _ => unreachable!(),
        };
        snapshot.manifest.sources.push(Source {
            path,
            sha256: "0".repeat(64),
        });
        let line = canonical_record_json(record.kind, &record.id, &record.attributes, &record.refs)
            .unwrap();
        records_bytes.extend_from_slice(line.as_bytes());
        records_bytes.push(b'\n');
    }
    snapshot.manifest.snapshot_id = snapshot
        .manifest
        .compute_snapshot_id(&records_bytes)
        .unwrap();
    snapshot
}

fn main() {
    let fixture_vault = repo_root().join("tests/fixtures/projection-vault");
    let temp = tempfile::tempdir().unwrap();
    let snapshot_dir = temp.path().join("snapshot");

    let vault = Vault::load(&fixture_vault, UTC).unwrap();
    let _ = vault.task_graph();
    let vault_load_ms = measure(7, || {
        let vault = Vault::load(&fixture_vault, UTC).unwrap();
        assert_eq!(vault.task_graph().order().len(), 2);
    });

    export_projection(&fixture_vault, UTC, &snapshot_dir, None).unwrap();
    let export_ms = measure(7, || {
        export_projection(&fixture_vault, UTC, &snapshot_dir, None).unwrap();
    });

    let snapshot = mcbtodo_meros_adapter::snapshot::read_snapshot_dir(&snapshot_dir).unwrap();
    let index = ProjectionIndex::from_snapshot_dir(&snapshot_dir).unwrap();
    let graph = index.work_unit_graph().unwrap();
    let import_ms = measure(11, || {
        let index = ProjectionIndex::from_snapshot(&snapshot).unwrap();
        assert_eq!(index.directory().len(), 8);
    });
    let graph_query_ms = measure(51, || {
        let graph = index.work_unit_graph().unwrap();
        assert_eq!(graph.order.len(), 2);
    });
    let constraints_ms = measure(21, || {
        let candidate = validate_candidate(&snapshot).unwrap();
        assert_eq!(candidate.report.relations, 10);
    });

    println!(
        "fixture snapshot: entities={} relations={} work_units={} order={:?}",
        index.directory().len(),
        index.relation_count(),
        graph.order.len(),
        graph.order
    );
    println!(
        "fixture timing (median ms): vault_load={vault_load_ms:.3} export={export_ms:.3} adapter_import={import_ms:.3} meros_graph_query={graph_query_ms:.3} candidate_constraints={constraints_ms:.3}"
    );

    let units = 1000usize;
    let snapshot = synthetic_snapshot(units);
    let domain_units: Vec<WorkUnit> = snapshot
        .records
        .iter()
        .filter(|record| record.kind == EntityKind::WorkUnit)
        .map(|record| WorkUnit {
            id: Id::parse_str(&record.id).unwrap(),
            project_id: Id::parse_str("10000000-0000-4000-8000-000000000001").unwrap(),
            parent_task_id: Id::parse_str("20000000-0000-4000-8000-000000000001").unwrap(),
            status: WorkUnitStatus::Todo,
            priority: Priority::Normal,
            depends_on: record
                .refs
                .iter()
                .filter(|reference| reference.rel == RefRel::DependsOn)
                .map(|reference| Id::parse_str(&reference.target_id).unwrap())
                .collect(),
            estimated_minutes: None,
            deadline: None,
            time_blocks: Vec::new(),
            workflow_revision: None,
            evidence: Vec::new(),
            tags: Vec::new(),
        })
        .collect();
    let projected = ProjectionIndex::from_snapshot(&snapshot).unwrap();
    let candidate = validate_candidate(&snapshot).unwrap();
    assert_eq!(candidate.report.work_units, units);
    let domain_ms = measure(7, || {
        let graph = TaskGraph::build(&domain_units).unwrap();
        assert_eq!(graph.order().len(), units);
    });
    let import_ms = measure(5, || {
        let index = ProjectionIndex::from_snapshot(&snapshot).unwrap();
        assert_eq!(index.directory().len(), units + 2);
    });
    let graph_ms = measure(11, || {
        let graph = projected.work_unit_graph().unwrap();
        assert_eq!(graph.order.len(), units);
    });
    let constraints_ms = measure(5, || {
        let result = validate_candidate(&snapshot).unwrap();
        assert_eq!(result.report.work_units, units);
    });
    println!(
        "synthetic {units} units (median ms): domain_task_graph={domain_ms:.3} meros_projection_import={import_ms:.3} meros_graph_query={graph_ms:.3} candidate_constraints={constraints_ms:.3}"
    );
}
