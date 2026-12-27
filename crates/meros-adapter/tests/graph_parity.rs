use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono_tz::UTC;
use mcbtodo_domain::{
    GraphError as DomainGraphError, Id, Priority, TaskGraph, WorkUnit, WorkUnitStatus,
};
use mcbtodo_meros_adapter::model::{KIND_WORK_UNIT, SCHEMA_REF_DEPENDS_ON};
use mcbtodo_meros_adapter::snapshot::read_snapshot_dir;
use mcbtodo_meros_adapter::{GraphData, GraphError as AdapterGraphError, ProjectionIndex};
use mcbtodo_vault::Vault;
use mcbtodo_vault::projection::export_projection;

fn id(n: u128) -> Id {
    Id::from_u128(0x1000_0000_0000_4000_8000_0000_0000_0000 | n)
}

fn status_name(status: WorkUnitStatus) -> &'static str {
    match status {
        WorkUnitStatus::Todo => "todo",
        WorkUnitStatus::InProgress => "in_progress",
        WorkUnitStatus::WaitingReview => "waiting_review",
        WorkUnitStatus::Completed => "completed",
        WorkUnitStatus::Cancelled => "cancelled",
    }
}

fn unit(n: u128, status: WorkUnitStatus, deps: &[u128]) -> WorkUnit {
    WorkUnit {
        id: id(n),
        project_id: id(0x9000),
        parent_task_id: id(0x9001),
        status,
        priority: Priority::Normal,
        depends_on: deps.iter().map(|&dep| id(dep)).collect(),
        estimated_minutes: None,
        deadline: None,
        time_blocks: Vec::new(),
        workflow_revision: None,
        evidence: Vec::new(),
        tags: Vec::new(),
    }
}

// Populate a real Store including raw parallel relations. The adapter
// must recover business ordering from UUIDs, independent of allocation IDs.
fn stored(units: &[WorkUnit]) -> Result<GraphData, AdapterGraphError> {
    use mcbtodo_meros_adapter::{
        model::{EntityKind, WorkUnitPayload, register_adapter},
        projection::ReverseDirectory,
    };
    use meros::{Provenance, Store};
    let mut store = Store::new();
    register_adapter(&mut store).unwrap();
    let mut reverse = ReverseDirectory::new();
    let mut directory = std::collections::BTreeMap::new();
    for unit in units {
        let object = store
            .insert(
                WorkUnitPayload {
                    status: status_name(unit.status).into(),
                    attributes: serde_json::Value::Null,
                },
                Provenance::Observed,
            )
            .unwrap();
        directory.insert(unit.id, object);
        reverse.insert(object, (EntityKind::WorkUnit, unit.id.to_string()));
    }
    for unit in units {
        for dep in &unit.depends_on {
            store
                .insert_relation(
                    SCHEMA_REF_DEPENDS_ON,
                    &[("source", directory[&unit.id]), ("target", directory[dep])],
                    Provenance::Observed,
                )
                .unwrap();
        }
    }
    GraphData::from_store(&store, &reverse)
}

fn assert_parity(units: Vec<WorkUnit>) -> TaskGraph {
    let expected = TaskGraph::build(&units).expect("test case builds a valid domain graph");
    let actual = stored(&units).unwrap();
    let expected_order = expected
        .order()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(actual.order, expected_order.as_slice(), "order mismatch");
    let expected_edges = expected
        .edges()
        .map(|(from, to)| (from.to_string(), to.to_string()))
        .collect::<Vec<_>>();
    let actual_edges = actual
        .edges()
        .map(|(from, to)| (from.to_owned(), to.to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(actual_edges, expected_edges, "edges mismatch");
    for unit in &units {
        assert_eq!(
            actual.blocked(&unit.id.to_string()),
            expected.blocked(unit.id),
            "blocked mismatch for {}",
            unit.id
        );
    }
    let unknown = id(0xdead);
    assert_eq!(
        actual.blocked(&unknown.to_string()),
        expected.blocked(unknown),
        "unknown-id blocked semantics mismatch"
    );
    expected
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn real_projection_snapshot_matches_vault_task_graph() {
    let fixture_vault = repo_root().join("tests/fixtures/projection-vault");
    let output = tempfile::tempdir().unwrap();
    let snapshot_dir = output.path().join("snapshot");
    let receipt = export_projection(&fixture_vault, UTC, &snapshot_dir, None).unwrap();

    let snapshot = read_snapshot_dir(&snapshot_dir).unwrap();
    assert_eq!(snapshot.manifest.vault_id, receipt.vault_id);
    assert_eq!(snapshot.manifest.snapshot_id, receipt.snapshot_id);

    let index = ProjectionIndex::from_snapshot_dir(&snapshot_dir).unwrap();
    assert_eq!(index.manifest().snapshot_id, receipt.snapshot_id);
    assert_eq!(index.directory().len(), 8);
    assert_eq!(index.relation_count(), 10);
    assert_eq!(
        index.store().objects_of_type(KIND_WORK_UNIT).count(),
        2,
        "work units are stored as Meros typed objects"
    );
    assert_eq!(
        index
            .store()
            .relations_of(SCHEMA_REF_DEPENDS_ON)
            .unwrap()
            .count(),
        1,
        "depends_on edges are stored as Meros relation instances"
    );

    let vault = Vault::load(&fixture_vault, UTC).unwrap();
    let expected = vault.task_graph();
    let actual = index.work_unit_graph().unwrap();
    let expected_order = expected
        .order()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(actual.order, expected_order);
    let expected_edges = expected
        .edges()
        .map(|(from, to)| (from.to_string(), to.to_string()))
        .collect::<Vec<_>>();
    let actual_edges = actual
        .edges()
        .map(|(from, to)| (from.to_owned(), to.to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(actual_edges, expected_edges);
    for &unit_id in expected.order() {
        assert_eq!(
            actual.blocked(&unit_id.to_string()),
            expected.blocked(unit_id)
        );
    }

    let second = "30000000-0000-4000-8000-000000000002";
    let first = "30000000-0000-4000-8000-000000000001";
    assert_eq!(
        actual.transitive_dependencies(second),
        Some(BTreeSet::from([first.to_owned()]))
    );
    assert_eq!(actual.transitive_dependencies(first), Some(BTreeSet::new()));
    assert_eq!(
        actual.transitive_dependents(first),
        Some(BTreeSet::from([second.to_owned()]))
    );
    assert_eq!(actual.transitive_dependencies("unknown"), None);

    // Relations round-trip from Meros back to external business UUIDs.
    let record = snapshot
        .records
        .iter()
        .find(|record| record.id == second)
        .unwrap();
    let mut expected_refs = record
        .refs
        .iter()
        .map(|reference| {
            (
                reference.rel,
                reference.target_kind,
                reference.target_id.clone(),
            )
        })
        .collect::<Vec<_>>();
    expected_refs.sort();
    assert_eq!(index.references_of(second).unwrap(), expected_refs);
}

#[test]
fn parity_for_valid_graphs_and_reachability() {
    assert_parity(Vec::new());
    assert_parity(vec![unit(1, WorkUnitStatus::Todo, &[])]);

    let diamond = || {
        vec![
            unit(4, WorkUnitStatus::Todo, &[2, 3]),
            unit(2, WorkUnitStatus::InProgress, &[1]),
            unit(3, WorkUnitStatus::Completed, &[1]),
            unit(1, WorkUnitStatus::Completed, &[]),
        ]
    };
    let graph = assert_parity(diamond());
    assert_eq!(graph.order(), &[id(1), id(2), id(3), id(4)]);
    let actual = stored(&diamond()).unwrap();
    assert_eq!(
        actual.transitive_dependencies(&id(4).to_string()),
        Some(BTreeSet::from([
            id(1).to_string(),
            id(2).to_string(),
            id(3).to_string()
        ]))
    );
    assert_eq!(
        actual.transitive_dependents(&id(1).to_string()),
        Some(BTreeSet::from([
            id(2).to_string(),
            id(3).to_string(),
            id(4).to_string()
        ]))
    );
    assert!(
        !actual.blocked(&id(2).to_string()),
        "completed prerequisite unblocks"
    );
    assert!(
        actual.blocked(&id(4).to_string()),
        "in-progress prerequisite blocks"
    );

    // A cancelled prerequisite still blocks, matching domain TaskGraph.
    assert_parity(vec![
        unit(10, WorkUnitStatus::Cancelled, &[]),
        unit(11, WorkUnitStatus::Todo, &[10]),
    ]);

    // Disconnected roots and input order do not change deterministic order.
    let shuffled = vec![
        unit(22, WorkUnitStatus::Todo, &[21]),
        unit(20, WorkUnitStatus::Todo, &[]),
        unit(21, WorkUnitStatus::Todo, &[]),
        unit(19, WorkUnitStatus::Todo, &[]),
    ];
    let graph = assert_parity(shuffled);
    assert_eq!(graph.order(), &[id(19), id(20), id(21), id(22)]);
}

#[test]
fn raw_store_and_domain_report_the_same_invalid_topology() {
    use WorkUnitStatus::Todo;
    for units in [
        vec![unit(1, Todo, &[]), unit(1, Todo, &[])],
        vec![unit(1, Todo, &[2, 2]), unit(2, Todo, &[])],
        vec![
            unit(4, Todo, &[3]),
            unit(2, Todo, &[1]),
            unit(1, Todo, &[2]),
            unit(3, Todo, &[4]),
        ],
        vec![unit(7, Todo, &[7])],
        vec![
            unit(1, Todo, &[2]),
            unit(2, Todo, &[3]),
            unit(3, Todo, &[2]),
        ],
    ] {
        let expected = match TaskGraph::build(&units).unwrap_err() {
            DomainGraphError::DuplicateUnit(id) => AdapterGraphError::DuplicateUnit(id.to_string()),
            DomainGraphError::DuplicateEdge { unit, prerequisite } => {
                AdapterGraphError::DuplicateEdge {
                    unit: unit.to_string(),
                    prerequisite: prerequisite.to_string(),
                }
            }
            DomainGraphError::Cycle {
                unresolved,
                witness,
            } => AdapterGraphError::Cycle {
                unresolved: unresolved.to_string(),
                witness: witness.iter().map(ToString::to_string).collect(),
            },
            other => panic!("unexpected domain failure {other:?}"),
        };
        assert_eq!(stored(&units).unwrap_err(), expected);
    }
}

fn read_foreign_dependency(roles: &[&str]) -> Result<GraphData, AdapterGraphError> {
    use mcbtodo_meros_adapter::{
        model::{EntityKind, WorkUnitPayload},
        projection::ReverseDirectory,
    };
    use meros::{Multiplicity, Provenance, RoleTarget, Store};

    // A caller can supply a schema that allows missing or additional bindings.
    let mut store = Store::new();
    store
        .register_type::<WorkUnitPayload>(KIND_WORK_UNIT)
        .unwrap();
    store
        .register_schema(
            SCHEMA_REF_DEPENDS_ON,
            [
                ("source", RoleTarget::Any, Multiplicity::AtMostOne),
                ("target", RoleTarget::Any, Multiplicity::ZeroOrMore),
                ("witness", RoleTarget::Any, Multiplicity::AtMostOne),
            ],
        )
        .unwrap();
    let mut reverse = ReverseDirectory::new();
    let mut bindings = Vec::new();
    for (n, &role) in roles.iter().enumerate() {
        let object = store
            .insert(
                WorkUnitPayload {
                    status: "todo".into(),
                    attributes: serde_json::Value::Null,
                },
                Provenance::Observed,
            )
            .unwrap();
        reverse.insert(
            object,
            (EntityKind::WorkUnit, id(n as u128 + 1).to_string()),
        );
        bindings.push((role, object));
    }
    let relation = store
        .insert_relation(SCHEMA_REF_DEPENDS_ON, &bindings, Provenance::Observed)
        .unwrap();
    let graph = GraphData::from_store(&store, &reverse);
    if let Err(AdapterGraphError::Strict(e)) = &graph {
        assert_eq!(e.relation, Some(relation.object_id()));
    }
    graph
}

#[test]
fn an_unbound_dependency_in_a_foreign_store_is_not_a_ready_unit() {
    for (present, missing) in [("source", "target"), ("target", "source")] {
        let expected = meros::MerosError::MissingRole {
            schema: SCHEMA_REF_DEPENDS_ON.into(),
            role: missing.into(),
        };
        assert!(
            matches!(read_foreign_dependency(&[present]),Err(AdapterGraphError::Strict(e)) if e.source==expected)
        );
    }
}

#[test]
fn foreign_dependencies_require_exactly_one_binding_per_endpoint() {
    for (extra, expected) in [
        (
            "target",
            meros::MerosError::MultiplicityViolation {
                schema: SCHEMA_REF_DEPENDS_ON.into(),
                role: "target".into(),
                expected: meros::Multiplicity::ExactlyOne,
                actual: 2,
            },
        ),
        (
            "witness",
            meros::MerosError::UnknownRole {
                schema: SCHEMA_REF_DEPENDS_ON.into(),
                role: "witness".into(),
            },
        ),
    ] {
        assert!(
            matches!(read_foreign_dependency(&["source", "target", extra]),Err(AdapterGraphError::Strict(e)) if e.source==expected)
        );
    }
    let graph = read_foreign_dependency(&["target", "source"]).unwrap();
    assert!(graph.blocked(&id(2).to_string()));
}

#[test]
fn an_unregistered_dependency_schema_is_distinct_from_an_empty_graph() {
    let missing = meros::MerosError::SchemaNotFound(SCHEMA_REF_DEPENDS_ON.into());
    assert_eq!(
        GraphData::from_store(&meros::Store::new(), &Default::default()),
        Err(AdapterGraphError::Strict(meros::StrictEdgeError {
            relation: None,
            source: missing
        }))
    );
    assert!(stored(&[]).unwrap().order.is_empty());
}

#[test]
fn missing_endpoints_cannot_enter_the_store_or_a_live_plan() {
    use WorkUnitStatus::Todo;
    let initial = [unit(1, Todo, &[]), unit(2, Todo, &[1])];
    let mut graph = TaskGraph::build(&initial).unwrap();
    for result in [
        graph.plan_dependencies([(id(3), &[][..])]),
        graph.plan_dependency(id(1), id(2), true),
        graph.plan_dependencies([(id(2), &[id(1), id(1)][..])]),
        graph.plan_dependencies([(id(2), &[id(99)][..])]),
    ] {
        assert!(result.is_err());
    }
    assert_eq!(
        TaskGraph::build([&unit(1, Todo, &[99, 99])]).unwrap_err(),
        DomainGraphError::Missing {
            unit: id(1),
            prerequisite: id(99)
        }
    );
    let plan = graph
        .plan_dependencies([(id(2), &[][..]), (id(1), &[id(2)][..])])
        .unwrap();
    let mut flips = Vec::new();
    assert!(graph.apply_dependencies(&plan, |id| flips.push(id)));
    assert_eq!(flips, [id(2), id(1)]);
    assert!(!graph.apply_dependencies(&plan, |_| panic!("stale plan")));
    let fresh = stored(&[unit(1, Todo, &[2]), unit(2, Todo, &[])]).unwrap();
    assert_eq!(
        fresh.order,
        graph
            .order()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    assert!(graph.blocked(id(1)) && !graph.blocked(id(2)));
}
