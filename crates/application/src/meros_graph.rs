//! Production Meros graph query path for WorkUnit dependency queries.
//!
//! Vault Markdown remains authoritative. The adapter stages or incrementally
//! updates a read-only Meros Store generation from one captured projection,
//! and the dependency order, edges and blocked state are read from Meros
//! relations. WorkUnit titles still come from the Vault view captured with
//! that exact projection.
//!
//! The long-lived [`MerosWorkUnitGraph`] service owns its non-`Sync` Meros
//! store on a single owner thread and returns only owned application DTOs.

use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
};

use chrono_tz::Tz;
use mcbtodo_domain::{Id, WorkUnitGraphNode};
use mcbtodo_meros_adapter::{
    AdapterError, GraphData, GraphError, ImportOptions, ImportOutcome, ProjectionConsumer,
    ProjectionIndex,
};
use mcbtodo_vault::{
    Vault,
    projection::{CapturedProjection, ProjectionError, capture_projection},
};

use crate::{WorkUnitGraph, project_work_unit_graph};

/// Origin of a WorkUnit graph query result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkUnitGraphSource {
    Meros,
    VaultFallback,
}

/// Owned DTO returned by the long-lived Meros graph service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkUnitGraphQuery {
    pub graph: WorkUnitGraph,
    pub source: WorkUnitGraphSource,
    /// Published generation when the Meros path produced the graph.
    pub generation: Option<u64>,
    /// True when this query applied a transactional incremental update.
    pub updated: bool,
    /// True when this query rebuilt the store from scratch after a failure or
    /// identity/root change.
    pub rebuilt: bool,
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

const WORKER_NAME: &str = "mcbtodo-meros-graph";

enum Command {
    Query {
        root: PathBuf,
        timezone: Tz,
        reply: Sender<Result<WorkerSuccess, MerosGraphError>>,
    },
    Shutdown,
}

struct WorkerSuccess {
    graph: WorkUnitGraph,
    generation: u64,
    updated: bool,
    rebuilt: bool,
}

/// Long-lived WorkUnit graph service with a single owner thread for the
/// non-`Sync` Meros projection store.
pub struct MerosWorkUnitGraph {
    sender: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl MerosWorkUnitGraph {
    /// Start the owner thread. The thread owns a `ProjectionConsumer` and
    /// never shares Meros references with callers.
    pub fn new() -> Result<Self, MerosGraphError> {
        let (sender, receiver) = mpsc::channel::<Command>();
        let worker = thread::Builder::new()
            .name(WORKER_NAME.to_owned())
            .spawn(move || worker_loop(receiver))
            .map_err(|error| MerosGraphError::WorkerUnavailable(error.to_string()))?;
        Ok(Self {
            sender,
            worker: Some(worker),
        })
    }

    /// Query through the owner thread, falling back to the original Vault
    /// implementation when the Vault has no identity or the Meros path fails.
    pub fn query(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
    ) -> Result<WorkUnitGraphQuery, MerosGraphError> {
        let root = root.as_ref().to_owned();
        let (reply, response) = mpsc::channel();
        let sent = self
            .sender
            .send(Command::Query {
                root: root.clone(),
                timezone,
                reply,
            })
            .is_ok();
        if sent && let Ok(Ok(success)) = response.recv() {
            return Ok(WorkUnitGraphQuery {
                graph: success.graph,
                source: WorkUnitGraphSource::Meros,
                generation: Some(success.generation),
                updated: success.updated,
                rebuilt: success.rebuilt,
            });
        }
        vault_fallback_query(&root, timezone)
    }
}

impl Drop for MerosWorkUnitGraph {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn worker_loop(receiver: mpsc::Receiver<Command>) {
    let mut worker = OwnerWorker::new();
    while let Ok(command) = receiver.recv() {
        match command {
            Command::Query {
                root,
                timezone,
                reply,
            } => {
                let _ = reply.send(worker.query(&root, timezone));
            }
            Command::Shutdown => break,
        }
    }
}

struct OwnerWorker {
    consumer: Option<ProjectionConsumer>,
    root: Option<PathBuf>,
}

impl OwnerWorker {
    fn new() -> Self {
        Self {
            consumer: None,
            root: None,
        }
    }

    fn query(&mut self, root: &Path, timezone: Tz) -> Result<WorkerSuccess, MerosGraphError> {
        if self.root.as_deref() != Some(root) {
            // Different Vault roots never share a projection generation.
            self.consumer = None;
            self.root = Some(root.to_owned());
        }
        let captured = match capture_projection(root, timezone) {
            Ok(captured) => captured,
            Err(error) => {
                // Never keep a stale cache around after a failed observation.
                self.consumer = None;
                return Err(error.into());
            }
        };
        let captured_vault_id = captured.vault_id().to_owned();
        let content_digest = captured.records_digest().to_owned();
        let same_content = self.consumer.as_ref().is_some_and(|consumer| {
            consumer.vault_id() == Some(captured_vault_id.as_str())
                && consumer.content_digest() == Some(content_digest.as_str())
        });

        let mut updated = false;
        let mut rebuilt = false;
        if !same_content {
            let had_previous = self.consumer.is_some();
            let snapshot = mcbtodo_meros_adapter::snapshot::validate_snapshot_bytes(
                captured.manifest_bytes(),
                captured.records_bytes(),
            )?;
            let can_update = self
                .consumer
                .as_ref()
                .is_some_and(|consumer| consumer.vault_id() == Some(captured_vault_id.as_str()));
            let mut update_ok = false;
            if can_update {
                let result = self
                    .consumer
                    .as_mut()
                    .expect("checked above")
                    .update_snapshot(&snapshot, &ImportOptions::default());
                match result {
                    Ok(outcome) => {
                        updated = matches!(outcome, ImportOutcome::Published(_));
                        update_ok = true;
                    }
                    Err(_) => {
                        // Roll back visibility of the old generation; rebuild.
                        self.consumer = None;
                    }
                }
            } else {
                // Different vault identity or no current generation.
                self.consumer = None;
            }
            if !update_ok {
                let mut fresh = ProjectionConsumer::new();
                fresh.import_snapshot(&snapshot, &ImportOptions::default())?;
                self.consumer = Some(fresh);
                rebuilt = had_previous;
            }
        }

        let consumer = self
            .consumer
            .as_ref()
            .ok_or_else(|| MerosGraphError::Mismatch("projection unavailable".to_owned()))?;
        let summary = consumer.summary();
        if summary.vault_id != captured_vault_id || summary.content_digest != content_digest {
            self.consumer = None;
            return Err(MerosGraphError::Mismatch(format!(
                "consumer generation {} does not match captured vault/content",
                summary.generation
            )));
        }
        let data = match consumer.work_unit_graph() {
            Ok(data) => data,
            Err(error) => {
                self.consumer = None;
                return Err(error.into());
            }
        };
        let graph = match project_work_unit_graph_from_meros(&captured, &data) {
            Ok(graph) => graph,
            Err(error) => {
                self.consumer = None;
                return Err(error);
            }
        };
        Ok(WorkerSuccess {
            graph,
            generation: summary.generation,
            updated,
            rebuilt,
        })
    }
}

fn vault_fallback_query(root: &Path, timezone: Tz) -> Result<WorkUnitGraphQuery, MerosGraphError> {
    let vault = Vault::load(root, timezone).map_err(MerosGraphError::Vault)?;
    Ok(WorkUnitGraphQuery {
        graph: project_work_unit_graph(&vault),
        source: WorkUnitGraphSource::VaultFallback,
        generation: None,
        updated: false,
        rebuilt: false,
    })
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

fn contract_status(status: mcbtodo_domain::WorkUnitStatus) -> &'static str {
    use mcbtodo_domain::WorkUnitStatus;
    match status {
        WorkUnitStatus::Todo => "todo",
        WorkUnitStatus::InProgress => "in_progress",
        WorkUnitStatus::WaitingReview => "waiting_review",
        WorkUnitStatus::Completed => "completed",
        WorkUnitStatus::Cancelled => "cancelled",
    }
}
