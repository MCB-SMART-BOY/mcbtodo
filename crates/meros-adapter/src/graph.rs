//! WorkUnit dependency graph queries over Meros relation storage.
//!
//! Both snapshots and live business updates use the Meros DAG order.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use meros::{MerosError, Store};

use crate::{
    model::{EntityKind, RefRel, WORK_UNITS},
    projection::ReverseDirectory,
};

/// Graph error shape mirroring `mcbtodo_domain::GraphError` plus store errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    DuplicateUnit(String),
    Missing {
        unit: String,
        prerequisite: String,
    },
    DuplicateEdge {
        unit: String,
        prerequisite: String,
    },
    Cycle {
        unresolved: String,
        witness: Box<[String]>,
    },
    Meros(MerosError),
    Strict(meros::StrictEdgeError),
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
            Self::Cycle { witness, .. } => write!(
                formatter,
                "work-unit dependency cycle: {}",
                witness.join(" → ")
            ),
            Self::Meros(e) => e.fmt(formatter),
            Self::Strict(e) => e.fmt(formatter),
            Self::Store(message) => write!(formatter, "meros store error: {message}"),
        }
    }
}

impl std::error::Error for GraphError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Meros(e) => Some(e),
            Self::Strict(e) => Some(e),
            _ => None,
        }
    }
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
    /// Even an empty store must register the dependency schema. Each instance
    /// must bind exactly one source and one target, both WorkUnits.
    pub fn from_store(
        store: &Store,
        reverse: &ReverseDirectory,
    ) -> std::result::Result<Self, GraphError> {
        let mut incoming = BTreeMap::new();
        let mut statuses = BTreeMap::new();
        for object in WORK_UNITS.iter(store) {
            let (object_id, payload) = object.map_err(store_error)?;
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
            if statuses
                .insert(business_id.clone(), payload.status.clone())
                .is_some()
            {
                return Err(GraphError::DuplicateUnit(business_id.clone()));
            }
            incoming.insert(business_id.clone(), BTreeSet::new());
        }

        // A foreign schema can allow either endpoint to be absent. Traverse
        // the whole relation so a missing source cannot escape validation.
        let endpoint = |id, role: &str| {
            let (kind, uuid) = reverse.get(&id).ok_or_else(|| {
                GraphError::Store(format!(
                    "depends_on {role} is missing from the external directory"
                ))
            })?;
            if *kind != EntityKind::WorkUnit || store.type_key(id) != Some(WORK_UNITS.key()) {
                return Err(GraphError::Store(format!(
                    "depends_on {role} is not a work unit"
                )));
            }
            Ok(uuid)
        };
        for edge in RefRel::DependsOn
            .links()
            .strict_edges(store)
            .map_err(GraphError::Strict)?
        {
            let unit = endpoint(edge.source, "source")?;
            let prerequisite = endpoint(edge.target, "target")?;
            let dependencies = incoming.get_mut(unit).ok_or_else(|| {
                GraphError::Store(format!(
                    "depends_on source {unit} is missing from the store"
                ))
            })?;
            if !dependencies.insert(prerequisite.clone()) {
                return Err(GraphError::DuplicateEdge {
                    unit: unit.clone(),
                    prerequisite: prerequisite.clone(),
                });
            }
        }

        // Borrow the directory strings. Store IDs are allocation order and
        // must never break ties between ready units.
        let dag = meros::dag::Dag::build(
            incoming
                .iter()
                .map(|(unit, deps)| (unit.as_str(), deps.iter().map(String::as_str))),
        )
        .map_err(|err| match err {
            meros::dag::DagError::Cycle {
                unresolved,
                witness,
            } => GraphError::Cycle {
                unresolved: unresolved.into(),
                witness: witness.into_vec().into_iter().map(str::to_owned).collect(),
            },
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
    GraphError::Meros(error)
}
