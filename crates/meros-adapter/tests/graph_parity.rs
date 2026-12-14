use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono_tz::UTC;
use mcbtodo_domain::{
    GraphError as DomainGraphError, Id, Priority, TaskGraph, WorkUnit, WorkUnitStatus,
};
use mcbtodo_meros_adapter::model::{KIND_WORK_UNIT, SCHEMA_REF_DEPENDS_ON};
use mcbtodo_meros_adapter::snapshot::read_snapshot_dir;
use mcbtodo_meros_adapter::{
    CandidateUnit, GraphError as AdapterGraphError, MerosTaskGraph, ProjectionIndex,
};
use mcbtodo_vault::Vault;
use mcbtodo_vault::projection::export_projection;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParityError {
    DuplicateUnit(Id),
    Missing { unit: Id, prerequisite: Id },
    DuplicateEdge { unit: Id, prerequisite: Id },
    MissingOverride(Id),
    Cycle(Id),
    Store(String),
}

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

fn candidate(unit: &WorkUnit) -> CandidateUnit {
    CandidateUnit {
        id: unit.id.to_string(),
        status: status_name(unit.status).to_owned(),
        depends_on: unit.depends_on.iter().map(ToString::to_string).collect(),
    }
}

fn map_domain(error: DomainGraphError) -> ParityError {
    match error {
        DomainGraphError::DuplicateUnit(id) => ParityError::DuplicateUnit(id),
        DomainGraphError::Missing { unit, prerequisite } => {
            ParityError::Missing { unit, prerequisite }
        }
        DomainGraphError::DuplicateEdge { unit, prerequisite } => {
            ParityError::DuplicateEdge { unit, prerequisite }
        }
        DomainGraphError::MissingOverride(id) => ParityError::MissingOverride(id),
        DomainGraphError::Cycle(id) => ParityError::Cycle(id),
    }
}

fn map_adapter(error: AdapterGraphError) -> ParityError {
    let parse = |value: &str| Id::parse_str(value).expect("adapter returns UUID strings");
    match error {
        AdapterGraphError::DuplicateUnit(unit) => ParityError::DuplicateUnit(parse(&unit)),
        AdapterGraphError::Missing { unit, prerequisite } => ParityError::Missing {
            unit: parse(&unit),
            prerequisite: parse(&prerequisite),
        },
        AdapterGraphError::DuplicateEdge { unit, prerequisite } => ParityError::DuplicateEdge {
            unit: parse(&unit),
            prerequisite: parse(&prerequisite),
        },
        AdapterGraphError::MissingOverride(unit) => ParityError::MissingOverride(parse(&unit)),
        AdapterGraphError::Cycle(unit) => ParityError::Cycle(parse(&unit)),
        AdapterGraphError::Store(message) => ParityError::Store(message),
    }
}

fn assert_parity(units: Vec<WorkUnit>) -> TaskGraph {
    let expected = TaskGraph::build(&units).expect("test case builds a valid domain graph");
    let candidates = units.iter().map(candidate).collect::<Vec<_>>();
    let actual = MerosTaskGraph::build(candidates).expect("adapter builds a valid graph");
    let expected_order = expected
        .order()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(actual.order(), expected_order.as_slice(), "order mismatch");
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
        assert_eq!(
            actual.graph().blocked(&unit.id.to_string()),
            expected.blocked(unit.id),
            "GraphData blocked mismatch for {}",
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

fn assert_error_parity(
    units: Vec<WorkUnit>,
    override_target: Option<(Id, Vec<Id>)>,
) -> (ParityError, ParityError) {
    let expected = match &override_target {
        Some((target, deps)) => {
            TaskGraph::build_with_dependencies(&units, *target, deps).map(|_| ())
        }
        None => TaskGraph::build(&units).map(|_| ()),
    }
    .expect_err("domain graph must fail");
    let candidates = units.iter().map(candidate).collect::<Vec<_>>();
    let actual = match &override_target {
        Some((target, deps)) => {
            let deps = deps.iter().map(ToString::to_string).collect::<Vec<_>>();
            MerosTaskGraph::build_with_dependencies(candidates, &target.to_string(), &deps)
                .map(|_| ())
        }
        None => MerosTaskGraph::build(candidates).map(|_| ()),
    }
    .expect_err("adapter graph must fail");
    let expected = map_domain(expected);
    let actual = map_adapter(actual);
    assert_eq!(actual, expected, "error mismatch");
    assert!(!matches!(actual, ParityError::Store(_)));
    (expected, actual)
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
    let actual =
        MerosTaskGraph::build(diamond().iter().map(candidate).collect::<Vec<_>>()).unwrap();
    assert_eq!(
        actual.graph().transitive_dependencies(&id(4).to_string()),
        Some(BTreeSet::from([
            id(1).to_string(),
            id(2).to_string(),
            id(3).to_string()
        ]))
    );
    assert_eq!(
        actual.graph().transitive_dependents(&id(1).to_string()),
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
fn parity_for_duplicate_and_missing_errors_with_order() {
    assert_error_parity(
        vec![
            unit(1, WorkUnitStatus::Todo, &[]),
            unit(1, WorkUnitStatus::Todo, &[]),
        ],
        None,
    );
    // Duplicate unit is detected before missing dependency validation.
    assert_error_parity(
        vec![
            unit(1, WorkUnitStatus::Todo, &[99]),
            unit(1, WorkUnitStatus::Todo, &[]),
        ],
        None,
    );
    // Duplicate edge is detected before missing dependency validation.
    assert_error_parity(
        vec![
            unit(1, WorkUnitStatus::Todo, &[2, 2]),
            unit(2, WorkUnitStatus::Todo, &[]),
        ],
        None,
    );
    assert_error_parity(vec![unit(1, WorkUnitStatus::Todo, &[99, 99])], None);
    // Missing dependency scans sorted units, then sorted prerequisites.
    let (expected, _) = assert_error_parity(
        vec![
            unit(3, WorkUnitStatus::Todo, &[99]),
            unit(1, WorkUnitStatus::Todo, &[98]),
        ],
        None,
    );
    assert_eq!(
        expected,
        ParityError::Missing {
            unit: id(1),
            prerequisite: id(98)
        }
    );
}

#[test]
fn parity_for_cycle_uses_first_sorted_unresolved_unit() {
    let (expected, _) = assert_error_parity(
        vec![
            unit(4, WorkUnitStatus::Todo, &[3]),
            unit(2, WorkUnitStatus::Todo, &[1]),
            unit(1, WorkUnitStatus::Todo, &[2]),
            unit(3, WorkUnitStatus::Todo, &[4]),
            unit(5, WorkUnitStatus::Completed, &[]),
        ],
        None,
    );
    assert_eq!(expected, ParityError::Cycle(id(1)));

    let (expected, _) = assert_error_parity(vec![unit(7, WorkUnitStatus::Todo, &[7])], None);
    assert_eq!(expected, ParityError::Cycle(id(7)));
}

#[test]
fn parity_for_overrides() {
    let base = || {
        vec![
            unit(1, WorkUnitStatus::Completed, &[]),
            unit(2, WorkUnitStatus::InProgress, &[1]),
            unit(3, WorkUnitStatus::Todo, &[1]),
        ]
    };
    // Valid override: 3 now depends on 2.
    let expected = TaskGraph::build_with_dependencies(&base(), id(3), &[id(2)]).unwrap();
    let actual = MerosTaskGraph::build_with_dependencies(
        base().iter().map(candidate).collect::<Vec<_>>(),
        &id(3).to_string(),
        &[id(2).to_string()],
    )
    .unwrap();
    assert_eq!(
        actual
            .order()
            .iter()
            .map(|value| Id::parse_str(value).unwrap())
            .collect::<Vec<_>>(),
        expected.order()
    );
    assert!(actual.blocked(&id(3).to_string()) == expected.blocked(id(3)));

    // Override removing dependencies.
    let expected = TaskGraph::build_with_dependencies(&base(), id(2), &[]).unwrap();
    let actual = MerosTaskGraph::build_with_dependencies(
        base().iter().map(candidate).collect::<Vec<_>>(),
        &id(2).to_string(),
        &[],
    )
    .unwrap();
    assert_eq!(
        actual
            .order()
            .iter()
            .map(|value| Id::parse_str(value).unwrap())
            .collect::<Vec<_>>(),
        expected.order()
    );
    assert_eq!(actual.blocked(&id(2).to_string()), expected.blocked(id(2)));

    // Missing override target is checked before duplicate units.
    let (expected, _) = assert_error_parity(
        vec![
            unit(1, WorkUnitStatus::Todo, &[]),
            unit(1, WorkUnitStatus::Todo, &[]),
        ],
        Some((id(42), vec![id(1)])),
    );
    assert_eq!(expected, ParityError::MissingOverride(id(42)));

    assert_error_parity(base(), Some((id(3), vec![id(1), id(1)])));
    assert_error_parity(base(), Some((id(3), vec![id(99)])));
    assert_error_parity(base(), Some((id(3), vec![id(3)])));
}
