//! WorkUnit dependency graph queries over Meros relation storage.
//!
//! The deterministic Kahn algorithm and error variants intentionally mirror
//! `mcbtodo_domain::TaskGraph`, including error precedence and the choice of
//! the first unresolved WorkUnit in a cycle.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use meros_core::{MerosError, ObjectId, Provenance, Store};
use serde_json::Value;

use crate::{
    model::{self, EntityKind, KIND_WORK_UNIT, SCHEMA_REF_DEPENDS_ON, WorkUnitPayload},
    projection::{Directory, ReverseDirectory},
};

/// Graph error shape mirroring `mcbtodo_domain::GraphError` plus store errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    DuplicateUnit(String),
    Missing { unit: String, prerequisite: String },
    DuplicateEdge { unit: String, prerequisite: String },
    MissingOverride(String),
    Cycle(String),
    Store(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateUnit(unit) => write!(formatter, "duplicate work unit {unit}"),
            Self::Missing { unit, prerequisite } => {
                write!(
                    formatter,
                    "work unit {unit} depends on missing work unit {prerequisite}"
                )
            }
            Self::DuplicateEdge { unit, prerequisite } => {
                write!(
                    formatter,
                    "work unit {unit} lists prerequisite {prerequisite} more than once"
                )
            }
            Self::MissingOverride(unit) => {
                write!(
                    formatter,
                    "cannot override dependencies for missing work unit {unit}"
                )
            }
            Self::Cycle(unit) => write!(
                formatter,
                "work-unit dependencies contain a cycle (unresolved work unit {unit})"
            ),
            Self::Store(message) => write!(formatter, "meros store error: {message}"),
        }
    }
}

impl std::error::Error for GraphError {}

/// One candidate WorkUnit input for parity comparison with `TaskGraph`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateUnit {
    pub id: String,
    pub status: String,
    pub depends_on: Vec<String>,
}

/// Deterministic graph result read from Meros objects and relations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphData {
    pub order: Vec<String>,
    pub incoming: BTreeMap<String, BTreeSet<String>>,
    pub statuses: BTreeMap<String, String>,
}

impl GraphData {
    /// Read WorkUnits and `depends_on` relations from the store and run the
    /// same deterministic topological algorithm as `mcbtodo_domain::TaskGraph`.
    pub fn from_store(
        store: &Store,
        reverse: &ReverseDirectory,
    ) -> std::result::Result<Self, GraphError> {
        let mut objects: Vec<(String, ObjectId)> = Vec::new();
        let mut statuses = BTreeMap::new();
        for object_id in store.objects_of_type(KIND_WORK_UNIT) {
            let (kind, business_id) = reverse.get(&object_id).ok_or_else(|| {
                GraphError::Store(format!(
                    "work-unit object {object_id:?} is missing from the external directory"
                ))
            })?;
            if *kind != EntityKind::WorkUnit {
                return Err(GraphError::Store(
                    "work-unit type key maps to a non-work-unit directory entry".to_owned(),
                ));
            }
            let payload = store
                .get::<WorkUnitPayload>(object_id)
                .map_err(store_error)?;
            statuses.insert(business_id.clone(), payload.status.clone());
            objects.push((business_id.clone(), object_id));
        }

        let mut incoming: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (business_id, object_id) in objects {
            let mut prerequisites = BTreeSet::new();
            let relations: Vec<ObjectId> = store
                .involving_role(SCHEMA_REF_DEPENDS_ON, "source", object_id)
                .map_err(store_error)?
                .collect();
            for relation in relations {
                let mut target = None;
                for (role, object) in store.bindings_of(relation).map_err(store_error)? {
                    if role == "target" {
                        target = Some(object);
                    }
                }
                let target = target.ok_or_else(|| {
                    GraphError::Store("depends_on relation has no target binding".to_owned())
                })?;
                let (target_kind, target_id) = reverse.get(&target).ok_or_else(|| {
                    GraphError::Store(
                        "depends_on target is missing from the external directory".to_owned(),
                    )
                })?;
                if *target_kind != EntityKind::WorkUnit {
                    return Err(GraphError::Store(
                        "depends_on target is not a work unit".to_owned(),
                    ));
                }
                if !prerequisites.insert(target_id.clone()) {
                    return Err(GraphError::DuplicateEdge {
                        unit: business_id,
                        prerequisite: target_id.clone(),
                    });
                }
            }
            incoming.insert(business_id, prerequisites);
        }

        let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut counts = BTreeMap::new();
        let mut ready = BTreeSet::new();
        for (unit, prerequisites) in &incoming {
            if prerequisites.is_empty() {
                ready.insert(unit.clone());
            }
            counts.insert(unit.clone(), prerequisites.len());
            for prerequisite in prerequisites {
                if !statuses.contains_key(prerequisite) {
                    return Err(GraphError::Missing {
                        unit: unit.clone(),
                        prerequisite: prerequisite.clone(),
                    });
                }
                outgoing
                    .entry(prerequisite.clone())
                    .or_default()
                    .push(unit.clone());
            }
        }
        let mut order = Vec::with_capacity(incoming.len());
        while let Some(unit) = ready.pop_first() {
            order.push(unit.clone());
            if let Some(dependents) = outgoing.get(&unit) {
                for dependent in dependents {
                    let count = counts.get_mut(dependent).expect("known dependent");
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent.clone());
                    }
                }
            }
        }
        if let Some((unit, _)) = counts.iter().find(|(_, count)| **count > 0) {
            return Err(GraphError::Cycle(unit.clone()));
        }

        Ok(Self {
            order,
            incoming,
            statuses,
        })
    }

    pub fn edges(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.incoming.iter().flat_map(|(unit, prerequisites)| {
            prerequisites
                .iter()
                .map(move |prerequisite| (prerequisite.as_str(), unit.as_str()))
        })
    }

    pub fn blocked(&self, unit: &str) -> bool {
        self.incoming.get(unit).is_some_and(|prerequisites| {
            prerequisites
                .iter()
                .any(|id| self.statuses[id] != "completed")
        })
    }

    pub fn direct_dependencies(&self, unit: &str) -> Option<&BTreeSet<String>> {
        self.incoming.get(unit)
    }

    pub fn transitive_dependencies(&self, unit: &str) -> Option<BTreeSet<String>> {
        if !self.incoming.contains_key(unit) {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = self
            .incoming
            .get(unit)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default();
        while let Some(next) = stack.pop() {
            if seen.insert(next.clone())
                && let Some(parents) = self.incoming.get(&next)
            {
                stack.extend(parents.iter().cloned());
            }
        }
        Some(seen)
    }

    pub fn transitive_dependents(&self, unit: &str) -> Option<BTreeSet<String>> {
        if !self.incoming.contains_key(unit) {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut stack = vec![unit.to_owned()];
        while let Some(next) = stack.pop() {
            for (dependent, prerequisites) in &self.incoming {
                if prerequisites.contains(&next) && seen.insert(dependent.clone()) {
                    stack.push(dependent.clone());
                }
            }
        }
        Some(seen)
    }
}

/// Candidate graph staged in a Meros Store and queried back from relations.
pub struct MerosTaskGraph {
    store: Store,
    directory: Directory,
    reverse: ReverseDirectory,
    graph: GraphData,
}

impl MerosTaskGraph {
    pub fn build(
        units: impl IntoIterator<Item = CandidateUnit>,
    ) -> std::result::Result<Self, GraphError> {
        Self::build_inner(units)
    }

    pub fn build_with_dependencies(
        units: impl IntoIterator<Item = CandidateUnit>,
        target: &str,
        dependencies: &[String],
    ) -> std::result::Result<Self, GraphError> {
        let units: Vec<CandidateUnit> = units.into_iter().collect();
        if !units.iter().any(|unit| unit.id == target) {
            return Err(GraphError::MissingOverride(target.to_owned()));
        }
        let units = units.into_iter().map(|mut unit| {
            if unit.id == target {
                unit.depends_on = dependencies.to_vec();
            }
            unit
        });
        Self::build_inner(units)
    }

    fn build_inner(
        units: impl IntoIterator<Item = CandidateUnit>,
    ) -> std::result::Result<Self, GraphError> {
        let mut incoming: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut statuses: BTreeMap<String, String> = BTreeMap::new();
        for unit in units {
            if statuses.insert(unit.id.clone(), unit.status).is_some() {
                return Err(GraphError::DuplicateUnit(unit.id));
            }
            let mut prerequisites = BTreeSet::new();
            for prerequisite in unit.depends_on {
                if !prerequisites.insert(prerequisite.clone()) {
                    return Err(GraphError::DuplicateEdge {
                        unit: unit.id,
                        prerequisite,
                    });
                }
            }
            incoming.insert(unit.id, prerequisites);
        }
        for (unit, prerequisites) in &incoming {
            for prerequisite in prerequisites {
                if !statuses.contains_key(prerequisite) {
                    return Err(GraphError::Missing {
                        unit: unit.clone(),
                        prerequisite: prerequisite.clone(),
                    });
                }
            }
        }

        let mut store = Store::new();
        model::register_adapter(&mut store).map_err(store_error)?;
        let mut directory = Directory::new();
        let mut reverse = ReverseDirectory::new();
        {
            let mut tx = store.begin_transaction();
            for (business_id, status) in &statuses {
                let object_id = tx
                    .insert(
                        WorkUnitPayload {
                            status: status.clone(),
                            attributes: Value::Null,
                        },
                        Provenance::Observed,
                    )
                    .map_err(store_error)?;
                directory.insert(business_id.clone(), object_id);
                reverse.insert(object_id, (EntityKind::WorkUnit, business_id.clone()));
            }
            for (unit, prerequisites) in &incoming {
                let source = directory[unit];
                for prerequisite in prerequisites {
                    tx.insert_relation(
                        SCHEMA_REF_DEPENDS_ON,
                        &[("source", source), ("target", directory[prerequisite])],
                        Provenance::Observed,
                    )
                    .map_err(store_error)?;
                }
            }
            tx.commit().map_err(store_error)?;
        }
        let graph = GraphData::from_store(&store, &reverse)?;
        Ok(Self {
            store,
            directory,
            reverse,
            graph,
        })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn directory(&self) -> &Directory {
        &self.directory
    }

    pub fn reverse_directory(&self) -> &ReverseDirectory {
        &self.reverse
    }

    pub fn graph(&self) -> &GraphData {
        &self.graph
    }

    pub fn order(&self) -> &[String] {
        &self.graph.order
    }

    pub fn edges(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.graph.edges()
    }

    pub fn blocked(&self, unit: &str) -> bool {
        self.graph.blocked(unit)
    }
}

fn store_error(error: MerosError) -> GraphError {
    GraphError::Store(error.to_string())
}
