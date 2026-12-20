//! WorkUnit dependency graph queries over Meros relation storage.
//!
//! Both snapshots and live business updates use the Meros DAG order.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use meros::{MerosError, ObjectId, Store};

use crate::{
    model::{EntityKind, KIND_WORK_UNIT, RefRel, WorkUnitPayload},
    projection::ReverseDirectory,
};

/// Graph error shape mirroring `mcbtodo_domain::GraphError` plus store errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    DuplicateUnit(String),
    Missing { unit: String, prerequisite: String },
    DuplicateEdge { unit: String, prerequisite: String },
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
            Self::Cycle(unit) => write!(
                formatter,
                "work-unit dependencies contain a cycle (unresolved work unit {unit})"
            ),
            Self::Store(message) => write!(formatter, "meros store error: {message}"),
        }
    }
}

impl std::error::Error for GraphError {}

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
            if statuses
                .insert(business_id.clone(), payload.status.clone())
                .is_some()
            {
                return Err(GraphError::DuplicateUnit(business_id.clone()));
            }
            objects.push((business_id.clone(), object_id));
        }

        let mut incoming: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let depends_on = RefRel::DependsOn.links();
        for (business_id, object_id) in objects {
            let mut prerequisites = BTreeSet::new();
            // A caller-supplied schema may allow an unbound target. Enumerate
            // instances first so such a dependency cannot silently disappear.
            for relation in store
                .involving_role(depends_on.schema(), "source", object_id)
                .map_err(store_error)?
            {
                let (_, target) = depends_on
                    .endpoints(store, relation)
                    .map_err(store_error)?
                    .ok_or_else(|| {
                        store_error(MerosError::MissingRole {
                            schema: depends_on.schema().into(),
                            role: "target".into(),
                        })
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

        // Borrow the directory strings. Store IDs are allocation order and
        // must never break ties between ready units.
        let dag = meros::dag::Dag::build(
            incoming
                .iter()
                .map(|(unit, deps)| (unit.as_str(), deps.iter().map(String::as_str))),
        )
        .map_err(|err| match err {
            meros::dag::DagError::Cycle(id) => GraphError::Cycle(id.into()),
            meros::dag::DagError::Missing { node, prerequisite } => GraphError::Missing {
                unit: node.into(),
                prerequisite: prerequisite.into(),
            },
            other => GraphError::Store(format!("invalid dependency graph: {other:?}")),
        })?;
        let order = dag.order().iter().map(|&id| id.to_owned()).collect();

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

fn store_error(error: MerosError) -> GraphError {
    GraphError::Store(error.to_string())
}
