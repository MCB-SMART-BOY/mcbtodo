//! Production Meros graph query path for WorkUnit dependency queries.
//!
//! Vault Markdown remains authoritative. The adapter stages a disposable
//! read-only Meros Store generation from one captured projection, and the
//! dependency order, edges and blocked state are read from Meros relations.
//! WorkUnit titles still come from the Vault view captured with that exact
//! projection.

use std::{collections::BTreeMap, fmt, path::Path};

use chrono_tz::Tz;
use mcbtodo_domain::{Id, WorkUnitGraphNode, WorkUnitStatus};
use mcbtodo_meros_adapter::{AdapterError, GraphData, GraphError, ProjectionIndex};
use mcbtodo_vault::{
    Vault,
    projection::{CapturedProjection, ProjectionError, capture_projection},
};

use crate::WorkUnitGraph;

/// Origin of a WorkUnit graph query result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkUnitGraphSource {
    Meros,
    VaultFallback,
}

/// Error from the Meros-backed graph query path.
#[derive(Debug)]
pub enum MerosGraphError {
    Projection(ProjectionError),
    Adapter(AdapterError),
    Graph(GraphError),
    Mismatch(String),
    WorkerUnavailable(String),
    Vault(anyhow::Error),
}

impl MerosGraphError {
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Projection(error) => Some(error.code()),
            Self::Adapter(error) => Some(error.code()),
            Self::Graph(_) | Self::Mismatch(_) | Self::WorkerUnavailable(_) | Self::Vault(_) => {
                None
            }
        }
    }
}

impl fmt::Display for MerosGraphError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Projection(error) => write!(formatter, "{error}"),
            Self::Adapter(error) => write!(formatter, "{error}"),
            Self::Graph(error) => write!(formatter, "{error}"),
            Self::Mismatch(message) => write!(formatter, "projection mismatch: {message}"),
            Self::WorkerUnavailable(message) => {
                write!(formatter, "Meros graph owner thread unavailable: {message}")
            }
            Self::Vault(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl std::error::Error for MerosGraphError {}

impl From<ProjectionError> for MerosGraphError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<AdapterError> for MerosGraphError {
    fn from(error: AdapterError) -> Self {
        Self::Adapter(error)
    }
}

impl From<GraphError> for MerosGraphError {
    fn from(error: GraphError) -> Self {
        Self::Graph(error)
    }
}

/// Query the WorkUnit graph through a fresh disposable Meros Store.
///
/// This is the single-shot path used by [`crate::VaultQueries`] outside the
/// long-lived Daemon service. Missing Vault identity or any adapter failure is
/// returned as an error so the caller can fall back to the Vault algorithm.
pub fn query_work_unit_graph_once(
    root: &Path,
    timezone: Tz,
) -> Result<WorkUnitGraph, MerosGraphError> {
    let captured = capture_projection(root, timezone)?;
    let index =
        ProjectionIndex::from_snapshot_bytes(captured.manifest_bytes(), captured.records_bytes())?;
    let data = index.work_unit_graph()?;
    project_work_unit_graph_from_meros(&captured, &data)
}

/// Build the application WorkUnit graph DTO from Meros relation data and the
/// captured Vault view from the same observation.
pub(crate) fn project_work_unit_graph_from_meros(
    captured: &CapturedProjection,
    data: &GraphData,
) -> Result<WorkUnitGraph, MerosGraphError> {
    let vault = captured.vault();
    verify_vault_matches_graph(vault, data)?;

    let mut dependents = BTreeMap::<Id, Vec<Id>>::new();
    let mut prerequisites_by_id = BTreeMap::<Id, Vec<Id>>::new();
    for (unit, prerequisites) in &data.incoming {
        let unit_id = parse_id(unit)?;
        let mut parsed = Vec::with_capacity(prerequisites.len());
        for prerequisite in prerequisites {
            let prerequisite_id = parse_id(prerequisite)?;
            dependents.entry(prerequisite_id).or_default().push(unit_id);
            parsed.push(prerequisite_id);
        }
        prerequisites_by_id.insert(unit_id, parsed);
    }

    let mut nodes = Vec::with_capacity(data.order.len());
    for unit in &data.order {
        let id = parse_id(unit)?;
        let document = vault.work_unit(id).ok_or_else(|| {
            MerosGraphError::Mismatch(format!(
                "WorkUnit {id} is present in the Meros graph but missing from the captured Vault"
            ))
        })?;
        nodes.push(WorkUnitGraphNode {
            id,
            title: document.title.clone(),
            blocked: data.blocked(unit),
            prerequisites: prerequisites_by_id.remove(&id).unwrap_or_default(),
            dependents: dependents.remove(&id).unwrap_or_default(),
        });
    }
    Ok(WorkUnitGraph { nodes })
}

fn verify_vault_matches_graph(vault: &Vault, data: &GraphData) -> Result<(), MerosGraphError> {
    if data.order.len() != data.statuses.len() || data.order.len() != data.incoming.len() {
        return Err(MerosGraphError::Mismatch(
            "Meros graph maps disagree on the WorkUnit set".to_owned(),
        ));
    }
    if vault.work_units().count() != data.statuses.len() {
        return Err(MerosGraphError::Mismatch(format!(
            "captured Vault has {} WorkUnits but the Meros generation has {}",
            vault.work_units().count(),
            data.statuses.len()
        )));
    }
    for (id_text, status) in &data.statuses {
        let id = parse_id(id_text)?;
        let document = vault.work_unit(id).ok_or_else(|| {
            MerosGraphError::Mismatch(format!(
                "WorkUnit {id} exists in the Meros generation but not in the captured Vault"
            ))
        })?;
        if contract_status(document.data.status) != status {
            return Err(MerosGraphError::Mismatch(format!(
                "WorkUnit {id} status differs between captured Vault ({}) and Meros generation ({status})",
                contract_status(document.data.status)
            )));
        }
    }
    Ok(())
}

fn parse_id(value: &str) -> Result<Id, MerosGraphError> {
    Id::parse_str(value).map_err(|error| {
        MerosGraphError::Mismatch(format!("invalid business UUID {value:?}: {error}"))
    })
}

fn contract_status(status: WorkUnitStatus) -> &'static str {
    match status {
        WorkUnitStatus::Todo => "todo",
        WorkUnitStatus::InProgress => "in_progress",
        WorkUnitStatus::WaitingReview => "waiting_review",
        WorkUnitStatus::Completed => "completed",
        WorkUnitStatus::Cancelled => "cancelled",
    }
}
