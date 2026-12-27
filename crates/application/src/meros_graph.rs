//! Production Meros graph query path for WorkUnit dependency queries.
//!
//! Vault Markdown remains authoritative. The live adapter consumes typed
//! changes to direct dependencies and statuses. Snapshot consumers validate
//! the v1 exchange contract. Both use titles from the same Vault observation.
//!
//! The long-lived [`MerosWorkUnitGraph`] service owns its non-`Sync` Meros
//! store on a single owner thread and returns only owned application DTOs.

use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use chrono_tz::Tz;
use mcbtodo_domain::{Id, WorkUnitGraphNode, time::DateSpan};
pub use mcbtodo_meros_adapter::runtime::RuntimeError;
use mcbtodo_meros_adapter::{
    AdapterError, GraphData, GraphError, ImportOptions, ImportOutcome, ProjectionConsumer,
    ProjectionIndex,
    runtime::{Runtime, Ticket},
    snapshot::ValidatedSnapshot,
};
use mcbtodo_vault::{
    CaptureMode, PersistedDocument, PlanEdit, PlanResult, Vault, VaultObservation, VaultSession,
    WriteError,
    projection::{CaptureTimings, ProjectionError, ProjectionReader, capture_projection},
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
    Runtime(RuntimeError),
    Vault(anyhow::Error),
}

impl MerosGraphError {
    /// A failed refresh cannot change a durable decision. Return only the
    /// actionable category to clients, leaving internal evidence on the host.
    pub fn warning(&self) -> mcbtodo_domain::ProjectionWarning {
        use mcbtodo_domain::ProjectionWarning::*;
        match self {
            Self::Adapter(AdapterError::Meros(_))
            | Self::Runtime(_)
            | Self::WorkerUnavailable(_) => StoreUnavailable,
            Self::Graph(_) | Self::Mismatch(_) | Self::Adapter(_) => InvalidGraph,
            Self::Projection(error) if error.graph().is_some() => InvalidGraph,
            Self::Projection(_) | Self::Vault(_) => RefreshFailed,
        }
    }

    /// A failed owner cannot serve another request. Reopen from the Vault.
    pub fn owner_stopped(&self) -> bool {
        matches!(
            self,
            Self::Runtime(
                RuntimeError::Closed | RuntimeError::ResponseLost | RuntimeError::OwnerPanicked
            )
        )
    }

    // Never mask an incomplete, locked or unstable observation with a single
    // unverified read. A missing identity still permits a local Vault query.
    pub(crate) fn requires_failure(&self) -> bool {
        matches!(self,Self::Projection(err) if err.code()!=mcbtodo_vault::projection::codes::MISSING_VAULT_ID)
    }

    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Projection(error) => Some(error.code()),
            Self::Adapter(error) => Some(error.code()),
            Self::Graph(_)
            | Self::Mismatch(_)
            | Self::Runtime(_)
            | Self::WorkerUnavailable(_)
            | Self::Vault(_) => None,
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
            Self::Runtime(error) => error.fmt(formatter),
            Self::WorkerUnavailable(message) => {
                write!(formatter, "Meros graph owner thread unavailable: {message}")
            }
            Self::Vault(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl std::error::Error for MerosGraphError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Projection(e) => Some(e),
            Self::Adapter(e) => Some(e),
            Self::Graph(e) => Some(e),
            Self::Runtime(e) => Some(e),
            Self::Vault(e) => Some(e.as_ref()),
            Self::Mismatch(_) | Self::WorkerUnavailable(_) => None,
        }
    }
}

impl From<RuntimeError> for MerosGraphError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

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
    project_work_unit_graph_from_meros(captured.vault(), &data)
}

const WORKER_NAME: &str = "mcbtodo-meros-graph";

/// A reset has no base. Matching clients receive only changed positions.
/// Reminders remain daemon-local and search reuses the ordered outline.
#[derive(Debug)]
pub struct ViewUpdate {
    pub base: Option<Id>,
    pub version: Id,
    /// All rows use final positions. Insertions are a subset of these rows.
    pub graph: Vec<(usize, WorkUnitGraphNode)>,
    /// With a known base and unchanged graph titles and edges, send only
    /// (index, UUID, status, blocked). Never mixed with full graph rows or moves.
    pub graph_state: Vec<(usize, Id, mcbtodo_domain::WorkUnitStatus, bool)>,
    pub outline: Vec<(usize, crate::OutlineItem)>,
    /// Removed rows carry positions and identities from the previous version.
    /// Moving an item is a removal followed by an insertion of the same UUID.
    pub graph_removed: Vec<(usize, Id)>,
    pub outline_removed: Vec<(usize, Id)>,
    pub graph_inserted: Vec<usize>,
    pub outline_inserted: Vec<usize>,
    pub calendar: Option<Vec<crate::CalendarItem>>,
    /// Position-preserving rows for a matching window, mutually exclusive with a reset.
    pub calendar_rows: Vec<(usize, crate::CalendarItem)>,
    pub reminders: Option<Vec<crate::ReminderSummary>>,
    pub timings: GraphTimings,
}

/// A successful Vault publication. Projection failure requires a new read,
/// never another application of the edits. The views can also include changes
/// from other writers to this session since the client's base.
#[derive(Debug)]
pub struct PublishedPlan {
    pub plan: PlanResult,
    pub views: Result<ViewUpdate, MerosGraphError>,
}

/// A daemon without a foreground calendar still needs validated reminders.
/// No Vault Arc escapes, so the next write can patch the session in place.
#[derive(Debug)]
pub struct ReminderUpdate {
    pub source_revision: u64,
    pub reminders: Vec<crate::ReminderSummary>,
    pub capture: CaptureTimings,
}

impl From<VaultObservation> for ReminderUpdate {
    fn from(observation: VaultObservation) -> Self {
        Self {
            source_revision: observation.changes.revision,
            reminders: crate::project_reminders(&observation.vault),
            capture: observation.timings,
        }
    }
}

#[derive(Debug)]
pub enum CommandUpdate {
    /// An operation confined to the private plan catalogue.
    Unchanged,
    Views(Box<ViewUpdate>),
    Reminders(Box<ReminderUpdate>),
}

/// A durable business command and the requested follow-up projection. A
/// projection error never means the caller should resubmit the write.
#[derive(Debug)]
pub struct PublishedCommand<T = PersistedDocument> {
    pub feedback: T,
    pub update: Result<CommandUpdate, MerosGraphError>,
    pub owner_wait_ns: u64,
    /// Includes validation and publication. A pinned observation also counts
    /// here and in capture_ns. Excludes consumer projection.
    pub write_ns: u64,
    /// Session write counters are available even without an active window.
    pub writes: CaptureTimings,
}

impl<T> PublishedCommand<T> {
    pub fn views(&self) -> Result<Option<&ViewUpdate>, &MerosGraphError> {
        self.update.as_ref().map(|update| match update {
            CommandUpdate::Views(views) => Some(views.as_ref()),
            CommandUpdate::Reminders(_) | CommandUpdate::Unchanged => None,
        })
    }
}

pub type CommandTicket<T = PersistedDocument> =
    Ticket<Result<Arc<PublishedCommand<T>>, WriteError>>;

type CommandResult<T> = Result<(T, Option<Result<VaultObservation, ProjectionError>>), WriteError>;

pub type PlanTicket = Ticket<Result<Arc<PublishedPlan>, WriteError>>;
pub type ViewTicket = Ticket<Result<Arc<ViewUpdate>, MerosGraphError>>;

/// Times in ns. Capture includes the nested Vault stages. Writes accumulate
/// across commands before the request and are separate from query latency.
#[derive(Default, Debug, serde::Serialize)]
pub struct GraphTimings {
    /// From dispatch to execution, including admission and time in the FIFO.
    pub owner_wait_ns: u64,
    /// (before, after) for this store only. None when no transaction ran.
    pub store_commit: Option<(u64, u64)>,
    pub vault: CaptureTimings,
    pub writes: CaptureTimings,
    pub source_revision: u64,
    /// Matched and external revisions include intermediate write-side refreshes.
    pub committed: usize,
    pub external: usize,
    /// Successful durable publications. A publication can cover several UUIDs.
    pub publications: usize,
    /// SHA-256 of the one journaled decision matched by this incremental update.
    pub decision_id: Option<String>,
    pub mapped: usize,
    /// Verified net relationship edits. None means the consumer must reconcile.
    pub trusted_edges: Option<usize>,
    pub removed: usize,
    pub mapping_ns: u64,
    /// Included in mapping_ns when observing a live batch.
    pub daily_ns: u64,
    pub capture_ns: u64,
    pub snapshot_validation_ns: u64,
    pub validated_records: usize,
    pub update_ns: u64,
    /// Query and build the graph cache or patch the previous one.
    pub graph_ns: u64,
    pub outline_ns: u64,
    pub calendar_ns: u64,
    pub calendar_work: CalendarStats,
    pub reminders_ns: u64,
    pub topology_rebuilt: bool,
    pub blocked_rechecks: usize,
    /// Clone the finished graph into an owned response.
    pub response_ns: u64,
    pub records_bytes: usize,
    pub manifest_bytes: usize,
}

struct WorkerSuccess {
    timings: GraphTimings,
    graph: WorkUnitGraph,
    generation: u64,
    updated: bool,
    rebuilt: bool,
}

/// Read-only during a single owner turn. No snapshot escapes to connection
/// threads and the capture cannot advance between the query and its subscribers.
pub struct WorkspaceRead<'a> {
    index: &'a mut daily::Index,
    current: &'a VaultObservation,
    stats: &'a mut CalendarStats,
}

impl WorkspaceRead<'_> {
    pub fn vault(&self) -> &Vault {
        &self.current.vault
    }

    pub fn calendar(
        &mut self,
        window: DateSpan,
        timezone: Tz,
    ) -> anyhow::Result<Vec<crate::CalendarItem>> {
        if self.vault().timezone() != timezone {
            // A caller's display zone must never replace the workspace baseline.
            self.stats.full += 1;
            return crate::project_calendar_in_timezone(self.vault(), window, timezone);
        }
        self.index.calendar(self.current, window, self.stats)
    }
}

/// The source cursor and the subscriber delta describe exactly the same read.
/// A lookup error belongs in T so subscribers still get the validated changes.
#[derive(Debug)]
pub struct ReadUpdate<T> {
    pub page: T,
    pub subscribers: Option<CommandUpdate>,
    pub source_revision: u64,
    pub capture: CaptureTimings,
    pub capture_ns: u64,
    pub query_ns: u64,
    pub calendar_work: CalendarStats,
}
pub type ReadTicket<T> = Ticket<Result<ReadUpdate<T>, MerosGraphError>>;

/// Long-lived WorkUnit graph service with a single owner thread for the
/// non-`Sync` Meros projection store.
pub struct MerosWorkUnitGraph {
    session: VaultSession,
    owner: Owner,
}

impl MerosWorkUnitGraph {
    /// Use typed changes against the previous verified source revision.
    pub fn new() -> Result<Self, MerosGraphError> {
        Self::start_live(VaultSession::default())
    }

    /// Use local incremental write checks when the Vault has sufficient
    /// evidence for them. The default constructor always uses full preflight.
    pub fn local_incremental() -> Result<Self, MerosGraphError> {
        Self::start_live(VaultSession::local_incremental())
    }

    /// For a single local writer. Out-of-band edits can escape detection
    /// between audits if their notifications are lost.
    pub fn managed() -> Result<Self, MerosGraphError> {
        Self::start_live(VaultSession::managed())
    }

    /// Check unacknowledged session evidence before serving a cached reply.
    /// The caller also checks the publication lock.
    pub fn can_replay(&self) -> bool {
        self.session.can_replay()
    }

    /// Bind a configured live session to one runtime owner. All queries and
    /// commands on this service observe the same publication sequence.
    pub fn start_live(session: VaultSession) -> Result<Self, MerosGraphError> {
        Ok(Self {
            session,
            owner: Owner::Live(Self::spawn()?),
        })
    }

    /// Full v1 exchange path for independent comparisons.
    pub fn snapshot() -> Result<Self, MerosGraphError> {
        Ok(Self {
            session: VaultSession::measure_uncached(),
            owner: Owner::Snapshot(Self::spawn()?),
        })
    }

    /// Only commands created here can supply receipts to this graph reader.
    pub fn commands(&self, root: impl AsRef<Path>, timezone: Tz) -> crate::VaultCommands {
        let mut commands = crate::VaultCommands::new(root, timezone);
        commands.session = Some(self.session.clone());
        commands
    }

    fn spawn<S: Default + 'static>() -> Result<Runtime<S>, MerosGraphError> {
        Runtime::new(WORKER_NAME, 64, S::default)
            .map_err(|error| MerosGraphError::WorkerUnavailable(error.to_string()))
    }

    fn live(&self) -> Result<&Runtime<live::Worker>, MerosGraphError> {
        match &self.owner {
            Owner::Live(worker) => Ok(worker),
            Owner::Snapshot(_) => Err(MerosGraphError::WorkerUnavailable(
                "views require live mode".into(),
            )),
        }
    }

    fn observation(
        &self,
        root: &Path,
        timezone: Tz,
        window: DateSpan,
        base: Option<Id>,
        mode: CaptureMode,
    ) -> impl FnOnce(&mut live::Worker) -> Result<ViewUpdate, MerosGraphError> + Send + 'static + use<>
    {
        let root = root.to_owned();
        let session = self.session.clone();
        let start = Instant::now();
        move |worker| {
            let waited = start.elapsed();
            let current = session.observe_local(&root, timezone, mode);
            worker.views(session.take_write_timings(), current, window, base, waited)
        }
    }

    /// Query through the owner thread, falling back to the original Vault
    /// implementation when the Vault has no identity or the Meros path fails.
    pub fn query(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
    ) -> Result<WorkUnitGraphQuery, MerosGraphError> {
        self.query_profiled(root, timezone).map(|(query, _)| query)
    }

    /// Share one typed observation across the graph and the local projections.
    pub fn views(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        window: DateSpan,
        base: Option<Id>,
        mode: CaptureMode,
    ) -> Result<ViewUpdate, MerosGraphError> {
        self.live()?
            .execute(self.observation(root.as_ref(), timezone, window, base, mode))?
    }

    /// Queue one observation. Distribute its Arc to readers with the same base
    /// and window. After a rejected or lost Watch request, use Verify unless
    /// the caller retained every unprocessed hint for replay.
    pub fn submit_views(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        window: DateSpan,
        base: Option<Id>,
        mode: CaptureMode,
    ) -> Result<ViewTicket, MerosGraphError> {
        let observe = self.observation(root.as_ref(), timezone, window, base, mode);
        Ok(self
            .live()?
            .submit(move |worker| observe(worker).map(Arc::new))?)
    }

    /// Submit a bounded projection to the same owner used by edits, Today and
    /// the combined views. Source identity is resolved when the turn runs.
    pub fn submit_read<T: Send + 'static>(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        mode: CaptureMode,
        published: Option<u64>,
        active: Option<(DateSpan, Id)>,
        project: impl FnOnce(WorkspaceRead<'_>) -> T + Send + 'static,
    ) -> Result<ReadTicket<T>, MerosGraphError> {
        let root = root.as_ref().to_owned();
        let session = self.session.clone();
        let start = Instant::now();
        Ok(self.live()?.submit(move |worker| {
            let waited = start.elapsed();
            let current = session.observe_local(&root, timezone, mode)?;
            let source_revision = current.changes.revision;
            let capture_ns = current.capture_ns;
            let capture = current.timings.clone();
            let q = Instant::now();
            let mut calendar_work = CalendarStats::default();
            let page = project(WorkspaceRead {
                index: &mut worker.daily,
                current: &current,
                stats: &mut calendar_work,
            });
            // A read without an agenda still advances any already-built daily indexes.
            worker.daily.observe(&current);
            let query_ns = q.elapsed().as_nanos() as u64;
            let subscribers = if published == Some(source_revision) {
                None
            } else if let Some((window, base)) = active {
                // A projection error in a different window must not discard
                // a valid answer or the reminder changes.
                let vault = current.vault.clone();
                match worker.views(
                    session.take_write_timings(),
                    Ok(current),
                    window,
                    Some(base),
                    waited,
                ) {
                    Ok(update) => Some(CommandUpdate::Views(Box::new(update))),
                    Err(_) => Some(CommandUpdate::Reminders(Box::new(ReminderUpdate {
                        source_revision,
                        reminders: crate::project_reminders(&vault),
                        capture: capture.clone(),
                    }))),
                }
            } else {
                Some(CommandUpdate::Reminders(Box::new(current.into())))
            };
            Ok(ReadUpdate {
                page,
                subscribers,
                source_revision,
                capture,
                capture_ns,
                query_ns,
                calendar_work,
            })
        })?)
    }

    /// Keep the same session warm before any calendar window is selected.
    pub fn reminders(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        mode: CaptureMode,
    ) -> Result<ReminderUpdate, MerosGraphError> {
        let session = self.session.clone();
        let root = submission_root(root.as_ref())?;
        Ok(self.live()?.execute(move |worker| {
            session.observe_local(&root, timezone, mode).map(|current| {
                worker.daily.observe(&current);
                ReminderUpdate::from(current)
            })
        })??)
    }

    /// Execute one Vault command on the graph owner. No other queued
    /// operation can run between the write and the committed observation.
    /// Writes made outside this queue can still race the follow-up read.
    /// Keep pending watcher hints for the next external refresh.
    pub fn submit_command(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        create: impl FnOnce(crate::VaultCommands) -> Result<PersistedDocument, WriteError>
        + Send
        + 'static,
    ) -> Result<CommandTicket, MerosGraphError> {
        self.submit_with_feedback(root, timezone, active, move |session, root| {
            let mut commands = crate::VaultCommands::new(root, timezone);
            commands.session = Some(session.clone());
            create(commands).map(|doc| (doc, None))
        })
    }

    fn submit_with_feedback<T: Send + Sync + 'static>(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        create: impl FnOnce(&VaultSession, &Path) -> CommandResult<T> + Send + 'static,
    ) -> Result<CommandTicket<T>, MerosGraphError> {
        self.submit_on_owner(root, timezone, active, false, move |session, root, _| {
            create(session, root)
        })
    }

    fn submit_on_owner<T: Send + Sync + 'static>(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        catalogue_only: bool,
        create: impl FnOnce(&VaultSession, &Path, &mut daily::Index) -> CommandResult<T>
        + Send
        + 'static,
    ) -> Result<CommandTicket<T>, MerosGraphError> {
        let owner = self.live()?;
        let root = submission_root(root.as_ref())?;
        let session = self.session.clone();
        let start = Instant::now();
        Ok(owner.submit(move |worker| {
            let waited = start.elapsed();
            let start = Instant::now();
            let result = create(&session, &root, &mut worker.daily);
            let write_ns = start.elapsed().as_nanos() as u64;
            let writes = session.take_write_timings();
            let (feedback, pinned) = result?;
            if catalogue_only {
                return Ok(Arc::new(PublishedCommand {
                    feedback,
                    update: Ok(CommandUpdate::Unchanged),
                    owner_wait_ns: waited.as_nanos() as u64,
                    write_ns,
                    writes,
                }));
            }
            let current = pinned
                .unwrap_or_else(|| session.observe_local(&root, timezone, CaptureMode::Committed));
            let update = match active {
                Some((window, base)) => worker
                    .views(writes.clone(), current, window, Some(base), waited)
                    .map(|v| CommandUpdate::Views(Box::new(v))),
                None => current
                    .map(|v| {
                        worker.daily.observe(&v);
                        CommandUpdate::Reminders(Box::new(v.into()))
                    })
                    .map_err(Into::into),
            };
            Ok(Arc::new(PublishedCommand {
                feedback,
                update,
                owner_wait_ns: waited.as_nanos() as u64,
                write_ns,
                writes,
            }))
        })?)
    }

    /// One mailbox turn for a reviewed plan and its committed projections.
    /// Losing the response or dropping a ticket does not undo a Vault write.
    pub fn submit_plan(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        window: DateSpan,
        base: Option<Id>,
        edits: Vec<PlanEdit>,
    ) -> Result<PlanTicket, MerosGraphError> {
        let owner = self.live()?;
        let session = self.session.clone();
        let root = submission_root(root.as_ref())?;
        let start = Instant::now();
        Ok(owner.submit(move |worker| {
            let waited = start.elapsed();
            let committed = session.publish_plan(&root, timezone, edits)?;
            let plan = committed.plan;
            let views = worker.views(
                session.take_write_timings(),
                committed.observation,
                window,
                base,
                waited,
            );
            Ok(Arc::new(PublishedPlan { plan, views }))
        })?)
    }

    /// As for query. Fallback returns no Meros timings.
    pub fn query_profiled(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
    ) -> Result<(WorkUnitGraphQuery, Option<GraphTimings>), MerosGraphError> {
        let path = root.as_ref().to_owned();
        let start = Instant::now();
        let session = self.session.clone();
        let result = match &self.owner {
            Owner::Live(rt) => rt.execute(move |worker| {
                let waited = start.elapsed();
                let writes = session.take_write_timings();
                (worker.query(&session, &path, timezone), waited, writes)
            }),
            Owner::Snapshot(rt) => rt.execute(move |worker| {
                let waited = start.elapsed();
                let writes = session.take_write_timings();
                (worker.query(&path, timezone), waited, writes)
            }),
        };
        match result {
            Ok((Err(error), _, _)) if error.requires_failure() => Err(error),
            Ok((Ok(mut success), waited, writes)) => {
                success.timings.writes = writes;
                success.timings.owner_wait_ns = waited.as_nanos() as u64;
                Ok((
                    WorkUnitGraphQuery {
                        graph: success.graph,
                        source: WorkUnitGraphSource::Meros,
                        generation: Some(success.generation),
                        updated: success.updated,
                        rebuilt: success.rebuilt,
                    },
                    Some(success.timings),
                ))
            }
            _ => vault_fallback_query(root.as_ref(), timezone).map(|value| (value, None)),
        }
    }
}

// Resolve aliases before admission so a queued write remains bound to the
// selected Vault even if the caller subsequently retargets a symlink.
fn submission_root(root: &Path) -> Result<PathBuf, MerosGraphError> {
    root.canonicalize()
        .map_err(|err| MerosGraphError::Vault(err.into()))
}

mod daily;
pub use daily::{DailyError, DailyRequest, DailyTicket, DailyUpdate};
mod calendar;
mod live;
mod projections;
pub use calendar::CalendarStats;
mod rows;
use rows::RowPatch;

enum Owner {
    Live(Runtime<live::Worker>),
    Snapshot(Runtime<OwnerWorker>),
}

// Cached titles and adjacency are owned by one worker. Apply only committed
// revisions, preserving unaffected nodes when their display position changes.
#[derive(Default)]
struct CachedGraph {
    graph: WorkUnitGraph,
    positions: BTreeMap<Id, usize>,
}

impl CachedGraph {
    fn new(graph: WorkUnitGraph) -> Self {
        let positions = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (node.id, i))
            .collect();
        Self { graph, positions }
    }

    fn patch<'a>(
        &mut self,
        vault: &Vault,
        touched: &[Id],
        changes: impl Iterator<Item = Result<(Id, &'a str), MerosGraphError>>,
        flips: Option<&std::collections::BTreeSet<Id>>,
        changed: &mut Vec<usize>,
    ) -> Result<usize, MerosGraphError> {
        let mut affected = changed
            .iter()
            .map(|&i| self.graph.nodes[i].id)
            .collect::<std::collections::BTreeSet<_>>();
        for change in changes {
            let (id, status) = change?;
            let index = self.position(id)?;
            if vault
                .work_unit(id)
                .is_none_or(|unit| contract_status(unit.data.status) != status)
            {
                return Err(MerosGraphError::Mismatch(format!(
                    "changed status differs for {id}"
                )));
            }
            let next = vault.work_unit(id).unwrap().data.status;
            let previous = std::mem::replace(&mut self.graph.nodes[index].status, next);
            if previous != next {
                changed.push(index);
                if flips.is_none()
                    && (previous == mcbtodo_domain::WorkUnitStatus::Completed
                        || status == "completed")
                {
                    affected.extend(vault.task_graph().dependents(id).iter().copied());
                }
            }
        }
        // Apply the whole batch before evaluating any dependent.
        for &id in flips.unwrap_or(&affected) {
            let index = self.position(id)?;
            let node = &mut self.graph.nodes[index];
            let blocked = vault.task_graph().blocked(id);
            if node.blocked != blocked {
                node.blocked = blocked;
                changed.push(index);
            }
        }
        for &id in touched {
            let index = self.position(id)?;
            changed.push(index);
            self.graph.nodes[index]
                .title
                .clone_from(&vault.work_unit(id).expect("captured WorkUnit").title);
        }
        changed.sort_unstable();
        changed.dedup();
        Ok(flips.unwrap_or(&affected).len())
    }

    fn position(&self, id: Id) -> Result<usize, MerosGraphError> {
        self.positions
            .get(&id)
            .copied()
            .ok_or_else(|| MerosGraphError::Mismatch(format!("missing cached WorkUnit {id}")))
    }
}

#[derive(Default)]
struct OwnerWorker {
    reader: ProjectionReader,
    validated: Option<ValidatedSnapshot>,
    graph: Option<CachedGraph>,
    consumer: Option<ProjectionConsumer>,
    root: Option<PathBuf>,
}

impl OwnerWorker {
    fn query(&mut self, root: &Path, timezone: Tz) -> Result<WorkerSuccess, MerosGraphError> {
        let result = self.refresh(root, timezone);
        if result.is_err() {
            // A failed observation or publication invalidates all dependent views.
            *self = Self::default();
        }
        result
    }

    fn refresh(&mut self, root: &Path, timezone: Tz) -> Result<WorkerSuccess, MerosGraphError> {
        let start = Instant::now();
        let captured = self.reader.capture(root, timezone)?;
        if self.root.as_deref() != Some(captured.root()) {
            // Invalidate even when the caller's symlink now points at a copy
            // with the same identity.
            self.consumer = None;
            self.graph = None;
            self.validated = None;
            self.root = Some(captured.root().to_owned());
        }
        let mut timings = GraphTimings {
            capture_ns: start.elapsed().as_nanos() as u64,
            vault: captured.timings.clone(),
            records_bytes: captured.records_bytes().len(),
            manifest_bytes: captured.manifest_bytes().len(),
            ..Default::default()
        };
        let captured_vault_id = captured.vault_id();
        let content_digest = captured.records_digest();
        let same_content = self.consumer.as_ref().is_some_and(|consumer| {
            consumer.vault_id() == Some(captured_vault_id)
                && consumer.content_digest() == Some(content_digest)
        });

        let mut updated = false;
        let mut rebuilt = false;
        if !same_content {
            let had_previous = self.consumer.is_some();
            let start = Instant::now();
            let manifest = captured.manifest_bytes();
            let records = captured.records_bytes();
            let snapshot = match self.validated.take() {
                Some(last) => last.refresh(manifest, records)?,
                None => ValidatedSnapshot::from_bytes(manifest, records)?,
            };
            timings.validated_records = snapshot.validated_records();
            timings.snapshot_validation_ns = start.elapsed().as_nanos() as u64;
            let start = Instant::now();
            let can_update = self
                .consumer
                .as_ref()
                .is_some_and(|consumer| consumer.vault_id() == Some(captured_vault_id));
            let mut update_ok = false;
            if can_update {
                let result = self
                    .consumer
                    .as_mut()
                    .expect("checked above")
                    .update_validated(&snapshot, &ImportOptions::default());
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
                fresh.import_validated(&snapshot, &ImportOptions::default())?;
                self.consumer = Some(fresh);
                rebuilt = had_previous;
            }
            self.validated = Some(snapshot);
            timings.update_ns = start.elapsed().as_nanos() as u64;
        }

        let consumer = self
            .consumer
            .as_ref()
            .ok_or_else(|| MerosGraphError::Mismatch("projection unavailable".to_owned()))?;
        let summary = consumer.summary();
        if summary.vault_id != captured_vault_id || summary.content_digest != content_digest {
            return Err(MerosGraphError::Mismatch(format!(
                "consumer generation {} does not match captured vault/content",
                summary.generation
            )));
        }
        let changes = if same_content {
            Some(&[][..])
        } else {
            consumer.work_unit_status_changes()
        };
        let start = Instant::now();
        if let (Some(cache), Some(changes)) = (&mut self.graph, changes) {
            if !captured.reused {
                timings.blocked_rechecks = cache.patch(
                    captured.vault(),
                    captured.touched_units(),
                    changes
                        .iter()
                        .map(|(key, status)| Ok((parse_id(key)?, status.as_str()))),
                    None,
                    &mut Vec::new(),
                )?;
                timings.graph_ns = start.elapsed().as_nanos() as u64;
            }
        } else {
            let data = consumer.work_unit_graph()?;
            timings.topology_rebuilt = true;
            let graph = project_work_unit_graph_from_meros(captured.vault(), &data)?;
            self.graph = Some(CachedGraph::new(graph));
            timings.graph_ns = start.elapsed().as_nanos() as u64;
        }
        let response_start = Instant::now();
        let graph = self.graph.as_ref().expect("populated above").graph.clone();
        timings.response_ns = response_start.elapsed().as_nanos() as u64;
        Ok(WorkerSuccess {
            timings,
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
    vault: &Vault,
    data: &GraphData,
) -> Result<WorkUnitGraph, MerosGraphError> {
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
            status: document.data.status,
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
