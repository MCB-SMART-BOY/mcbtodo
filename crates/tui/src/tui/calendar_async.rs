//! Async daemon Calendar projection following a Message / Update / Effect loop.
//!
//! `CalendarProjection` is a pure state machine that tracks the active desired
//! window, enforces bounded in-flight concurrency, coalesces queued pending
//! requests, cancels superseded reads, and validates every reply against its
//! window, timezone, and Vault invalidation epoch.
//!
//! `CalendarLoader` executes the emitted effects on background threads and
//! feeds completion messages back into `CalendarProjection::update`. Dropping
//! the loader signals cancellation without blocking terminal exit.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
};

use super::daemon_views::Views;
use anyhow::{Error, Result};
use chrono_tz::Tz;
use mcbtodo_client::daemon_client::{self, ViewUpdate};
use mcbtodo_domain::{CalendarItem, time::DateSpan};
use mcbtodo_platform::WorkspacePaths;

/// Maximum concurrent in-flight CalendarStream reads.
///
/// Allowing two slots lets a newly navigated window or view start immediately
/// even while a superseded read is still cancelling or unwinding, while
/// keeping background threads strictly bounded and coalescing rapid bursts.
pub(super) const MAX_IN_FLIGHT: usize = 2;

#[derive(Debug)]
pub(super) struct CalendarLoading;

impl fmt::Display for CalendarLoading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Loading Calendar…")
    }
}

impl std::error::Error for CalendarLoading {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CalendarKey {
    pub(super) dates: DateSpan,
    pub(super) timezone: Tz,
    pub(super) vault_epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct RequestId(pub(super) u64);

#[derive(Debug)]
pub(super) enum CalendarMessage {
    /// Normal calendar browsing needs the projection for `(dates, timezone)`.
    NeedWindow { dates: DateSpan, timezone: Tz },
    /// The active screen no longer needs a calendar projection.
    ClearDesired,
    /// Vault state changed, daemon watcher invalidated, or user requested reload.
    InvalidateVault,
    /// A background read finished with rows or an error.
    Response {
        request_id: RequestId,
        key: CalendarKey,
        result: Result<Vec<CalendarItem>, String>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CalendarEffect {
    Cancel(RequestId),
    Fetch {
        request_id: RequestId,
        key: CalendarKey,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalendarUpdate {
    None,
    Redraw,
    RowsChanged,
}

impl CalendarUpdate {
    pub(super) fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::RowsChanged, _) | (_, Self::RowsChanged) => Self::RowsChanged,
            (Self::Redraw, _) | (_, Self::Redraw) => Self::Redraw,
            (Self::None, Self::None) => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InFlightRequest {
    request_id: RequestId,
    key: CalendarKey,
    cancelled: bool,
}

type CachedCalendar = Result<Rc<[CalendarItem]>, String>;

pub(super) struct CalendarProjection {
    vault_epoch: u64,
    next_request_id: u64,
    desired: Option<CalendarKey>,
    cached: Option<(CalendarKey, CachedCalendar)>,
    in_flight: Vec<InFlightRequest>,
    queued: Option<CalendarKey>,
    max_in_flight: usize,
}

impl CalendarProjection {
    pub(super) fn new(max_in_flight: usize) -> Self {
        assert!(
            max_in_flight >= 1,
            "calendar projection needs at least one slot"
        );
        Self {
            vault_epoch: 0,
            next_request_id: 1,
            desired: None,
            cached: None,
            in_flight: Vec::new(),
            queued: None,
            max_in_flight,
        }
    }

    pub(super) fn cached(
        &self,
        dates: DateSpan,
        timezone: Tz,
    ) -> Option<Result<Rc<[CalendarItem]>>> {
        let key = CalendarKey {
            dates,
            timezone,
            vault_epoch: self.vault_epoch,
        };
        self.cached
            .as_ref()
            .filter(|(cached_key, _)| *cached_key == key)
            .map(|(_, rows)| rows.clone().map_err(Error::msg))
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.in_flight.is_empty() || self.queued.is_some()
    }

    pub(super) fn update(
        &mut self,
        message: CalendarMessage,
    ) -> (CalendarUpdate, Vec<CalendarEffect>) {
        match message {
            CalendarMessage::NeedWindow { dates, timezone } => {
                let key = CalendarKey {
                    dates,
                    timezone,
                    vault_epoch: self.vault_epoch,
                };
                let changed = self.desired != Some(key);
                self.forget_unmatched_error(Some(key));
                self.desired = Some(key);
                let mut effects = self.cancel_unmatched(Some(key));
                if self.is_cached(&key) {
                    self.queued = None;
                    return (CalendarUpdate::None, effects);
                }
                if self.has_active_in_flight(&key) {
                    self.queued = None;
                    return (CalendarUpdate::None, effects);
                }
                self.schedule(key, &mut effects);
                let update = if changed {
                    CalendarUpdate::Redraw
                } else {
                    CalendarUpdate::None
                };
                (update, effects)
            }
            CalendarMessage::ClearDesired => {
                self.forget_unmatched_error(None);
                self.desired = None;
                self.queued = None;
                let effects = self.cancel_unmatched(None);
                (CalendarUpdate::None, effects)
            }
            CalendarMessage::InvalidateVault => {
                self.vault_epoch = self.vault_epoch.wrapping_add(1);
                self.desired = None;
                self.cached = None;
                self.queued = None;
                let effects = self.cancel_unmatched(None);
                (CalendarUpdate::Redraw, effects)
            }
            CalendarMessage::Response {
                request_id,
                key,
                result,
            } => {
                let Some(index) = self
                    .in_flight
                    .iter()
                    .position(|entry| entry.request_id == request_id)
                else {
                    return (CalendarUpdate::None, Vec::new());
                };
                let entry = self.in_flight.swap_remove(index);
                let valid = !entry.cancelled
                    && entry.key == key
                    && self.desired == Some(key)
                    && key.vault_epoch == self.vault_epoch;
                let update = if valid {
                    let ok = result.is_ok();
                    self.cached = Some((key, result.map(Rc::from)));
                    if ok {
                        CalendarUpdate::RowsChanged
                    } else {
                        CalendarUpdate::Redraw
                    }
                } else {
                    CalendarUpdate::None
                };
                let mut effects = Vec::new();
                if let Some(queued_key) = self.queued.take()
                    && self.desired == Some(queued_key)
                    && queued_key.vault_epoch == self.vault_epoch
                    && !self.is_cached(&queued_key)
                    && !self.has_active_in_flight(&queued_key)
                {
                    self.schedule(queued_key, &mut effects);
                }
                (update, effects)
            }
        }
    }

    fn is_cached(&self, key: &CalendarKey) -> bool {
        self.cached
            .as_ref()
            .is_some_and(|(cached_key, _)| cached_key == key)
    }

    fn forget_unmatched_error(&mut self, keep: Option<CalendarKey>) {
        if matches!(&self.cached, Some((key, Err(_))) if Some(*key) != keep) {
            self.cached = None;
        }
    }

    fn has_active_in_flight(&self, key: &CalendarKey) -> bool {
        self.in_flight
            .iter()
            .any(|entry| !entry.cancelled && entry.key == *key)
    }

    fn cancel_unmatched(&mut self, keep: Option<CalendarKey>) -> Vec<CalendarEffect> {
        let mut effects = Vec::new();
        for entry in &mut self.in_flight {
            if !entry.cancelled && Some(entry.key) != keep {
                entry.cancelled = true;
                effects.push(CalendarEffect::Cancel(entry.request_id));
            }
        }
        effects
    }

    fn schedule(&mut self, key: CalendarKey, effects: &mut Vec<CalendarEffect>) {
        if self.in_flight.len() < self.max_in_flight {
            let request_id = RequestId(self.next_request_id);
            self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
            self.in_flight.push(InFlightRequest {
                request_id,
                key,
                cancelled: false,
            });
            self.queued = None;
            effects.push(CalendarEffect::Fetch { request_id, key });
        } else {
            // Bounded concurrency: coalesce rapid navigation into a single latest pending slot.
            self.queued = Some(key);
        }
    }
}

type FetchFn = dyn Fn(&WorkspacePaths, DateSpan, Tz, &AtomicBool) -> Result<Vec<CalendarItem>, String>
    + Send
    + Sync;

enum Reply {
    Calendar(Result<Vec<CalendarItem>, String>),
    Shared(Result<Box<ViewUpdate>>),
}
type Completion = (RequestId, CalendarKey, Reply);

pub(super) struct CalendarLoader {
    pub(super) views: Option<Rc<RefCell<Views>>>,
    projection: CalendarProjection,
    paths: WorkspacePaths,
    cancel_flags: HashMap<RequestId, Arc<AtomicBool>>,
    reply_tx: Sender<Completion>,
    reply_rx: Receiver<Completion>,
    fetcher: Arc<FetchFn>,
}

impl CalendarLoader {
    pub(super) fn new(paths: WorkspacePaths) -> Self {
        Self::with_config(
            paths,
            MAX_IN_FLIGHT,
            Arc::new(|paths, dates, timezone, cancelled| {
                daemon_client::calendar_cancellable(paths, dates, timezone, cancelled)
                    .map_err(|error| format!("{error:#}"))
            }),
        )
    }

    fn with_config(paths: WorkspacePaths, max_in_flight: usize, fetcher: Arc<FetchFn>) -> Self {
        let (reply_tx, reply_rx) = mpsc::channel();
        Self {
            views: None,
            projection: CalendarProjection::new(max_in_flight),
            paths,
            cancel_flags: HashMap::new(),
            reply_tx,
            reply_rx,
            fetcher,
        }
    }

    pub(super) fn cached(
        &self,
        dates: DateSpan,
        timezone: Tz,
    ) -> Option<Result<Rc<[CalendarItem]>>> {
        self.projection.cached(dates, timezone)
    }

    pub(super) fn has_pending(&self) -> bool {
        self.projection.has_pending()
    }

    pub(super) fn dispatch(&mut self, message: CalendarMessage) -> CalendarUpdate {
        let (update, effects) = self.projection.update(message);
        self.execute_effects(effects).merge(update)
    }

    pub(super) fn poll(&mut self) -> CalendarUpdate {
        let mut combined = CalendarUpdate::None;
        loop {
            match self.reply_rx.try_recv() {
                Ok((request_id, key, reply)) => {
                    let flag = self.cancel_flags.remove(&request_id);
                    // Never apply stale patches, including a cancelled read
                    // whose date range is already desired again.
                    let result = match reply {
                        Reply::Calendar(rows) => rows,
                        Reply::Shared(response) => {
                            if flag.is_some_and(|f| !f.load(Ordering::Acquire))
                                && self.projection.desired == Some(key)
                                && let Some(views) = &self.views
                            {
                                views.borrow_mut().finish_calendar(
                                    request_id,
                                    key.dates,
                                    key.timezone,
                                    response.map(|update| *update),
                                )
                            } else {
                                Err("Calendar was superseded".into())
                            }
                        }
                    };
                    let update = self.dispatch(CalendarMessage::Response {
                        request_id,
                        key,
                        result,
                    });
                    combined = combined.merge(update);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        combined
    }

    fn execute_effects(&mut self, effects: Vec<CalendarEffect>) -> CalendarUpdate {
        let mut combined = CalendarUpdate::None;
        for effect in effects {
            match effect {
                CalendarEffect::Cancel(request_id) => {
                    if let Some(views) = &self.views {
                        views.borrow_mut().cancel_calendar(request_id);
                    }
                    if let Some(flag) = self.cancel_flags.get(&request_id) {
                        flag.store(true, Ordering::Release);
                    }
                }
                CalendarEffect::Fetch { request_id, key } => {
                    if (key.dates.through() - key.dates.start()).num_days() >= 366 {
                        combined = combined.merge(self.dispatch(CalendarMessage::Response {
                            request_id,
                            key,
                            result: Err("expected at most 366 inclusive dates".into()),
                        }));
                        continue;
                    }
                    let request = if let Some(views) = &self.views {
                        let cached = views.borrow().calendar_result(key.dates, key.timezone);
                        if let Some(result) = cached {
                            combined = combined.merge(self.dispatch(CalendarMessage::Response {
                                request_id,
                                key,
                                result,
                            }));
                            continue;
                        }
                        Some(
                            views
                                .borrow_mut()
                                .start_calendar(request_id, key.dates, key.timezone),
                        )
                    } else {
                        None
                    };
                    let cancelled = Arc::new(AtomicBool::new(false));
                    let flag = Arc::clone(&cancelled);
                    let paths = self.paths.clone();
                    let reply_tx = self.reply_tx.clone();
                    let fetcher = Arc::clone(&self.fetcher);
                    let spawned = thread::Builder::new()
                        .name("mcbtodo-calendar".into())
                        .spawn(move || {
                            let reply = match request {
                                Some(request) => Reply::Shared(
                                    daemon_client::fetch_view_update_cancellable(
                                        &paths, request, &flag,
                                    )
                                    .map(Box::new),
                                ),
                                None => {
                                    Reply::Calendar(fetcher(&paths, key.dates, key.timezone, &flag))
                                }
                            };
                            let _ = reply_tx.send((request_id, key, reply));
                        });
                    match spawned {
                        Ok(_) => {
                            self.cancel_flags.insert(request_id, cancelled);
                        }
                        Err(error) => {
                            if let Some(views) = &self.views {
                                views.borrow_mut().cancel_calendar(request_id);
                            }
                            let update = self.dispatch(CalendarMessage::Response {
                                request_id,
                                key,
                                result: Err(format!("Cannot start calendar reader: {error}")),
                            });
                            combined = combined.merge(update);
                        }
                    }
                }
            }
        }
        combined
    }
}

impl Drop for CalendarLoader {
    fn drop(&mut self) {
        // Never block terminal exit waiting for a stalled background IPC read.
        for flag in self.cancel_flags.values() {
            flag.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    use mcbtodo_domain::{CalendarKind, Id, Occurrence, time::Span};

    use super::*;

    fn span(start: &str, through: &str) -> DateSpan {
        DateSpan::new(start.parse().unwrap(), through.parse().unwrap()).unwrap()
    }

    fn item(id: u128, date: &str, title: &str) -> CalendarItem {
        let day = date.parse().unwrap();
        CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(id),
            title: title.into(),
            kind: CalendarKind::Event,
            busy: true,
            occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(day, day).unwrap())),
        }
    }

    #[test]
    fn out_of_order_response_and_late_error_never_overwrite_active_window() {
        let mut proj = CalendarProjection::new(2);
        let feb = span("2027-02-01", "2027-02-28");
        let day = span("2027-02-01", "2027-02-01");
        let tz = chrono_tz::Asia::Shanghai;

        let (upd, effects) = proj.update(CalendarMessage::NeedWindow {
            dates: feb,
            timezone: tz,
        });
        assert_eq!(upd, CalendarUpdate::Redraw);
        let [
            CalendarEffect::Fetch {
                request_id: feb_id,
                key: feb_key,
            },
        ] = effects.as_slice()
        else {
            panic!("expected single Fetch for Feb, got {effects:?}");
        };
        let (feb_id, feb_key) = (*feb_id, *feb_key);

        // User opens Agenda while February month read is still held.
        let (upd, effects) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: tz,
        });
        assert_eq!(upd, CalendarUpdate::Redraw);
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0], CalendarEffect::Cancel(feb_id));
        let CalendarEffect::Fetch {
            request_id: day_id,
            key: day_key,
        } = effects[1]
        else {
            panic!("expected immediate Fetch for Agenda, got {effects:?}");
        };

        // Agenda arrives first.
        let (upd, effects) = proj.update(CalendarMessage::Response {
            request_id: day_id,
            key: day_key,
            result: Ok(vec![item(6, "2027-02-01", "Fixture Focus Anchor 0006")]),
        });
        assert_eq!(upd, CalendarUpdate::RowsChanged);
        assert!(effects.is_empty());
        assert_eq!(
            proj.cached(day, tz).unwrap().unwrap()[0].title,
            "Fixture Focus Anchor 0006"
        );

        // Late February reply arrives after Agenda is already displayed: must be ignored.
        let (upd, effects) = proj.update(CalendarMessage::Response {
            request_id: feb_id,
            key: feb_key,
            result: Ok(vec![item(1, "2027-02-01", "Stale February")]),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert!(effects.is_empty());
        assert_eq!(
            proj.cached(day, tz).unwrap().unwrap()[0].title,
            "Fixture Focus Anchor 0006"
        );
        assert!(proj.cached(feb, tz).is_none());

        // Navigate back to Feb, then cancel with a third window and deliver a late error.
        let (_, effects) = proj.update(CalendarMessage::NeedWindow {
            dates: feb,
            timezone: tz,
        });
        let [
            CalendarEffect::Fetch {
                request_id: feb_id_2,
                key: feb_key_2,
            },
        ] = effects.as_slice()
        else {
            panic!("expected Fetch for Feb");
        };
        let (feb_id_2, feb_key_2) = (*feb_id_2, *feb_key_2);
        let (_, effects) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: tz,
        });
        // `day` is still cached, so it stays displayed while `feb_id_2` is cancelled.
        assert_eq!(effects, vec![CalendarEffect::Cancel(feb_id_2)]);
        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: feb_id_2,
            key: feb_key_2,
            result: Err("connection reset".into()),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert_eq!(
            proj.cached(day, tz).unwrap().unwrap()[0].title,
            "Fixture Focus Anchor 0006"
        );
    }

    #[test]
    fn bounded_concurrency_coalesces_rapid_navigation_to_latest_window() {
        let mut proj = CalendarProjection::new(2);
        let tz = chrono_tz::UTC;
        let d1 = span("2027-01-01", "2027-01-01");
        let d2 = span("2027-01-02", "2027-01-02");
        let d3 = span("2027-01-03", "2027-01-03");
        let d4 = span("2027-01-04", "2027-01-04");
        let d5 = span("2027-01-05", "2027-01-05");

        let (_, e1) = proj.update(CalendarMessage::NeedWindow {
            dates: d1,
            timezone: tz,
        });
        let CalendarEffect::Fetch {
            request_id: id1,
            key: k1,
        } = e1[0]
        else {
            panic!();
        };

        let (_, e2) = proj.update(CalendarMessage::NeedWindow {
            dates: d2,
            timezone: tz,
        });
        assert_eq!(e2[0], CalendarEffect::Cancel(id1));
        let CalendarEffect::Fetch {
            request_id: id2,
            key: k2,
        } = e2[1]
        else {
            panic!();
        };

        // Slots are now full (2/2). Navigating across d3, d4, d5 must NOT start new fetches;
        // it cancels id2 and coalesces pending work to d5 only.
        let (_, e3) = proj.update(CalendarMessage::NeedWindow {
            dates: d3,
            timezone: tz,
        });
        assert_eq!(e3, vec![CalendarEffect::Cancel(id2)]);
        let (_, e4) = proj.update(CalendarMessage::NeedWindow {
            dates: d4,
            timezone: tz,
        });
        assert!(e4.is_empty());
        let (_, e5) = proj.update(CalendarMessage::NeedWindow {
            dates: d5,
            timezone: tz,
        });
        assert!(e5.is_empty());
        assert_eq!(proj.in_flight.len(), 2);

        // Once id1 exits, the single coalesced window d5 is dispatched immediately.
        let (upd, next) = proj.update(CalendarMessage::Response {
            request_id: id1,
            key: k1,
            result: Err("cancelled".into()),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert_eq!(next.len(), 1);
        let CalendarEffect::Fetch {
            request_id: id5,
            key: k5,
        } = next[0]
        else {
            panic!("expected coalesced Fetch for d5, got {next:?}");
        };
        assert_eq!(k5.dates, d5);

        // id2 exits late: discarded.
        let (upd, next) = proj.update(CalendarMessage::Response {
            request_id: id2,
            key: k2,
            result: Ok(vec![item(2, "2027-01-02", "Stale d2")]),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert!(next.is_empty());

        // d5 completes and becomes visible.
        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: id5,
            key: k5,
            result: Ok(vec![item(5, "2027-01-05", "Target d5")]),
        });
        assert_eq!(upd, CalendarUpdate::RowsChanged);
        assert_eq!(proj.cached(d5, tz).unwrap().unwrap()[0].title, "Target d5");
    }

    #[test]
    fn timezone_and_vault_invalidation_reject_stale_responses_and_recover_from_errors() {
        let mut proj = CalendarProjection::new(2);
        let day = span("2027-02-01", "2027-02-01");
        let shanghai = chrono_tz::Asia::Shanghai;
        let utc = chrono_tz::UTC;

        let (_, e1) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: shanghai,
        });
        let CalendarEffect::Fetch {
            request_id: id1,
            key: k1,
        } = e1[0]
        else {
            panic!();
        };

        // Switch timezone while Shanghai request is in flight.
        let (_, e2) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: utc,
        });
        assert_eq!(e2[0], CalendarEffect::Cancel(id1));
        let CalendarEffect::Fetch {
            request_id: id2,
            key: k2,
        } = e2[1]
        else {
            panic!();
        };
        assert_eq!(k2.timezone, utc);

        // Stale Shanghai reply must not install under UTC.
        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: id1,
            key: k1,
            result: Ok(vec![item(1, "2027-02-01", "Shanghai stale")]),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert!(proj.cached(day, utc).is_none());

        // UTC request fails (connection error), then Vault invalidation retries and recovers.
        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: id2,
            key: k2,
            result: Err("Start mcbtodo serve and try again".into()),
        });
        assert_eq!(upd, CalendarUpdate::Redraw);
        assert!(proj.cached(day, utc).unwrap().is_err());

        let (upd, effects) = proj.update(CalendarMessage::InvalidateVault);
        assert_eq!(upd, CalendarUpdate::Redraw);
        assert!(effects.is_empty());
        assert!(proj.cached(day, utc).is_none());
        let (_, e3) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: utc,
        });
        let CalendarEffect::Fetch {
            request_id: id3,
            key: k3,
        } = e3[0]
        else {
            panic!("expected retry fetch after invalidation");
        };
        assert_eq!(k3.vault_epoch, 1);

        // Invalidate again while id3 is in flight: old epoch reply must be rejected.
        let (_, e4) = proj.update(CalendarMessage::InvalidateVault);
        assert_eq!(e4, vec![CalendarEffect::Cancel(id3)]);
        let (_, e4) = proj.update(CalendarMessage::NeedWindow {
            dates: day,
            timezone: utc,
        });
        let CalendarEffect::Fetch {
            request_id: id4,
            key: k4,
        } = e4[0]
        else {
            panic!();
        };
        assert_eq!(k4.vault_epoch, 2);
        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: id3,
            key: k3,
            result: Ok(vec![item(3, "2027-02-01", "Old epoch")]),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert!(proj.cached(day, utc).is_none());

        let (upd, _) = proj.update(CalendarMessage::Response {
            request_id: id4,
            key: k4,
            result: Ok(vec![item(4, "2027-02-01", "Recovered epoch 2")]),
        });
        assert_eq!(upd, CalendarUpdate::RowsChanged);
        assert_eq!(
            proj.cached(day, utc).unwrap().unwrap()[0].title,
            "Recovered epoch 2"
        );
    }

    #[test]
    fn cancelled_same_window_error_does_not_poison_revisited_window() {
        let mut proj = CalendarProjection::new(2);
        let tz = chrono_tz::UTC;
        let feb = span("2027-02-01", "2027-02-28");
        let mar = span("2027-03-01", "2027-03-31");

        let (_, e1) = proj.update(CalendarMessage::NeedWindow {
            dates: feb,
            timezone: tz,
        });
        let CalendarEffect::Fetch {
            request_id: id_feb_1,
            key: k_feb_1,
        } = e1[0]
        else {
            panic!();
        };
        let (_, e2) = proj.update(CalendarMessage::NeedWindow {
            dates: mar,
            timezone: tz,
        });
        let CalendarEffect::Fetch {
            request_id: id_mar,
            key: _,
        } = e2[1]
        else {
            panic!();
        };

        // Revisit Feb while id_feb_1 is already cancelled and id_mar occupies slot 2.
        let (_, e3) = proj.update(CalendarMessage::NeedWindow {
            dates: feb,
            timezone: tz,
        });
        assert_eq!(e3, vec![CalendarEffect::Cancel(id_mar)]);

        // Cancelled id_feb_1 returns an error: must NOT poison Feb, and must dispatch fresh Feb.
        let (upd, next) = proj.update(CalendarMessage::Response {
            request_id: id_feb_1,
            key: k_feb_1,
            result: Err("local transport cancelled".into()),
        });
        assert_eq!(upd, CalendarUpdate::None);
        assert!(proj.cached(feb, tz).is_none());
        assert!(matches!(
            next.as_slice(),
            [CalendarEffect::Fetch { key, .. }] if key.dates == feb
        ));
    }

    #[test]
    fn dropping_loader_cancels_and_returns_immediately_without_waiting_for_blocked_worker() {
        let dir = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(dir.path().to_owned());
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let observed_cancel = Arc::new(AtomicBool::new(false));
        let observed_cancel_worker = Arc::clone(&observed_cancel);

        let fetcher: Arc<FetchFn> = Arc::new(move |_, _, _, cancelled| {
            let _ = started_tx.send(());
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
            observed_cancel_worker.store(cancelled.load(Ordering::Acquire), Ordering::Release);
            Ok(Vec::new())
        });

        let mut loader = CalendarLoader::with_config(paths, 2, fetcher);
        loader.dispatch(CalendarMessage::NeedWindow {
            dates: span("2027-02-01", "2027-02-28"),
            timezone: chrono_tz::Asia::Shanghai,
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let started = Instant::now();
        drop(loader);
        assert!(started.elapsed() < Duration::from_millis(100));

        let _ = release_tx.send(());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !observed_cancel.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(observed_cancel.load(Ordering::Acquire));
    }
}
