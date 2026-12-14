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

use meros_core::{MerosError, ObjectId, Store};

use crate::{
    error::AdapterError,
    graph::{GraphData, GraphError},
    model::{self, EntityKind, SCHEMA_REF_PARENT_TASK, SCHEMA_REF_PROJECT},
    projection::{
        Directory, ReverseDirectory, insert_record, insert_relations, validate_staging_identities,
    },
    snapshot::Snapshot,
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
        first_remaining: String,
    },
    DuplicateDependency {
        unit: String,
        prerequisite: String,
    },
    GraphStore(String),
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
            Self::DependencyCycle { first_remaining } => write!(
                formatter,
                "work-unit dependencies contain a cycle (unresolved work unit {first_remaining})"
            ),
            Self::DuplicateDependency { unit, prerequisite } => write!(
                formatter,
                "work unit {unit} lists prerequisite {prerequisite} more than once"
            ),
            Self::GraphStore(message) => write!(formatter, "graph store error: {message}"),
        }
    }
}

impl std::error::Error for ConstraintError {}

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
/// tests can prove what meros-core enforces by itself.
pub fn stage_with_meros_schema_only(snapshot: &Snapshot) -> Result<Store, AdapterError> {
    validate_staging_identities(snapshot)?;
    let mut store = Store::new();
    model::register_adapter(&mut store)?;
    let mut directory = Directory::new();
    {
        let mut tx = store.begin_transaction();
        for record in &snapshot.records {
            let object_id = insert_record(&mut tx, record)?;
            directory.insert(record.id.clone(), object_id);
        }
        insert_relations(&mut tx, &snapshot.records, &directory)?;
        tx.commit()?;
    }
    Ok(store)
}

/// Stage a candidate snapshot in one Meros transaction, validate cross-object
/// ownership and DAG constraints through public reads, commit on success and
/// roll back on any failure.
pub fn validate_candidate(snapshot: &Snapshot) -> Result<ValidatedCandidate, ConstraintError> {
    validate_staging_identities(snapshot).map_err(ConstraintError::from)?;
    let mut store = Store::new();
    model::register_adapter(&mut store).map_err(ConstraintError::Meros)?;
    let mut directory = Directory::new();
    let mut reverse = ReverseDirectory::new();
    let work_unit_ids: Vec<String> = snapshot
        .records
        .iter()
        .filter(|record| record.kind == EntityKind::WorkUnit)
        .map(|record| record.id.clone())
        .collect();

    let mut tx = store.begin_transaction();
    for record in &snapshot.records {
        let object_id = insert_record(&mut tx, record).map_err(|error| {
            tx.rollback();
            ConstraintError::Meros(error)
        })?;
        directory.insert(record.id.clone(), object_id);
        reverse.insert(object_id, (record.kind, record.id.clone()));
    }
    let relation_count = match insert_relations(&mut tx, &snapshot.records, &directory) {
        Ok(count) => count,
        Err(error) => {
            tx.rollback();
            return Err(ConstraintError::from(error));
        }
    };

    let validation = validate_ownership(&tx, &directory, &reverse, &work_unit_ids).and_then(|()| {
        validate_acyclic(&tx, &reverse)?;
        Ok(())
    });
    if let Err(error) = validation {
        tx.rollback();
        return Err(error);
    }
    tx.commit().map_err(ConstraintError::Meros)?;

    Ok(ValidatedCandidate {
        store,
        report: ConstraintReport {
            entities: snapshot.records.len(),
            relations: relation_count,
            work_units: work_unit_ids.len(),
        },
    })
}

fn validate_ownership(
    store: &Store,
    directory: &Directory,
    reverse: &ReverseDirectory,
    work_unit_ids: &[String],
) -> Result<(), ConstraintError> {
    for work_unit in work_unit_ids {
        let object_id = *directory.get(work_unit).ok_or_else(|| {
            ConstraintError::GraphStore(format!(
                "work unit {work_unit} missing from staging directory"
            ))
        })?;
        let project = single_target(
            store,
            SCHEMA_REF_PROJECT,
            "project",
            "WorkUnit",
            work_unit,
            object_id,
        )?;
        let parent_task = single_target(
            store,
            SCHEMA_REF_PARENT_TASK,
            "parent_task",
            "WorkUnit",
            work_unit,
            object_id,
        )?;
        let parent_task_id = reverse
            .get(&parent_task)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| {
                ConstraintError::GraphStore("parent task missing from directory".into())
            })?;
        let parent_project = single_target(
            store,
            SCHEMA_REF_PROJECT,
            "project",
            "Task",
            &parent_task_id,
            parent_task,
        )?;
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
    Ok(())
}

fn single_target(
    store: &Store,
    schema_key: &'static str,
    relation_name: &'static str,
    entity_kind: &str,
    entity_id: &str,
    object_id: ObjectId,
) -> Result<ObjectId, ConstraintError> {
    let relations: Vec<ObjectId> = store
        .involving_role(schema_key, "source", object_id)
        .map_err(ConstraintError::Meros)?
        .collect();
    if relations.len() != 1 {
        return Err(ConstraintError::RelationCardinality {
            entity: format!("{entity_kind} {entity_id}"),
            relation: relation_name,
            expected: 1,
            actual: relations.len(),
        });
    }
    relation_target(store, relations[0])
}

fn relation_target(store: &Store, relation: ObjectId) -> Result<ObjectId, ConstraintError> {
    let mut target = None;
    for (role, object) in store
        .bindings_of(relation)
        .map_err(ConstraintError::Meros)?
    {
        if role == "target" {
            target = Some(object);
        }
    }
    target.ok_or_else(|| {
        ConstraintError::Meros(MerosError::MissingRole {
            schema: "target".to_owned(),
            role: "target".to_owned(),
        })
    })
}

fn validate_acyclic(store: &Store, reverse: &ReverseDirectory) -> Result<(), ConstraintError> {
    match GraphData::from_store(store, reverse) {
        Ok(_) => Ok(()),
        Err(GraphError::Cycle(first_remaining)) => {
            Err(ConstraintError::DependencyCycle { first_remaining })
        }
        Err(GraphError::DuplicateEdge { unit, prerequisite }) => {
            Err(ConstraintError::DuplicateDependency { unit, prerequisite })
        }
        Err(GraphError::Store(message)) => Err(ConstraintError::GraphStore(message)),
        Err(other) => Err(ConstraintError::GraphStore(other.to_string())),
    }
}
