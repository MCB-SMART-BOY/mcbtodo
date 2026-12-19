//! Small, default-workspace reads on the same owner as submissions. No
//! combined view or Meros Store is built just to answer a headless query.
//! The validated Vault DAG already contains the required direct edges.
use super::{
    CalendarStats, Id, MerosGraphError, MerosWorkUnitGraph, Ticket, Vault, VaultObservation,
    calendar::Calendars,
};
use crate::work_summary as summary;
use chrono::{Datelike, NaiveDate, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{DailyPage, DailyQuery, DailyResult, WorkUnitStatus, time::DateSpan};
use mcbtodo_vault::CaptureMode;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyRequest {
    pub query: DailyQuery,
    pub version: Option<Id>,
    pub offset: u32,
    pub limit: u16,
}

#[derive(Debug, thiserror::Error)]
pub enum DailyError {
    #[error("No work unit matches this UUID or exact title")]
    Missing,
    #[error("{0}")]
    MissingEntry(&'static str),
    #[error("Multiple matches. Use one of these UUIDs:\n{0}")]
    AmbiguousEntry(String),
    #[error("Multiple work units match. Use a UUID from these candidates:\n{0}")]
    Ambiguous(String),
    #[error("The workspace changed. Restart this query from the first page")]
    Stale,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Could not project the selected calendar day")]
    Calendar,
    #[error("Batch target {position}: {source}")]
    Target {
        position: usize,
        source: Box<DailyError>,
    },
}

/// A projection may fail (missing target, changed page, etc.) after a
/// successful capture. Publish subscriber updates even in that case.
pub type DailyUpdate = super::ReadUpdate<Result<Box<DailyPage>, DailyError>>;
pub type DailyTicket = Ticket<Result<DailyUpdate, MerosGraphError>>;

mod edit;
mod planning;
impl MerosWorkUnitGraph {
    /// No prior lookup or second capture. The selected revision, transition
    /// and direct unlocks all refer to the same locked preflight.
    pub fn submit_done(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        target: String,
        revision: Option<String>,
        origin: Id,
    ) -> Result<super::CommandTicket<mcbtodo_domain::DoneReceipt>, MerosGraphError> {
        use mcbtodo_vault::WriteError;
        self.submit_with_feedback(root, timezone, active, move |session, root| {
            session
                .publish_completion(root, timezone, origin, |vault| {
                    let id = Index::select(vault, &target, None)
                        .map_err(|e| WriteError::InvalidDocument(e.into()))?;
                    if let Some(token) = revision {
                        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(WriteError::InvalidDocument(
                                DailyError::Invalid("Use the full SHA-256 revision").into(),
                            ));
                        }
                        let expected = vault.revision(id).expect("work unit revision");
                        if !token.eq_ignore_ascii_case(&expected.digest()) {
                            return Err(WriteError::StaleRevision { id });
                        }
                    }
                    Ok(id)
                })
                .map(|(receipt, observed)| (receipt, Some(observed)))
        })
    }

    /// Resolve all titles under a single lock. UUID-only batches skip the
    /// name index. The Vault pins the postimage before releasing that lock.
    pub fn submit_done_batch(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        targets: Vec<String>,
        origin: Id,
    ) -> Result<super::CommandTicket<mcbtodo_domain::DoneBatchReceipt>, MerosGraphError> {
        use mcbtodo_vault::WriteError;
        self.submit_with_feedback(root, timezone, active, move |session, root| {
            if !(1..=mcbtodo_domain::MAX_DONE_TARGETS).contains(&targets.len())
                || targets.iter().any(|t| t.trim().is_empty())
            {
                return Err(WriteError::InvalidDocument(
                    DailyError::Invalid("invalid completion batch size or blank target").into(),
                ));
            }
            session
                .publish_completions(root, timezone, origin, |vault| {
                    let mut names = None;
                    targets
                        .iter()
                        .enumerate()
                        .map(|(index, target)| {
                            Index::select(vault, target, Some(&mut names)).map_err(|e| {
                                WriteError::InvalidDocument(
                                    DailyError::Target {
                                        position: index + 1,
                                        source: Box::new(e),
                                    }
                                    .into(),
                                )
                            })
                        })
                        .collect()
                })
                .map(|(receipt, obs)| (receipt, Some(obs)))
        })
    }

    /// Capture once. When a subscriber is active, project the same change
    /// batch before releasing the owner. No `Arc<Vault>` escapes to the client.
    pub fn submit_daily(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        mode: CaptureMode,
        request: DailyRequest,
        published: Option<u64>,
        active: Option<(DateSpan, Id)>,
    ) -> Result<DailyTicket, MerosGraphError> {
        self.submit_read(root, timezone, mode, published, active, move |read| {
            read.index.query(read.current, request, read.stats)
        })
    }
}

/// Optional indexes are populated independently on first use. A version is
/// local to this runtime owner and source, not to a particular query or day.
#[derive(Default)]
pub(super) struct Index {
    source: Option<u64>,
    version: Id,
    ready: Option<BTreeSet<Id>>,
    // Last sequential UUID page. Other readers and arbitrary offsets can
    // fall back to rank traversal without affecting the selected result.
    ready_cursor: Option<(Id, usize, Id)>,
    names: Option<Names>,
    pub(super) calendars: Calendars,
    review: Option<Review>,
    // One target at the current revision, bounded by the largest in-degree.
    blockers: Option<(Id, Vec<Id>)>,
}

// Index the reasons, not a second copy of the graph. Titles and blockers
// are taken from the same observed Vault as the requested page.
#[derive(Default)]
struct Review {
    date: NaiveDate,
    rows: BTreeMap<Id, Reasons>,
    order: BTreeSet<(ReviewOrder, Id)>,
}

type ReviewOrder = (u8, bool, Option<NaiveDate>);
struct Reasons {
    overdue: bool,
    unscheduled: bool,
    previous: Option<mcbtodo_domain::time::DateTimeSpan>,
    key: ReviewOrder,
}

impl Review {
    fn item(&self, vault: &Vault, id: Id) -> mcbtodo_domain::ReviewItem {
        let reason = &self.rows[&id];
        mcbtodo_domain::ReviewItem {
            item: summary(vault, id),
            revision: vault.revision(id).unwrap().digest(),
            overdue: reason.overdue,
            unscheduled: reason.unscheduled,
            yesterday: reason.previous.is_some(),
            previous: reason.previous,
        }
    }

    fn update(&mut self, vault: &Vault, id: Id) {
        if let Some(old) = self.rows.remove(&id) {
            self.order.remove(&(old.key, id));
        }
        let Some(doc) = vault.work_unit(id) else {
            return;
        };
        let work = &doc.data;
        if matches!(
            work.status,
            WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
        ) {
            return;
        }
        let zone = vault.timezone();
        let due = work.deadline.and_then(|d| d.local_date(zone));
        let overdue = due.is_some_and(|d| d < self.date);
        let mut previous = None;
        let mut unscheduled = true;
        for block in &work.time_blocks {
            let span = block.when;
            // Half-open intervals. A block ending at midnight belongs
            // to yesterday. An overnight block still in progress does not.
            let last = (span.end() - chrono::Duration::nanoseconds(1))
                .with_timezone(&zone)
                .date_naive();
            if last >= self.date {
                unscheduled = false;
            } else if Some(last) == self.date.pred_opt()
                && previous
                    .is_none_or(|old: mcbtodo_domain::time::DateTimeSpan| old.end() < span.end())
            {
                previous = Some(span);
            }
        }
        if !overdue && !unscheduled && previous.is_none() {
            return;
        }
        let group = if overdue {
            0
        } else if previous.is_some() {
            1
        } else {
            2
        };
        let key = (group, due.is_none(), due);
        self.rows.insert(
            id,
            Reasons {
                key,
                overdue,
                unscheduled,
                previous,
            },
        );
        self.order.insert((key, id));
    }
}

#[derive(Default)]
struct Names {
    by_id: BTreeMap<Id, Arc<str>>,
    by_title: BTreeSet<(Arc<str>, Id)>,
}

impl Names {
    fn update(&mut self, id: Id, new: Option<&str>) {
        if self.by_id.get(&id).map(AsRef::as_ref) == new {
            return;
        }
        if let Some(old) = self.by_id.remove(&id) {
            self.by_title.remove(&(old, id));
        }
        if let Some(title) = new {
            let title: Arc<str> = title.into();
            self.by_title.insert((title.clone(), id));
            self.by_id.insert(id, title);
        }
    }

    fn from_vault(vault: &Vault) -> Self {
        // Bulk-build in UUID order, then sort the shared title references once.
        let by_id: BTreeMap<Id, Arc<str>> = vault
            .work_units()
            .map(|unit| (unit.data.id, Arc::from(unit.title.as_str())))
            .collect();
        let by_title = by_id
            .iter()
            .map(|(&id, title)| (title.clone(), id))
            .collect();
        Self { by_id, by_title }
    }

    fn exact(&self, title: &str) -> impl Iterator<Item = Id> {
        let key: Arc<str> = title.into();
        self.by_title
            .range((key.clone(), Id::nil())..=(key, Id::max()))
            .map(|(_, id)| *id)
    }
}

impl Index {
    pub(super) fn calendar(
        &mut self,
        current: &VaultObservation,
        span: DateSpan,
        stats: &mut CalendarStats,
    ) -> anyhow::Result<Vec<crate::CalendarItem>> {
        self.observe(current);
        self.calendars.calendar(&current.vault, span, stats)
    }

    fn review_for(&mut self, vault: &Vault, date: NaiveDate) -> Result<&Review, DailyError> {
        if !(1..=9999).contains(&date.year()) {
            return Err(DailyError::Invalid("Invalid date"));
        }
        if self.review.as_ref().is_none_or(|r| r.date != date) {
            let mut review = Review {
                date,
                ..Review::default()
            };
            for doc in vault.work_units() {
                review.update(vault, doc.data.id);
            }
            self.review = Some(review);
        }
        let review = self.review.as_ref().unwrap();
        Ok(review)
    }

    pub(super) fn observe(&mut self, current: &VaultObservation) {
        let batch = &current.changes;
        if self.source == Some(batch.revision) {
            return;
        }
        if self.source.is_none() || self.source != batch.base {
            *self = Self {
                source: Some(batch.revision),
                version: Id::new_v4(),
                ..Self::default()
            };
            return;
        }
        self.calendars.observe(batch);
        let vault = &current.vault;
        let graph = vault.task_graph();
        if let Some(names) = &mut self.names {
            for &id in batch.documents.keys() {
                names.update(id, vault.work_unit(id).map(|unit| unit.title.as_str()));
            }
        }
        if let Some(ready) = &mut self.ready {
            let mut refresh = |key: &Id| {
                if graph.actionable(*key) {
                    ready.insert(*key);
                } else {
                    ready.remove(key);
                }
            };
            for id in batch.documents.keys() {
                refresh(id);
                if batch.blocked_changes.is_none() {
                    graph.dependents(*id).iter().for_each(&mut refresh);
                }
            }
            if let Some(changes) = &batch.blocked_changes {
                changes.iter().for_each(refresh);
            }
        }
        // The single hot why target keeps sorted IDs, never stale titles.
        // A cached target can gain or lose blockers even when it stays
        // blocked. Invalidate only when its incoming edges actually changed.
        let incoming_changed = self.blockers.as_ref().is_some_and(|(target, _)| {
            batch.dependencies.as_ref().is_none_or(|d| {
                let interval = (*target, Id::nil())..=(*target, Id::max());
                d.added.range(interval.clone()).next().is_some()
                    || d.removed.range(interval).next().is_some()
            })
        });
        if incoming_changed || batch.documents.len() > 16 {
            self.blockers = None;
        } else if let Some((target, blockers)) = &mut self.blockers {
            let deps = graph.prerequisites(*target).expect("unchanged graph");
            for id in batch.documents.keys().filter(|id| deps.contains(*id)) {
                let completed = vault
                    .work_unit(*id)
                    .expect("verified prerequisite")
                    .data
                    .status
                    == WorkUnitStatus::Completed;
                match (blockers.binary_search(id), completed) {
                    (Ok(i), true) => {
                        blockers.remove(i);
                    }
                    (Err(i), false) => blockers.insert(i, *id),
                    _ => {}
                }
            }
        }
        if let Some(review) = &mut self.review {
            for id in batch.documents.keys() {
                review.update(vault, *id);
            }
        }
        self.version = Id::new_v4();
        self.source = Some(batch.revision);
    }

    fn resolve(&mut self, vault: &Vault, target: &str) -> Result<Id, DailyError> {
        Self::select(vault, target, Some(&mut self.names))
    }

    fn select(
        vault: &Vault,
        target: &str,
        index: Option<&mut Option<Names>>,
    ) -> Result<Id, DailyError> {
        if let Ok(id) = target.parse::<Id>() {
            return vault
                .is_work_unit(id)
                .then_some(id)
                .ok_or(DailyError::Missing);
        }
        if target.is_empty() || target.bytes().all(|c| c.is_ascii_digit()) {
            return Err(DailyError::Invalid(
                "Use a UUID or a unique nonnumeric work unit title",
            ));
        }
        let Some(index) = index else {
            // Write preflight can see edits the read index has not observed.
            return Self::unique(
                vault,
                vault
                    .work_units()
                    .filter(|u| u.title == target)
                    .map(|u| u.data.id),
            );
        };
        Self::unique(
            vault,
            index
                .get_or_insert_with(|| Names::from_vault(vault))
                .exact(target),
        )
    }

    fn unique(vault: &Vault, mut found: impl Iterator<Item = Id>) -> Result<Id, DailyError> {
        let id = found.next().ok_or(DailyError::Missing)?;
        let Some(second) = found.next() else {
            return Ok(id);
        };
        let candidates = [id, second]
            .into_iter()
            .chain(found)
            .take(5)
            .map(|id| {
                let item = summary(vault, id);
                let context: String = format!("{} / {}", item.project, item.task)
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(128)
                    .collect();
                format!("{id}  {context}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        Err(DailyError::Ambiguous(candidates))
    }

    pub(super) fn query(
        &mut self,
        current: &VaultObservation,
        request: DailyRequest,
        stats: &mut CalendarStats,
    ) -> Result<Box<DailyPage>, DailyError> {
        self.observe(current);
        if request.version.is_some_and(|v| v != self.version) {
            return Err(DailyError::Stale);
        }
        self.page(&current.vault, request, stats).map(Box::new)
    }

    fn page(
        &mut self,
        vault: &Vault,
        request: DailyRequest,
        stats: &mut CalendarStats,
    ) -> Result<DailyPage, DailyError> {
        if !(1..=request.query.max_limit()).contains(&request.limit)
            || (request.offset != 0 && request.version.is_none())
        {
            return Err(DailyError::Invalid(
                "Invalid page size or missing version for a continuation",
            ));
        }
        let graph = vault.task_graph();
        let start = request.offset as usize;
        let limit = usize::from(request.limit);
        let (data, total) = match request.query {
            DailyQuery::Today { date } => {
                if date.is_none() && start > 0 {
                    return Err(DailyError::Invalid(
                        "Continue with the date from the first page",
                    ));
                }
                let date = date
                    .unwrap_or_else(|| Utc::now().with_timezone(&vault.timezone()).date_naive());
                if !(1..=9999).contains(&date.year()) {
                    return Err(DailyError::Invalid(
                        "Expected a date between years 0001 and 9999",
                    ));
                }
                let agenda = self
                    .calendars
                    .agenda(vault, date, stats)
                    .map_err(|_| DailyError::Calendar)?;
                let total = agenda.len();
                let items = agenda.skip(start).take(limit).cloned().collect();
                (DailyResult::Today { date, items }, total)
            }
            DailyQuery::Review { date } => {
                if date.is_none() && start > 0 {
                    return Err(DailyError::Invalid(
                        "Repeat the review date when continuing",
                    ));
                }
                let date = date
                    .unwrap_or_else(|| Utc::now().with_timezone(&vault.timezone()).date_naive());
                if !(1..=9999).contains(&date.year()) {
                    return Err(DailyError::Invalid("Invalid review date"));
                }
                let review = self.review_for(vault, date)?;
                let items = review
                    .order
                    .iter()
                    .skip(start)
                    .take(limit)
                    .map(|&(_, id)| review.item(vault, id))
                    .collect();
                (DailyResult::Review { date, items }, review.order.len())
            }
            DailyQuery::NextIds => {
                use std::ops::Bound::{Excluded, Unbounded};
                let ready = self
                    .ready
                    .get_or_insert_with(|| graph.actionable_units().collect());
                let ids: Vec<_> = match self.ready_cursor {
                    Some((version, expected, last))
                        if version == self.version && expected == start =>
                    {
                        ready
                            .range((Excluded(last), Unbounded))
                            .take(limit)
                            .copied()
                            .collect()
                    }
                    _ => ready.iter().skip(start).take(limit).copied().collect(),
                };
                self.ready_cursor = ids
                    .last()
                    .map(|&last| (self.version, start + ids.len(), last));
                (DailyResult::NextIds { ids }, ready.len())
            }
            DailyQuery::Next => {
                let ready = self
                    .ready
                    .get_or_insert_with(|| graph.actionable_units().collect());
                let items = ready
                    .iter()
                    .skip(start)
                    .take(limit)
                    .map(|id| summary(vault, *id))
                    .collect();
                (DailyResult::Next { items }, ready.len())
            }
            DailyQuery::Batch {
                kind,
                targets,
                offset,
                limit: detail_limit,
            } => {
                let total = targets.len();
                if !(1..=100).contains(&total) {
                    return Err(DailyError::Invalid("Use 1 to 100 targets per batch"));
                }
                let mut pages = Vec::with_capacity(limit.min(total));
                let mut rows = 0;
                for (index, target) in targets.into_iter().enumerate().skip(start).take(limit) {
                    let page = self
                        .page(
                            vault,
                            DailyRequest {
                                query: kind.single(target),
                                limit: detail_limit,
                                offset,
                                version: request.version,
                            },
                            stats,
                        )
                        .map_err(|source| DailyError::Target {
                            position: index + 1,
                            source: Box::new(source),
                        })?;
                    rows += page.data.rows();
                    pages.push(page);
                    // Bound one owner turn on broad graphs. Ordinary batches
                    // span several transport frames without re-observing.
                    if rows >= 512 {
                        break;
                    }
                }
                (DailyResult::Batch { pages }, total)
            }
            DailyQuery::Summary { target } => {
                if start != 0 {
                    return Err(DailyError::Invalid("A work summary has no continuation"));
                }
                let id = self.resolve(vault, &target)?;
                (
                    DailyResult::Summary {
                        item: summary(vault, id),
                    },
                    1,
                )
            }
            DailyQuery::Show { target } => {
                let id = self.resolve(vault, &target)?;
                let unit = vault.work_unit(id).unwrap();
                let incoming = graph.prerequisites(id).unwrap();
                let outgoing = graph.dependents(id);
                let blocks: Vec<_> = unit
                    .data
                    .time_blocks
                    .iter()
                    .skip(start)
                    .take(limit)
                    .cloned()
                    .collect();
                let start = start.saturating_sub(unit.data.time_blocks.len());
                let limit = limit - blocks.len();
                let prerequisites: Vec<_> = incoming
                    .iter()
                    .skip(start)
                    .take(limit)
                    .map(|id| summary(vault, *id))
                    .collect();
                let dependents = outgoing
                    .iter()
                    .skip(start.saturating_sub(incoming.len()))
                    .take(limit - prerequisites.len())
                    .map(|id| summary(vault, *id))
                    .collect();
                (
                    DailyResult::Show {
                        item: summary(vault, id),
                        revision: crate::revision_digest(vault, id),
                        blocks,
                        prerequisites,
                        dependents,
                    },
                    unit.data.time_blocks.len() + incoming.len() + outgoing.len(),
                )
            }
            DailyQuery::Why { ref target } | DailyQuery::WhyIds { ref target } => {
                let id = self.resolve(vault, target)?;
                if self
                    .blockers
                    .as_ref()
                    .is_none_or(|(target, _)| *target != id)
                {
                    let blockers = if graph.blocked(id) {
                        graph
                            .prerequisites(id)
                            .unwrap()
                            .iter()
                            .copied()
                            .filter(|dep| {
                                vault.work_unit(*dep).unwrap().data.status
                                    != WorkUnitStatus::Completed
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    self.blockers = Some((id, blockers));
                }
                let ids = &self.blockers.as_ref().unwrap().1;
                let total = ids.len();
                let rows = ids.iter().skip(start).take(limit);
                let data = if matches!(request.query, DailyQuery::WhyIds { .. }) {
                    DailyResult::WhyIds {
                        target: id,
                        ids: rows.copied().collect(),
                    }
                } else {
                    DailyResult::Why {
                        item: summary(vault, id),
                        blockers: rows.map(|&dep| summary(vault, dep)).collect(),
                    }
                };
                (data, total)
            }
        };
        if start > total {
            return Err(DailyError::Invalid("Page offset exceeds result size"));
        }
        let total = u32::try_from(total).map_err(|_| DailyError::Invalid("Too many results"))?;
        let next_offset = request.offset.saturating_add(data.rows() as u32);
        Ok(DailyPage {
            version: self.version,
            timezone: vault.timezone().name().to_owned(),
            next_offset: (next_offset < total).then_some(next_offset),
            total,
            data,
        })
    }
}
