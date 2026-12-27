//! A single active local window. Admit observations and business commands
//! on the same owner. Only the scheduler publishes to local subscribers.
use super::*;
#[cfg(feature = "meros-graph")]
mod daily;
use chrono_tz::Tz;
#[cfg(feature = "meros-graph")]
use mcbtodo_domain::{ProjectionWarning, time::DateSpan};
use mcbtodo_vault::{CaptureMode, PersistedDocument, WatchChange};
#[cfg(feature = "meros-graph")]
use {
    mcbtodo_application::meros_graph::{
        CommandTicket, CommandUpdate, MerosGraphError, PublishedCommand, RuntimeError, ViewTicket,
        ViewUpdate,
    },
    mcbtodo_vault::projection::with_settled_read,
};

// Only a change in the public cause should advance a watch. Private details
// and local rendering never participate in that comparison.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ViewFailure {
    Validation,
    Refresh,
    #[cfg(feature = "meros-graph")]
    Graph(ProjectionWarning, Option<&'static str>),
}

#[cfg(feature = "meros-graph")]
pub(super) struct Active {
    timezone: Tz,
    window: DateSpan,
    version: Uuid,
    quiet: Arc<Frames>,
    patch: Option<Arc<Frames>>,
}

/// The scheduler moves rows here once. The first socket writer encodes
/// the complete sequence of frames. Other writers share those exact bytes.
/// An unused patch never has to be serialized.
#[cfg(feature = "meros-graph")]
pub(crate) struct Frames {
    base: Option<Uuid>,
    version: Uuid,
    rows: std::sync::Mutex<Option<Vec<mcbtodo_protocol::ViewRow>>>,
    bytes: std::sync::OnceLock<Result<Vec<u8>, mcbtodo_protocol::ProtocolError>>,
}

#[cfg(feature = "meros-graph")]
impl Frames {
    fn new(base: Option<Uuid>, version: Uuid, rows: Vec<mcbtodo_protocol::ViewRow>) -> Arc<Self> {
        Arc::new(Self {
            base,
            version,
            rows: std::sync::Mutex::new(Some(rows)),
            bytes: std::sync::OnceLock::new(),
        })
    }
    pub(crate) fn bytes(&self) -> Result<&[u8], &mcbtodo_protocol::ProtocolError> {
        self.bytes
            .get_or_init(|| {
                let rows = self.rows.lock().unwrap().take().unwrap();
                let mut bytes = Vec::new();
                wire::write_views(&mut bytes, self.base, self.version, rows)?;
                Ok(bytes)
            })
            .as_deref()
    }
}

#[derive(Clone)]
pub(crate) enum Reply {
    One(Response),
    #[cfg(feature = "meros-graph")]
    Shared(Arc<Frames>),
}

#[cfg(feature = "meros-graph")]
impl Reply {
    pub(crate) fn shared(self) -> Self {
        match self {
            Self::One(Response::Views {
                base,
                version,
                rows,
                ..
            }) => Self::Shared(Frames::new(base, version, rows)),
            reply => reply,
        }
    }
}

#[cfg(feature = "meros-graph")]
impl Active {
    fn cached(&self, query: Query) -> Option<Arc<Frames>> {
        if query.timezone != self.timezone || query.window != self.window {
            return None;
        }
        let base = query.base?;
        if base == self.version {
            return Some(self.quiet.clone());
        }
        self.patch
            .as_ref()
            .filter(|p| p.base == Some(base))
            .cloned()
    }
}

#[cfg(feature = "meros-graph")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    pub timezone: Tz,
    pub window: DateSpan,
    pub base: Option<Uuid>,
}

#[cfg(feature = "meros-graph")]
impl Query {
    pub(crate) fn matches(&self, request: &mcbtodo_protocol::Request) -> bool {
        matches!(request,mcbtodo_protocol::Request::Views{start,through,timezone,base}
            if *base==self.base && *start==self.window.start() && *through==self.window.through() && timezone==self.timezone.name())
    }
}

pub(crate) type WriteResult = Result<PersistedDocument, WriteError>;

#[cfg(feature = "meros-graph")]
pub(crate) enum Read {
    Ready(Reply),
    Pending(ViewTicket, bool),
}

pub(crate) enum Write {
    Ready(WriteResult),
    #[cfg(feature = "meros-graph")]
    Pending(CommandTicket),
}

impl Runtime {
    // The standalone graph API can advance the same owner past the
    // subscriber's cursor (possibly in another timezone).
    #[cfg(feature = "meros-graph")]
    pub(crate) fn invalidate_views(&mut self) {
        self.audited = Instant::now() - VAULT_AUDIT;
    }

    pub(crate) fn watch_changes(&mut self, immediate: bool) -> Option<WatchChange> {
        let watcher = self.vault_watcher.as_mut()?;
        match if immediate {
            watcher.drain_changes()
        } else {
            watcher.changes()
        } {
            Ok(change) => {
                // A new edit can still fail with the same diagnostic. Notify subscribers
                // once per observed batch, while keeping repeated reads and audits quiet.
                if change.is_some() && self.last_vault_error.is_some() {
                    self.vault_watch_version = Uuid::new_v4();
                }
                change
            }
            Err(error) => {
                eprintln!("mcbtodo serve: Vault watcher stopped: {error:#}");
                self.vault_watcher = None;
                Some(WatchChange::Rescan)
            }
        }
    }

    /// A missing client cursor asks for all rows. Only a deliberate reset
    /// of an attached view, an audit, or lost evidence requires all bytes.
    pub(crate) fn read_capture(&mut self) -> CaptureMode {
        if self.last_vault_error.is_some() {
            // Separate attempts may produce the same diagnostic.
            self.watch_changes(true);
            return CaptureMode::Verify;
        }
        if self.vault_watcher.is_some()
            && self.source_revision.is_some()
            && self.audited.elapsed() < VAULT_AUDIT
        {
            CaptureMode::Incremental
        } else {
            CaptureMode::Verify
        }
    }

    pub(crate) fn begin_write(
        &mut self,
        timezone: Tz,
        create: impl FnOnce(VaultCommands) -> Result<PersistedDocument, WriteError> + Send + 'static,
    ) -> Write {
        let root = self.paths.vault_root();
        #[cfg(feature = "meros-graph")]
        if let Some(service) = &self.work_unit_graph {
            let active = self
                .active_views
                .as_ref()
                .filter(|a| a.timezone == timezone)
                .map(|a| (a.window, a.version));
            return match service.submit_command(root, timezone, active, create) {
                Ok(ticket) => Write::Pending(ticket),
                Err(err) => {
                    self.handle_owner_error(&err);
                    Write::Ready(Err(WriteError::Storage(err.into())))
                }
            };
        }
        Write::Ready(create(VaultCommands::new(root, timezone)))
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn finish_write(
        &mut self,
        timezone: Tz,
        reply: Result<Result<Arc<PublishedCommand>, WriteError>, RuntimeError>,
    ) -> WriteResult {
        self.finish_command(timezone, reply)
            .map(|(document, _)| document)
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn finish_command<T>(
        &mut self,
        timezone: Tz,
        reply: Result<Result<Arc<PublishedCommand<T>>, WriteError>, RuntimeError>,
    ) -> Result<(T, Option<ProjectionWarning>), WriteError> {
        let published = match reply {
            Ok(Ok(p)) => Arc::into_inner(p).expect("daemon owns command receipt"),
            Ok(Err(error)) => {
                // Preflight may have discovered external changes, or publication
                // may be uncertain. Re-establish evidence before reusing a view.
                self.audited = Instant::now() - VAULT_AUDIT;
                return Err(error);
            }
            Err(error) => {
                self.handle_owner_error(&error.into());
                return Err(WriteError::BatchUncertain(error.into()));
            }
        };
        let projected = match published.update {
            Ok(CommandUpdate::Unchanged) => None,
            Ok(CommandUpdate::Views(update)) => {
                let window = self
                    .active_views
                    .as_ref()
                    .expect("window at dispatch")
                    .window;
                matches!(
                    self.install(timezone, window, *update, false),
                    Reply::One(Response::Error { .. })
                )
                .then_some(ProjectionWarning::RefreshFailed)
            }
            Ok(CommandUpdate::Reminders(update)) => {
                self.active_views = None;
                self.publish_snapshot(Some(update.source_revision), Some(update.reminders));
                None
            }
            Err(err) => {
                let warning = err.warning();
                self.failed_view(err.into());
                Some(warning)
            }
        };
        Ok((published.feedback, projected))
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn can_join(&mut self, timezone: Tz) -> bool {
        if self.vault_watcher.is_none()
            || !self
                .paths
                .load_config()
                .is_ok_and(|config| config.timezone == timezone)
        {
            return false;
        }
        let root = self.paths.vault_root();
        with_settled_read(&root, || {
            // The owner may have finished before the daemon polls its
            // ticket. A late reader needs the same evidence as cache replay.
            // A busy session leaves the reader queued for the next poll.
            self.work_unit_graph
                .as_ref()
                .is_some_and(|graph| graph.can_replay())
        })
        .unwrap_or(false)
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn begin_views(&mut self, query: Query) -> Read {
        match self.read_views(query) {
            Ok(read) => read,
            Err(error) => Read::Ready(Reply::One(self.failed_view(error))),
        }
    }

    #[cfg(all(test, feature = "meros-graph"))]
    pub(crate) fn query_views(
        &mut self,
        timezone: Tz,
        window: DateSpan,
        base: Option<Uuid>,
    ) -> Response {
        let query = Query {
            timezone,
            window,
            base,
        };
        let reply = match self.begin_views(query) {
            Read::Ready(reply) => reply,
            Read::Pending(ticket, verify) => self.finish_views(query, verify, ticket.wait()),
        };
        match reply {
            Reply::One(response) => response,
            Reply::Shared(frames) => wire::read_views(&mut frames.bytes().unwrap()).unwrap(),
        }
    }

    pub(crate) fn failed_view(&mut self, error: anyhow::Error) -> Response {
        #[cfg(feature = "meros-graph")]
        {
            self.active_views = None;
            if let Some(err) = error.downcast_ref::<MerosGraphError>() {
                self.handle_owner_error(err)
            }
        }
        #[cfg(feature = "meros-graph")]
        let failure = error
            .downcast_ref::<MerosGraphError>()
            .map_or(ViewFailure::Refresh, |err| {
                ViewFailure::Graph(err.warning(), err.code())
            });
        #[cfg(not(feature = "meros-graph"))]
        let failure = {
            let _ = error;
            ViewFailure::Refresh
        };
        if self.last_vault_error.as_ref() != Some(&failure) {
            self.vault_watch_version = Uuid::new_v4();
            let detail = match &failure {
                #[cfg(feature = "meros-graph")]
                ViewFailure::Graph(_, Some(code)) => *code,
                #[cfg(feature = "meros-graph")]
                ViewFailure::Graph(ProjectionWarning::InvalidGraph, _) => "invalid graph",
                #[cfg(feature = "meros-graph")]
                ViewFailure::Graph(ProjectionWarning::StoreUnavailable, _) => "store unavailable",
                _ => "refresh failed",
            };
            eprintln!("mcbtodo serve: refreshing Vault views: {detail}");
            self.last_vault_error = Some(failure);
        }
        Response::Error {
            code: ErrorCode::Internal,
            message: "could not load the Vault views".into(),
        }
    }

    #[cfg(feature = "meros-graph")]
    fn read_views(&mut self, query: Query) -> Result<Read> {
        let Query {
            timezone, window, ..
        } = query;
        let graph = self
            .work_unit_graph
            .as_ref()
            .context("graph service offline")?;
        // Neither a manual reset nor a missed base is cacheable. A
        // writer lock, pending journal, changed root or queued path
        // forces the observation path before any bytes are returned.
        if self.audited.elapsed() < VAULT_AUDIT
            && let Some(frames) = self
                .active_views
                .as_ref()
                .and_then(|active| active.cached(query))
            && self.vault_watcher.is_some()
            && with_settled_read(&self.paths.vault_root(), || graph.can_replay())?
        {
            return Ok(Read::Ready(Reply::Shared(frames)));
        }
        let mode = if query.base.is_none()
            && self
                .active_views
                .as_ref()
                .is_some_and(|a| a.timezone == timezone && a.window == window)
        {
            CaptureMode::Verify
        } else {
            self.read_capture()
        };
        let verify = matches!(mode, CaptureMode::Verify);
        // A headless refresh may have installed reminders independently
        // of the owner's last version. Rehydrate every subscriber on attach.
        let base = self.active_views.as_ref().and(query.base);
        let ticket = self
            .work_unit_graph
            .as_ref()
            .context("graph service offline")?
            .submit_views(self.paths.vault_root(), timezone, window, base, mode)?;
        Ok(Read::Pending(ticket, verify))
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn finish_views(
        &mut self,
        query: Query,
        verify: bool,
        reply: Result<Result<Arc<ViewUpdate>, MerosGraphError>, RuntimeError>,
    ) -> Reply {
        match reply
            .map_err(MerosGraphError::from)
            .and_then(|result| result)
        {
            Ok(update) => self.install(
                query.timezone,
                query.window,
                Arc::into_inner(update).expect("daemon owns view receipt"),
                verify,
            ),
            Err(err) => Reply::One(self.failed_view(err.into())),
        }
    }

    #[cfg(feature = "meros-graph")]
    fn handle_owner_error(&mut self, error: &MerosGraphError) {
        if error.owner_stopped() {
            self.active_views = None;
            self.fallback = None;
            self.source_revision = None;
            self.audited = Instant::now() - VAULT_AUDIT;
            self.work_unit_graph = self
                .options
                .open_graph(&self.paths, self.vault_watcher.clone());
        }
    }

    #[cfg(feature = "meros-graph")]
    pub(crate) fn refresh_active(&mut self, mode: CaptureMode) -> bool {
        let Some(active) = self.active_views.as_ref() else {
            return false;
        };
        if !self
            .paths
            .load_config()
            .is_ok_and(|c| c.timezone == active.timezone)
        {
            self.active_views = None;
            return false;
        }
        let verify = matches!(mode, CaptureMode::Verify);
        let Some(graph) = self.work_unit_graph.as_ref() else {
            return false;
        };
        match graph.views(
            self.paths.vault_root(),
            active.timezone,
            active.window,
            Some(active.version),
            mode,
        ) {
            Ok(update) => {
                self.install(active.timezone, active.window, update, verify);
                true
            }
            Err(error) => {
                self.failed_view(error.into());
                true
            }
        }
    }

    #[cfg(feature = "meros-graph")]
    fn install(
        &mut self,
        timezone: Tz,
        window: DateSpan,
        mut update: ViewUpdate,
        verify: bool,
    ) -> Reply {
        let rows = match mcbtodo_protocol::view_patch(
            (
                update.graph,
                update.graph_removed,
                update.graph_inserted,
                update.graph_state,
            ),
            (
                update.outline,
                update.outline_removed,
                update.outline_inserted,
            ),
            update.calendar,
            update.calendar_rows,
        ) {
            Ok(rows) => rows,
            Err(error) => return Reply::One(self.failed_view(error.into())),
        };
        let old = self.active_views.take();
        if verify {
            self.audited = Instant::now();
        }
        self.publish_snapshot(
            Some(update.timings.source_revision),
            update.reminders.take(),
        );
        let version = update.version;
        let prior =
            old.filter(|a| a.timezone == timezone && a.window == window && a.version == version);
        let quiet = prior
            .as_ref()
            .map(|a| a.quiet.clone())
            .unwrap_or_else(|| Frames::new(Some(version), version, vec![]));
        let mut patch = prior.and_then(|a| a.patch);
        let reply = match update.base {
            // A single reset streams directly to the socket. Only allocate
            // shared frame storage when there really is a second reader.
            None => Reply::One(Response::Views {
                base: None,
                version,
                rows,
                more: false,
            }),
            Some(base) if base == version => Reply::Shared(quiet.clone()),
            Some(base) => {
                let frames = patch
                    .filter(|p| p.base == Some(base))
                    .unwrap_or_else(|| Frames::new(Some(base), version, rows));
                patch = Some(frames.clone());
                Reply::Shared(frames)
            }
        };
        self.active_views = Some(Active {
            patch,
            quiet,
            timezone,
            window,
            version: update.version,
        });
        reply
    }
}

pub(crate) fn busy(code: Option<&str>) -> bool {
    use mcbtodo_vault::projection::codes;
    matches!(code, Some(codes::VAULT_LOCK_FAILED | codes::UNSTABLE_VAULT))
}

pub(crate) fn conflict() -> Response {
    Response::Error {
        code: ErrorCode::Conflict,
        message: "Vault is busy or changing. Retry after the write completes.".into(),
    }
}
