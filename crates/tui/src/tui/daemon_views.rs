use std::{
    cell::RefCell,
    collections::BTreeSet,
    fmt,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use anyhow::{Error, Result};
use chrono_tz::Tz;
use mcbtodo_client::daemon_client::{self, DeadlineContext, ViewCache, ViewUpdate, WriteFailure};
use mcbtodo_domain::{
    CalendarItem, DependencyOperation, Id, InboxSummary, OutlineItem, WorkUnitDependencyPreview,
    time::{DateSpan, Deadline},
};
use mcbtodo_platform::WorkspacePaths;

/// Rendering and input use the same responses until the query or Vault changes.
pub(super) struct DaemonViews {
    paths: WorkspacePaths,
    calendar: QueryCache<(DateSpan, Tz), CalendarItem>,
    outline: RefCell<Option<(Tz, CachedOutline)>>,
    views: Option<RefCell<Views>>,
    inbox: QueryCache<(), InboxSummary>,
    graph: QueryCache<(Tz, Option<Id>), super::graph::Node>,
}

type CachedRows<T> = Result<Rc<[T]>, String>;
type CachedOutline = Result<Arc<Vec<OutlineItem>>, String>;

#[derive(Debug)]
pub(super) struct OutlineLoading;

impl fmt::Display for OutlineLoading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Loading Outline…")
    }
}

impl std::error::Error for OutlineLoading {}

/// Keep one window. Graph, Outline and the picker share it until the next
/// calendar query. Invalidation retains the last validated base for retries.
struct Views {
    window: DateSpan,
    cache: ViewCache,
    latest: Option<(Tz, Result<(), String>)>,
    pending: Option<OutlineRequest>,
}

struct OutlineRequest {
    timezone: Tz,
    current: bool,
    reply: Receiver<Result<ViewUpdate>>,
}

impl Views {
    fn invalidate(&mut self) {
        self.latest = None;
        if let Some(pending) = &mut self.pending {
            pending.current = false;
        }
    }

    fn cached(&self, timezone: Tz) -> Option<Result<()>> {
        self.latest
            .as_ref()
            .filter(|(previous, _)| *previous == timezone)
            .map(|(_, status)| status.clone().map_err(Error::msg))
    }

    fn finished(&mut self, timezone: Tz, status: Result<()>) -> Result<()> {
        self.latest = Some((
            timezone,
            status.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")),
        ));
        status
    }

    fn ensure(&mut self, paths: &WorkspacePaths, timezone: Tz) -> Result<()> {
        if let Some(status) = self.cached(timezone) {
            return status;
        }
        // A synchronous read for an action or another view takes precedence.
        self.invalidate();
        let status = daemon_client::views(paths, self.window, timezone, &mut self.cache);
        self.finished(timezone, status)
    }
}

pub(super) enum OutlineUpdate {
    RowsChanged,
    Redraw,
}

struct QueryCache<K, T>(RefCell<Option<(K, CachedRows<T>)>>);

impl<K: PartialEq, T> QueryCache<K, T> {
    fn cached(&self, key: &K) -> Option<Result<Rc<[T]>>> {
        self.0
            .borrow()
            .as_ref()
            .filter(|(previous, _)| previous == key)
            .map(|(_, rows)| rows.clone().map_err(Error::msg))
    }

    fn install(&self, key: K, rows: Result<Vec<T>, String>) -> Result<Rc<[T]>> {
        let rows = rows.map(Rc::from);
        let result = rows.clone().map_err(Error::msg);
        *self.0.borrow_mut() = Some((key, rows));
        result
    }

    fn rows(&self, key: K, query: impl FnOnce() -> Result<Vec<T>>) -> Result<Rc<[T]>> {
        self.cached(&key)
            .unwrap_or_else(|| self.install(key, query().map_err(|error| format!("{error:#}"))))
    }
}

impl DaemonViews {
    pub(super) fn new(paths: WorkspacePaths) -> Self {
        Self {
            paths,
            calendar: QueryCache(RefCell::new(None)),
            outline: RefCell::new(None),
            views: None,
            inbox: QueryCache(RefCell::new(None)),
            graph: QueryCache(RefCell::new(None)),
        }
    }

    pub(super) fn calendar(&self, dates: DateSpan, timezone: Tz) -> Result<Vec<CalendarItem>> {
        if let Some(views) = &self.views {
            // An invalid Agenda selection must not poison Outline and Graph.
            anyhow::ensure!(
                (dates.through() - dates.start()).num_days() < 366,
                "expected at most 366 inclusive dates"
            );
            let mut views = views.borrow_mut();
            if dates != views.window {
                views.invalidate();
                views.window = dates;
            }
            views.ensure(&self.paths, timezone)?;
            return Ok(views.cache.calendar().to_vec());
        }
        Ok(self
            .calendar
            .rows((dates, timezone), || {
                daemon_client::calendar(&self.paths, dates, timezone)
            })?
            .to_vec())
    }

    pub(super) fn outline(&self, timezone: Tz) -> Result<Arc<Vec<OutlineItem>>> {
        let Some(views) = &self.views else {
            return self.outline_for_action(timezone);
        };
        let mut views = views.borrow_mut();
        if let Some(status) = views.cached(timezone) {
            status?;
            return Ok(views.cache.shared_outline());
        }
        if views.pending.is_none() {
            let (send, reply) = mpsc::channel();
            let paths = self.paths.clone();
            let request = views.cache.request(timezone.name(), views.window);
            let worker = thread::Builder::new()
                .name("mcbtodo-views".into())
                .spawn(move || {
                    let _ = send.send(daemon_client::fetch_views(&paths, request));
                });
            if let Err(error) = worker {
                views.finished(timezone, Err(error.into()))?;
            }
            views.pending = Some(OutlineRequest {
                timezone,
                current: true,
                reply,
            });
        }
        Err(OutlineLoading.into())
    }

    pub(super) fn enable_views(&mut self, window: DateSpan) {
        self.views = Some(RefCell::new(Views {
            window,
            cache: ViewCache::default(),
            latest: None,
            pending: None,
        }));
    }

    /// Drains the single outstanding read. Invalidated replies trigger a redraw
    /// so an active consumer can submit the replacement query.
    pub(super) fn poll_outline(&mut self, timezone: Tz) -> Option<OutlineUpdate> {
        let views = self.views.as_mut()?.get_mut();
        let pending = views.pending.as_ref()?;
        let rows = match pending.reply.try_recv() {
            Ok(rows) => rows,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Error::msg("Outline reader disconnected")),
        };
        let current = pending.current && pending.timezone == timezone;
        views.pending = None;
        if !current {
            return Some(OutlineUpdate::Redraw);
        }
        let status = rows.and_then(|update| update.apply(&mut views.cache));
        if views.finished(timezone, status).is_ok() {
            Some(OutlineUpdate::RowsChanged)
        } else {
            Some(OutlineUpdate::Redraw)
        }
    }

    pub(super) fn outline_for_action(&self, timezone: Tz) -> Result<Arc<Vec<OutlineItem>>> {
        if let Some(views) = &self.views {
            let mut views = views.borrow_mut();
            views.ensure(&self.paths, timezone)?;
            return Ok(views.cache.shared_outline());
        }
        if let Some((previous, rows)) = &*self.outline.borrow()
            && *previous == timezone
        {
            return rows.clone().map_err(Error::msg);
        }
        let rows = daemon_client::outline(&self.paths, timezone)
            .map(Arc::new)
            .map_err(|e| format!("{e:#}"));
        *self.outline.borrow_mut() = Some((timezone, rows.clone()));
        rows.map_err(Error::msg)
    }

    pub(super) fn deadline_context(&self, id: Id) -> Result<DeadlineContext> {
        daemon_client::deadline_context(&self.paths, id)
    }

    pub(super) fn document_source(&self, id: Id) -> Result<PathBuf> {
        daemon_client::document_source(&self.paths, id)
    }

    pub(super) fn set_deadline(
        &self,
        id: Id,
        revision: String,
        deadline: Option<Deadline>,
    ) -> Result<bool, WriteFailure> {
        daemon_client::set_deadline(&self.paths, id, revision, deadline)
    }

    pub(super) fn inbox(&self) -> Result<Rc<[InboxSummary]>> {
        self.inbox.rows((), || daemon_client::inbox(&self.paths))
    }

    pub(super) fn graph(&self, timezone: Tz) -> Result<Rc<[super::graph::Node]>> {
        if let Some(views) = &self.views {
            let mut views = views.borrow_mut();
            views.ensure(&self.paths, timezone)?;
            return self
                .graph
                .rows((timezone, views.cache.graph_version()), || {
                    Ok(super::graph::nodes(views.cache.graph()))
                });
        }
        self.graph.rows((timezone, None), || {
            daemon_client::work_unit_graph(&self.paths, timezone)
                .map(|items| super::graph::nodes(&items))
        })
    }

    pub(super) fn preview_dependency_change(
        &self,
        target: Id,
        sources: &BTreeSet<Id>,
        operation: DependencyOperation,
        timezone: Tz,
    ) -> Result<WorkUnitDependencyPreview> {
        daemon_client::preview_work_unit_dependencies(
            &self.paths,
            target,
            sources,
            operation,
            timezone,
        )
    }

    pub(super) fn set_dependencies(
        &self,
        edit: super::graph::Submission,
    ) -> Result<bool, WriteFailure> {
        daemon_client::set_work_unit_dependencies(
            &self.paths,
            edit.target,
            edit.prerequisites,
            edit.revision,
        )
    }

    // Explicit reload asks for an independent check, even if a filesystem
    // notification could not be delivered.
    pub(super) fn forget_base(&mut self) {
        if let Some(views) = &mut self.views {
            views.get_mut().cache = ViewCache::default();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.calendar.0.get_mut().take();
        self.outline.get_mut().take();
        if let Some(views) = &mut self.views {
            views.get_mut().invalidate();
        } else {
            self.graph.0.get_mut().take();
        }
        self.inbox.0.get_mut().take();
    }
}
