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

use super::calendar_async::{CalendarLoader, CalendarLoading, CalendarMessage, CalendarUpdate};

/// Rendering and input use the same responses until the query or Vault changes.
pub(super) struct DaemonViews {
    paths: WorkspacePaths,
    calendar_loader: CalendarLoader,
    outline: RefCell<Option<(Tz, CachedOutline)>>,
    views: Option<Rc<RefCell<Views>>>,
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
pub(super) struct Views {
    window: DateSpan,
    cache: ViewCache,
    latest: Option<(Tz, Result<(), String>)>,
    pending: Option<OutlineRequest>,
    calendar_request: Option<super::calendar_async::RequestId>,
}

struct OutlineRequest {
    timezone: Tz,
    current: bool,
    reply: Receiver<Result<ViewUpdate>>,
}

impl Views {
    fn invalidate(&mut self) {
        self.latest = None;
        self.calendar_request = None;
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

    /// Begin a shared read without cloning the whole cache for a worker.
    pub(super) fn start_calendar(
        &mut self,
        request_id: super::calendar_async::RequestId,
        dates: DateSpan,
        timezone: Tz,
    ) -> daemon_client::ViewRequest {
        self.invalidate();
        self.window = dates;
        self.calendar_request = Some(request_id);
        daemon_client::view_request(&self.cache, timezone.name(), dates)
    }

    pub(super) fn cancel_calendar(&mut self, id: super::calendar_async::RequestId) {
        if self.calendar_request == Some(id) {
            self.calendar_request = None;
        }
    }

    pub(super) fn calendar_result(
        &self,
        dates: DateSpan,
        timezone: Tz,
    ) -> Option<Result<Vec<CalendarItem>, String>> {
        if self.window != dates {
            return None;
        }
        self.cached(timezone).map(|result| {
            result
                .map(|_| self.cache.calendar().to_vec())
                .map_err(|e| format!("{e:#}"))
        })
    }

    /// A foreground read may have won the race since this request started.
    pub(super) fn finish_calendar(
        &mut self,
        id: super::calendar_async::RequestId,
        dates: DateSpan,
        timezone: Tz,
        update: Result<ViewUpdate>,
    ) -> Result<Vec<CalendarItem>, String> {
        if self.calendar_request != Some(id) {
            return self
                .calendar_result(dates, timezone)
                .unwrap_or_else(|| Err("Calendar was superseded".into()));
        }
        self.calendar_request = None;
        let result = update.and_then(|update| update.apply(&mut self.cache));
        self.finished(timezone, result)
            .map_err(|e| format!("{e:#}"))?;
        Ok(self.cache.calendar().to_vec())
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
            calendar_loader: CalendarLoader::new(paths.clone()),
            paths,
            outline: RefCell::new(None),
            views: None,
            inbox: QueryCache(RefCell::new(None)),
            graph: QueryCache(RefCell::new(None)),
        }
    }

    pub(super) fn calendar(&self, dates: DateSpan, timezone: Tz) -> Result<Vec<CalendarItem>> {
        anyhow::ensure!(
            (dates.through() - dates.start()).num_days() < 366,
            "expected at most 366 inclusive dates"
        );
        self.calendar_loader
            .cached(dates, timezone)
            .unwrap_or_else(|| Err(CalendarLoading.into()))
            .map(|items| items.to_vec())
    }

    pub(super) fn sync_calendar_window(
        &mut self,
        target: Option<(DateSpan, Tz)>,
    ) -> CalendarUpdate {
        let message = match target {
            Some((dates, timezone)) => CalendarMessage::NeedWindow { dates, timezone },
            None => CalendarMessage::ClearDesired,
        };
        self.calendar_loader.dispatch(message)
    }

    pub(super) fn poll_calendar(&mut self) -> CalendarUpdate {
        self.calendar_loader.poll()
    }

    pub(super) fn has_pending_read(&self) -> bool {
        self.calendar_loader.has_pending()
            || self
                .views
                .as_ref()
                .is_some_and(|loader| loader.borrow().pending.is_some())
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
        if views.pending.is_none() && views.calendar_request.is_none() {
            let (send, reply) = mpsc::channel();
            let paths = self.paths.clone();
            let request = daemon_client::view_request(&views.cache, timezone.name(), views.window);
            let worker = thread::Builder::new()
                .name("mcbtodo-views".into())
                .spawn(move || {
                    let _ = send.send(daemon_client::fetch_view_update(&paths, request));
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

    pub(super) fn cached_outline(&self, timezone: Tz) -> Option<Arc<Vec<OutlineItem>>> {
        if let Some(views) = &self.views {
            let views = views.borrow();
            views.cached(timezone)?.ok()?;
            return Some(views.cache.shared_outline());
        }
        self.outline
            .borrow()
            .as_ref()
            .filter(|(zone, _)| *zone == timezone)?
            .1
            .as_ref()
            .ok()
            .cloned()
    }

    pub(super) fn enable_views(&mut self, window: DateSpan) {
        self.views = Some(Rc::new(RefCell::new(Views {
            window,
            cache: ViewCache::default(),
            latest: None,
            pending: None,
            calendar_request: None,
        })));
        self.calendar_loader.views = self.views.clone();
    }

    /// A verified search result must not fall back to the previous window or
    /// to a different occurrence while an older calendar read finishes.
    pub(super) fn install_search(&mut self, window: DateSpan, zone: Tz, cache: ViewCache) {
        self.invalidate();
        self.graph.0.get_mut().take();
        if self.views.is_none() {
            self.enable_views(window);
        }
        let mut shared = self.views.as_ref().unwrap().borrow_mut();
        shared.cache = cache;
        shared.window = window;
        shared.latest = Some((zone, Ok(())));
    }

    /// Drains the single outstanding read. Invalidated replies trigger a redraw
    /// so an active consumer can submit the replacement query.
    pub(super) fn poll_outline(&mut self, timezone: Tz) -> Option<OutlineUpdate> {
        let mut views = self.views.as_ref()?.borrow_mut();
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
            views.borrow_mut().cache = ViewCache::default();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.calendar_loader
            .dispatch(CalendarMessage::InvalidateVault);
        self.outline.get_mut().take();
        if let Some(views) = &mut self.views {
            views.borrow_mut().invalidate();
        } else {
            self.graph.0.get_mut().take();
        }
        self.inbox.0.get_mut().take();
    }
}
