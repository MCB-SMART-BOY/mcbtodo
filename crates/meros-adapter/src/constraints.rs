//! Candidate-state cross-object constraint prototype.
//!
//! Meros schemas validate each relation instance in isolation (role targets,
//! role bindings and per-instance multiplicity). They do not express:
//! - "every WorkUnit has exactly one project relation" across instances;
//! - equality between a WorkUnit's project and its parent Task's project;
//! - acyclicity of `depends_on` relations.
//!
//! This module stages a candidate in one Meros transaction and performs those
//! checks through public reads before committing. Nothing is written back to
//! the Vault; Vault remains the authority.

use std::fmt;

use meros::{MerosError, ObjectId, Store};

use crate::{
    error::AdapterError,
    graph::{GraphData, GraphError},
    model::{self, EntityKind, RefRel},
    projection::{Directory, ReverseDirectory, stage_records},
    snapshot::{Snapshot, SnapshotRecord},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstraintError {
    Adapter(AdapterError),
    Meros(MerosError),
    RelationCardinality {
        entity: String,
        relation: &'static str,
        expected: usize,
        actual: usize,
    },
    WorkUnitProjectMismatch {
        work_unit: String,
        project: String,
        parent_task: String,
        parent_project: String,
    },
    DependencyCycle {
        unresolved: String,
        witness: Box<[String]>,
    },
    DuplicateDependency {
        unit: String,
        prerequisite: String,
    },
    GraphStore(String),
    Graph(GraphError),
}

impl fmt::Display for ConstraintError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(error) => write!(formatter, "{error}"),
            Self::Meros(error) => write!(formatter, "meros error: {error}"),
            Self::RelationCardinality {
                entity,
                relation,
                expected,
                actual,
            } => write!(
                formatter,
                "{entity} has {actual} {relation} relation(s), expected {expected}"
            ),
            Self::WorkUnitProjectMismatch {
                work_unit,
                project,
                parent_task,
                parent_project,
            } => write!(
                formatter,
                "work unit {work_unit} belongs to project {project}, but parent task {parent_task} belongs to project {parent_project}"
            ),
            Self::DependencyCycle { witness, .. } => write!(
                formatter,
                "work-unit dependency cycle: {}",
                witness.join(" → ")
            ),
            Self::DuplicateDependency { unit, prerequisite } => write!(
                formatter,
                "work unit {unit} lists prerequisite {prerequisite} more than once"
            ),
            Self::Graph(e) => e.fmt(formatter),
            Self::GraphStore(message) => write!(formatter, "graph store error: {message}"),
        }
    }
}

impl std::error::Error for ConstraintError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Meros(e) => Some(e),
            Self::Graph(e) => Some(e),
            Self::Adapter(e) => Some(e),
            _ => None,
        }
    }
}

impl From<MerosError> for ConstraintError {
    fn from(error: MerosError) -> Self {
        Self::Meros(error)
    }
}

impl From<AdapterError> for ConstraintError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::Meros(error) => Self::Meros(error),
            other => Self::Adapter(other),
        }
    }
}

/// Result of successfully staging and validating a candidate snapshot.
pub struct ValidatedCandidate {
    pub store: Store,
    pub report: ConstraintReport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintReport {
    pub entities: usize,
    pub relations: usize,
    pub work_units: usize,
}

/// Stage objects and relations with only Meros per-instance schema checks.
///
/// This intentionally omits cross-object ownership and acyclicity checks so
/// tests can prove what Meros enforces by itself.
pub fn stage_with_meros_schema_only(snapshot: &Snapshot) -> Result<Store, AdapterError> {
    let mut store = model::adapter_model().store()?;
    meros::commit(&mut store, |tx| stage_records(tx, &snapshot.records, None))?;
    Ok(store)
}

/// Stage a candidate snapshot in one Meros transaction, validate cross-object
/// ownership and DAG constraints through public reads, commit on success and
/// roll back on any failure.
pub fn validate_candidate(snapshot: &Snapshot) -> Result<ValidatedCandidate, ConstraintError> {
    let mut store = model::adapter_model().store()?;
    let report = meros::commit(&mut store, |tx| -> Result<_, ConstraintError> {
        let (directory, reverse, relations) = stage_records(tx, &snapshot.records, None)?;
        let work_units = validate_ownership(tx, &directory, &reverse, &snapshot.records)?;
        validate_acyclic(tx, &reverse)?;
        Ok(ConstraintReport {
            entities: directory.len(),
            relations,
            work_units,
        })
    })?
    .value;
    Ok(ValidatedCandidate { store, report })
}

fn validate_ownership(
    store: &Store,
    directory: &Directory,
    reverse: &ReverseDirectory,
    records: &[SnapshotRecord],
) -> Result<usize, ConstraintError> {
    let mut count = 0;
    for record in records.iter().filter(|r| r.kind == EntityKind::WorkUnit) {
        count += 1;
        let work_unit = &record.id;
        let object_id = *directory.get(work_unit).ok_or_else(|| {
            ConstraintError::GraphStore(format!(
                "work unit {work_unit} missing from staging directory"
            ))
        })?;
        let project = single_target(store, RefRel::Project, "WorkUnit", work_unit, object_id)?;
        let parent_task =
            single_target(store, RefRel::ParentTask, "WorkUnit", work_unit, object_id)?;
        let parent_task_id = reverse
            .get(&parent_task)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| {
                ConstraintError::GraphStore("parent task missing from directory".into())
            })?;
        let parent_project =
            single_target(store, RefRel::Project, "Task", &parent_task_id, parent_task)?;
        if project != parent_project {
            let project_id = reverse
                .get(&project)
                .map(|(_, id)| id.clone())
                .unwrap_or_else(|| "unknown".to_owned());
            let parent_project_id = reverse
                .get(&parent_project)
                .map(|(_, id)| id.clone())
                .unwrap_or_else(|| "unknown".to_owned());
            return Err(ConstraintError::WorkUnitProjectMismatch {
                work_unit: work_unit.clone(),
                project: project_id,
                parent_task: parent_task_id,
                parent_project: parent_project_id,
            });
        }
    }
    Ok(count)
}

fn single_target(
    store: &Store,
    relation: RefRel,
    entity_kind: &str,
    entity_id: &str,
    object_id: ObjectId,
) -> Result<ObjectId, ConstraintError> {
    // Every schema registered by this adapter requires one target per instance.
    let mut targets = relation.links().targets(store, object_id)?;
    let first = targets.next();
    let actual = usize::from(first.is_some()) + targets.count();
    if let Some((_, target)) = first
        && actual == 1
    {
        return Ok(target);
    }
    Err(ConstraintError::RelationCardinality {
        entity: format!("{entity_kind} {entity_id}"),
        relation: relation.as_str(),
        expected: 1,
        actual,
    })
}

fn validate_acyclic(store: &Store, reverse: &ReverseDirectory) -> Result<(), ConstraintError> {
    match GraphData::from_store(store, reverse) {
        Ok(_) => Ok(()),
        Err(GraphError::Cycle {
            unresolved,
            witness,
        }) => Err(ConstraintError::DependencyCycle {
            unresolved,
            witness,
        }),
        Err(GraphError::DuplicateEdge { unit, prerequisite }) => {
            Err(ConstraintError::DuplicateDependency { unit, prerequisite })
        }
        Err(GraphError::Meros(error)) => Err(error.into()),
        Err(other) => Err(ConstraintError::Graph(other)),
    }
}
