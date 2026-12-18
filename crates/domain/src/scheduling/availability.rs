use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

use chrono::{DateTime, Days, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{
    Availability, Id, TimeBlock as EmbeddedTimeBlock,
    time::{DateSpan, DateTimeSpan, Deadline, Span, ZonedMoment, date_window},
};

use super::{
    MAX_QUERY_DAYS, OccurrenceKey, ScheduledCalendarEvent, SchedulingError, SchedulingService,
    SchedulingSource, StandaloneTimeBlock, TimeBlockIdentity, WorkSchedule,
    work_schedule::{UtcInterval, coalesce_utc_intervals},
};

/// A legacy embedded [`crate::TimeBlock`] projected from a v1 `WorkUnit` or
/// `WorkItem` front matter into a [`ScheduleSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmbeddedTimeBlockInput {
    pub owner_id: Id,
    pub index: usize,
    pub block: EmbeddedTimeBlock,
}

/// A native v2 `WorkItem.planned_time` reservation projected into a
/// [`ScheduleSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedTimeInput {
    pub work_item_id: Id,
    pub span: DateTimeSpan,
}

/// Temporal fields that carry business meaning (Roadmap §7.1) without
/// reserving calendar busy time or deducting from availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NonBusyTemporalMarker {
    ActivePeriod { owner_id: Id, span: Span },
    Deadline { owner_id: Id, deadline: Deadline },
    ScheduledDate { owner_id: Id, date: NaiveDate },
    ScheduledStart { owner_id: Id, start: ZonedMoment },
}

/// Provenance of a busy interval or conflict in the scheduling snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OccupancySource {
    CalendarEvent {
        event_id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence: Option<OccurrenceKey>,
    },
    StandaloneTimeBlock {
        identity: TimeBlockIdentity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Id>,
        source: SchedulingSource,
    },
    LegacyEmbeddedTimeBlock {
        owner_id: Id,
        index: usize,
    },
    WorkItemPlannedTime {
        work_item_id: Id,
    },
}

/// A normalized, merged busy interval within an [`AvailabilityReport`],
/// retaining every contributing busy source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusyInterval {
    pub span: DateTimeSpan,
    pub sources: Vec<OccupancySource>,
}

/// Entities or specific occurrences excluded from busy calculation (for
/// example, excluding a block's old slot while previewing or committing a move).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExclusionSet {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub block_ids: BTreeSet<Id>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub occurrence_keys: BTreeSet<OccurrenceKey>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub event_ids: BTreeSet<Id>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub planned_time_work_items: BTreeSet<Id>,
}

impl ExclusionSet {
    pub fn excluding_block(block_id: Id) -> Self {
        let mut set = Self::default();
        set.block_ids.insert(block_id);
        set
    }

    pub fn excluding_occurrence(occurrence: OccurrenceKey) -> Self {
        let mut set = Self::default();
        set.occurrence_keys.insert(occurrence);
        set
    }

    pub fn excluding_planned_time(work_item_id: Id) -> Self {
        let mut set = Self::default();
        set.planned_time_work_items.insert(work_item_id);
        set
    }
}

/// Bounded half-open query for shared availability computation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityQuery {
    window: DateTimeSpan,
    display_timezone: Tz,
    #[serde(default)]
    exclusions: ExclusionSet,
}

impl AvailabilityQuery {
    pub fn new(window: DateTimeSpan) -> Result<Self, SchedulingError> {
        check_span_limit(window)?;
        Ok(Self {
            window,
            display_timezone: window.timezone(),
            exclusions: ExclusionSet::default(),
        })
    }

    pub fn for_dates(days: DateSpan, timezone: Tz) -> Result<Self, SchedulingError> {
        if (days.through() - days.start()).num_days() > MAX_QUERY_DAYS {
            return Err(SchedulingError::QueryWindowTooLarge {
                max_days: MAX_QUERY_DAYS,
            });
        }
        let Some((start, end)) = date_window(days, timezone) else {
            return Err(SchedulingError::EmptyDateWindow {
                start: days.start(),
                through: days.through(),
                timezone,
            });
        };
        let window = DateTimeSpan::from_utc(start, end, timezone)?;
        Self::new(window)
    }

    pub fn with_display_timezone(mut self, display_timezone: Tz) -> Self {
        self.display_timezone = display_timezone;
        self
    }

    pub fn with_exclusions(mut self, exclusions: ExclusionSet) -> Self {
        self.exclusions = exclusions;
        self
    }

    pub fn window(&self) -> DateTimeSpan {
        self.window
    }

    pub fn display_timezone(&self) -> Tz {
        self.display_timezone
    }

    pub fn exclusions(&self) -> &ExclusionSet {
        &self.exclusions
    }
}

/// Deterministic availability result for one [`AvailabilityQuery`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityReport {
    pub query_window: DateTimeSpan,
    pub working_windows: Vec<DateTimeSpan>,
    pub busy_intervals: Vec<BusyInterval>,
    pub available_slots: Vec<DateTimeSpan>,
}

impl AvailabilityReport {
    pub fn total_available_duration(&self) -> TimeDelta {
        self.available_slots
            .iter()
            .fold(TimeDelta::zero(), |acc, slot| acc + slot.duration())
    }

    pub fn total_available_minutes(&self) -> i64 {
        self.total_available_duration().num_minutes()
    }
}

/// Request for available slots meeting a minimum contiguous duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotRequest {
    pub query: AvailabilityQuery,
    pub min_duration_minutes: NonZeroU32,
}

impl SlotRequest {
    pub fn new(query: AvailabilityQuery, min_duration_minutes: NonZeroU32) -> Self {
        Self {
            query,
            min_duration_minutes,
        }
    }

    pub fn try_from_minutes(
        query: AvailabilityQuery,
        min_duration_minutes: u32,
    ) -> Result<Self, SchedulingError> {
        let min_duration_minutes = NonZeroU32::new(min_duration_minutes)
            .ok_or(SchedulingError::ZeroMinimumSlotDuration)?;
        Ok(Self {
            query,
            min_duration_minutes,
        })
    }
}

/// Candidate time block to verify against snapshot busy occupancy, sibling
/// candidates in the same batch, and optionally the [`WorkSchedule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateBlock {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Id>,
    pub span: DateTimeSpan,
    #[serde(default)]
    pub availability: Availability,
    #[serde(default)]
    pub source: SchedulingSource,
}

impl CandidateBlock {
    pub fn busy(id: Id, target: Option<Id>, span: DateTimeSpan, source: SchedulingSource) -> Self {
        Self {
            id,
            target,
            span,
            availability: Availability::Busy,
            source,
        }
    }

    pub fn free(id: Id, target: Option<Id>, span: DateTimeSpan, source: SchedulingSource) -> Self {
        Self {
            id,
            target,
            span,
            availability: Availability::Free,
            source,
        }
    }
}

/// Conflict between a candidate block and one existing busy source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccupancyConflict {
    pub candidate_id: Id,
    pub existing: OccupancySource,
    pub overlap: DateTimeSpan,
}

/// Conflict between two busy candidates within the same proposed batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchSelfConflict {
    pub first_candidate_id: Id,
    pub second_candidate_id: Id,
    pub overlap: DateTimeSpan,
}

/// Portions of a candidate block that fall outside the [`WorkSchedule`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutsideWorkSchedule {
    pub candidate_id: Id,
    pub uncovered_spans: Vec<DateTimeSpan>,
}

/// Controls exclusions, working-hour enforcement, and output display timezone
/// for conflict verification.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictCheckOptions {
    #[serde(default)]
    pub exclusions: ExclusionSet,
    #[serde(default)]
    pub require_within_work_schedule: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_timezone: Option<Tz>,
}

/// Structured conflict result returned by both lock-free previews and locked
/// Vault commit re-verification.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictReport {
    pub occupancy_conflicts: Vec<OccupancyConflict>,
    pub batch_conflicts: Vec<BatchSelfConflict>,
    pub outside_work_schedule: Vec<OutsideWorkSchedule>,
}

impl ConflictReport {
    pub fn is_clear(&self) -> bool {
        self.occupancy_conflicts.is_empty()
            && self.batch_conflicts.is_empty()
            && self.outside_work_schedule.is_empty()
    }

    pub fn has_conflicts(&self) -> bool {
        !self.is_clear()
    }
}

/// Expected document revision digest captured during a lock-free read
/// projection and verified again inside the Vault writer lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionExpectation {
    pub document_id: Id,
    pub expected_revision: String,
}

/// A document whose revision drifted (or disappeared) between preview and the
/// locked commit check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaleRevision {
    pub document_id: Id,
    pub expected_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<String>,
}

/// Combined revision and conflict verification result for locked commits.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitVerification {
    pub stale_revisions: Vec<StaleRevision>,
    pub conflicts: ConflictReport,
}

impl CommitVerification {
    pub fn is_approved(&self) -> bool {
        self.stale_revisions.is_empty() && self.conflicts.is_clear()
    }
}

/// Pure, IO-free snapshot of all scheduling inputs for one validated Vault
/// state. Reusable across CLI/TUI/MCP read projections and locked Vault writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSnapshot {
    pub work_schedule: WorkSchedule,
    #[serde(default)]
    pub calendar_events: Vec<ScheduledCalendarEvent>,
    #[serde(default)]
    pub standalone_blocks: Vec<StandaloneTimeBlock>,
    #[serde(default)]
    pub embedded_blocks: Vec<EmbeddedTimeBlockInput>,
    #[serde(default)]
    pub planned_times: Vec<PlannedTimeInput>,
    #[serde(default)]
    pub non_busy_markers: Vec<NonBusyTemporalMarker>,
}

impl ScheduleSnapshot {
    pub fn new(work_schedule: WorkSchedule) -> Self {
        Self {
            work_schedule,
            calendar_events: Vec::new(),
            standalone_blocks: Vec::new(),
            embedded_blocks: Vec::new(),
            planned_times: Vec::new(),
            non_busy_markers: Vec::new(),
        }
    }

    pub fn with_calendar_event(mut self, event: ScheduledCalendarEvent) -> Self {
        self.calendar_events.push(event);
        self
    }

    pub fn with_standalone_block(mut self, block: StandaloneTimeBlock) -> Self {
        self.standalone_blocks.push(block);
        self
    }

    pub fn with_embedded_block(
        mut self,
        owner_id: Id,
        index: usize,
        block: EmbeddedTimeBlock,
    ) -> Self {
        self.embedded_blocks.push(EmbeddedTimeBlockInput {
            owner_id,
            index,
            block,
        });
        self
    }

    pub fn with_planned_time(mut self, work_item_id: Id, span: DateTimeSpan) -> Self {
        self.planned_times
            .push(PlannedTimeInput { work_item_id, span });
        self
    }

    pub fn with_non_busy_marker(mut self, marker: NonBusyTemporalMarker) -> Self {
        self.non_busy_markers.push(marker);
        self
    }

    pub fn non_busy_markers(&self) -> &[NonBusyTemporalMarker] {
        &self.non_busy_markers
    }

    pub fn validate(&self) -> Result<(), SchedulingError> {
        let mut event_ids = BTreeSet::new();
        for event in &self.calendar_events {
            if !event_ids.insert(event.id) {
                return Err(SchedulingError::DuplicateCalendarEventId(event.id));
            }
            event.validate()?;
        }

        let mut block_ids = BTreeSet::new();
        for block in &self.standalone_blocks {
            if !block_ids.insert(block.id()) {
                return Err(SchedulingError::DuplicateTimeBlockId(block.id()));
            }
        }
        Ok(())
    }

    /// Computes normalized working windows, merged busy intervals with sources,
    /// and sorted available slots for `query`.
    pub fn availability(
        &self,
        query: &AvailabilityQuery,
    ) -> Result<AvailabilityReport, SchedulingError> {
        self.validate()?;
        let window = query.window();
        check_span_limit(window)?;
        let display_zone = query.display_timezone();

        let working_utc = self
            .work_schedule
            .working_utc_intervals(window.start_utc(), window.end_utc())?;
        let raw_busy = self.collect_busy_occupancies(window, query.exclusions())?;
        let merged_busy_utc = merge_busy_occupancies(raw_busy);
        let busy_utc_spans: Vec<_> = merged_busy_utc
            .iter()
            .map(|(start, end, _)| (*start, *end))
            .collect();
        let available_utc = subtract_utc_intervals(&working_utc, &busy_utc_spans);

        let query_window =
            DateTimeSpan::from_utc(window.start_utc(), window.end_utc(), display_zone)?;
        let working_windows = working_utc
            .into_iter()
            .map(|(s, e)| Ok(DateTimeSpan::from_utc(s, e, display_zone)?))
            .collect::<Result<Vec<_>, SchedulingError>>()?;
        let busy_intervals = merged_busy_utc
            .into_iter()
            .map(|(s, e, sources)| {
                Ok(BusyInterval {
                    span: DateTimeSpan::from_utc(s, e, display_zone)?,
                    sources,
                })
            })
            .collect::<Result<Vec<_>, SchedulingError>>()?;
        let available_slots = available_utc
            .into_iter()
            .map(|(s, e)| Ok(DateTimeSpan::from_utc(s, e, display_zone)?))
            .collect::<Result<Vec<_>, SchedulingError>>()?;

        Ok(AvailabilityReport {
            query_window,
            working_windows,
            busy_intervals,
            available_slots,
        })
    }

    /// Returns available slots at least `request.min_duration_minutes` long,
    /// sorted by start instant.
    pub fn find_slots(&self, request: &SlotRequest) -> Result<Vec<DateTimeSpan>, SchedulingError> {
        let min_duration = TimeDelta::minutes(i64::from(request.min_duration_minutes.get()));
        let report = self.availability(&request.query)?;
        Ok(report
            .available_slots
            .into_iter()
            .filter(|slot| slot.duration() >= min_duration)
            .collect())
    }

    /// Checks one candidate block against the snapshot.
    pub fn check_candidate_conflicts(
        &self,
        candidate: CandidateBlock,
        options: &ConflictCheckOptions,
    ) -> Result<ConflictReport, SchedulingError> {
        self.check_batch_conflicts(&[candidate], options)
    }

    /// Checks a batch of candidate blocks against existing busy occupancy,
    /// pairwise intra-batch overlap, and optional [`WorkSchedule`] coverage.
    pub fn check_batch_conflicts(
        &self,
        candidates: &[CandidateBlock],
        options: &ConflictCheckOptions,
    ) -> Result<ConflictReport, SchedulingError> {
        self.validate()?;

        let mut seen_ids = BTreeSet::new();
        for candidate in candidates {
            if !seen_ids.insert(candidate.id) {
                return Err(SchedulingError::DuplicateCandidateId(candidate.id));
            }
            check_span_limit(candidate.span)?;
        }

        let mut report = ConflictReport::default();

        for candidate in candidates {
            if candidate.availability != Availability::Busy {
                continue;
            }
            let zone = options
                .display_timezone
                .unwrap_or_else(|| candidate.span.timezone());
            let occupancies = self.collect_busy_occupancies(candidate.span, &options.exclusions)?;
            for occ in occupancies {
                let overlap_start = candidate.span.start_utc().max(occ.start);
                let overlap_end = candidate.span.end_utc().min(occ.end);
                if overlap_start < overlap_end {
                    report.occupancy_conflicts.push(OccupancyConflict {
                        candidate_id: candidate.id,
                        existing: occ.source,
                        overlap: DateTimeSpan::from_utc(overlap_start, overlap_end, zone)?,
                    });
                }
            }

            if options.require_within_work_schedule {
                let working = self
                    .work_schedule
                    .working_utc_intervals(candidate.span.start_utc(), candidate.span.end_utc())?;
                let uncovered = subtract_utc_intervals(
                    &[(candidate.span.start_utc(), candidate.span.end_utc())],
                    &working,
                );
                if !uncovered.is_empty() {
                    let uncovered_spans = uncovered
                        .into_iter()
                        .map(|(s, e)| Ok(DateTimeSpan::from_utc(s, e, zone)?))
                        .collect::<Result<Vec<_>, SchedulingError>>()?;
                    report.outside_work_schedule.push(OutsideWorkSchedule {
                        candidate_id: candidate.id,
                        uncovered_spans,
                    });
                }
            }
        }

        for (i, first) in candidates.iter().enumerate() {
            if first.availability != Availability::Busy {
                continue;
            }
            for second in &candidates[i + 1..] {
                if second.availability != Availability::Busy {
                    continue;
                }
                let zone = options
                    .display_timezone
                    .unwrap_or_else(|| first.span.timezone());
                if let Some(overlap) = first.span.intersection(second.span, zone) {
                    report.batch_conflicts.push(BatchSelfConflict {
                        first_candidate_id: first.id,
                        second_candidate_id: second.id,
                        overlap,
                    });
                }
            }
        }

        report.occupancy_conflicts.sort_by_key(|conflict| {
            (
                conflict.candidate_id,
                conflict.overlap.start_utc(),
                conflict.overlap.end_utc(),
                conflict.existing,
            )
        });
        report.batch_conflicts.sort_by_key(|conflict| {
            (
                conflict.first_candidate_id,
                conflict.second_candidate_id,
                conflict.overlap.start_utc(),
                conflict.overlap.end_utc(),
            )
        });
        report
            .outside_work_schedule
            .sort_by_key(|entry| entry.candidate_id);

        Ok(report)
    }

    /// Pure verification entrypoint intended for callers holding the Vault
    /// writer lock: validates every expected document revision digest against
    /// the freshly loaded snapshot and re-runs full batch conflict detection.
    pub fn verify_commit_under_lock(
        &self,
        expectations: &[RevisionExpectation],
        current_revisions: &BTreeMap<Id, String>,
        candidates: &[CandidateBlock],
        options: &ConflictCheckOptions,
    ) -> Result<CommitVerification, SchedulingError> {
        let mut expected_map: BTreeMap<Id, &str> = BTreeMap::new();
        for expectation in expectations {
            if let Some(previous) = expected_map.insert(
                expectation.document_id,
                expectation.expected_revision.as_str(),
            ) && previous != expectation.expected_revision
            {
                return Err(SchedulingError::ConflictingRevisionExpectation {
                    document_id: expectation.document_id,
                });
            }
        }

        let mut stale_revisions = Vec::new();
        for (document_id, expected) in expected_map {
            let current = current_revisions.get(&document_id);
            if current.map(String::as_str) != Some(expected) {
                stale_revisions.push(StaleRevision {
                    document_id,
                    expected_revision: expected.to_owned(),
                    current_revision: current.cloned(),
                });
            }
        }

        let conflicts = self.check_batch_conflicts(candidates, options)?;
        Ok(CommitVerification {
            stale_revisions,
            conflicts,
        })
    }

    fn collect_busy_occupancies(
        &self,
        window: DateTimeSpan,
        exclusions: &ExclusionSet,
    ) -> Result<Vec<RawBusyOccupancy>, SchedulingError> {
        let window_start = window.start_utc();
        let window_end = window.end_utc();
        let schedule_zone = self.work_schedule.timezone();
        let mut busy = Vec::new();

        for event in &self.calendar_events {
            if exclusions.event_ids.contains(&event.id) {
                continue;
            }
            match (event.when, event.recurrence) {
                (Span::DateTimeSpan(span), None) => {
                    if event.availability == Availability::Busy {
                        push_clipped(
                            &mut busy,
                            span.start_utc(),
                            span.end_utc(),
                            window_start,
                            window_end,
                            OccupancySource::CalendarEvent {
                                event_id: event.id,
                                occurrence: None,
                            },
                        );
                    }
                }
                (Span::DateTimeSpan(template), Some(rule)) => {
                    for occ in event.expand_timed_in_window(template, rule, window)? {
                        if occ.availability != Availability::Busy
                            || exclusions.occurrence_keys.contains(&occ.key)
                        {
                            continue;
                        }
                        push_clipped(
                            &mut busy,
                            occ.span.start_utc(),
                            occ.span.end_utc(),
                            window_start,
                            window_end,
                            OccupancySource::CalendarEvent {
                                event_id: event.id,
                                occurrence: Some(occ.key),
                            },
                        );
                    }
                }
                (Span::DateSpan(days), None) => {
                    if event.availability == Availability::Busy
                        && let Some((start, end)) = date_window(days, schedule_zone)
                    {
                        push_clipped(
                            &mut busy,
                            start,
                            end,
                            window_start,
                            window_end,
                            OccupancySource::CalendarEvent {
                                event_id: event.id,
                                occurrence: None,
                            },
                        );
                    }
                }
                (Span::DateSpan(template), Some(rule)) => {
                    if event.availability != Availability::Busy {
                        continue;
                    }
                    let query_dates = query_date_span_in_zone(window, schedule_zone)?;
                    for span in rule.overlapping_spans(template, query_dates)? {
                        let key = OccurrenceKey::new(event.id, span.start(), None);
                        if exclusions.occurrence_keys.contains(&key) {
                            continue;
                        }
                        if let Some((start, end)) = date_window(span, schedule_zone) {
                            push_clipped(
                                &mut busy,
                                start,
                                end,
                                window_start,
                                window_end,
                                OccupancySource::CalendarEvent {
                                    event_id: event.id,
                                    occurrence: Some(key),
                                },
                            );
                        }
                    }
                }
            }
        }

        for block in &self.standalone_blocks {
            if !block.is_active() || exclusions.block_ids.contains(&block.id()) {
                continue;
            }
            for expanded in block.expand_in_window(window)? {
                if expanded.availability != Availability::Busy {
                    continue;
                }
                if expanded
                    .identity
                    .occurrence_key()
                    .is_some_and(|key| exclusions.occurrence_keys.contains(&key))
                {
                    continue;
                }
                push_clipped(
                    &mut busy,
                    expanded.span.start_utc(),
                    expanded.span.end_utc(),
                    window_start,
                    window_end,
                    OccupancySource::StandaloneTimeBlock {
                        identity: expanded.identity,
                        target: expanded.target,
                        source: expanded.source,
                    },
                );
            }
        }

        for embedded in &self.embedded_blocks {
            if embedded.block.availability != Availability::Busy {
                continue;
            }
            push_clipped(
                &mut busy,
                embedded.block.when.start_utc(),
                embedded.block.when.end_utc(),
                window_start,
                window_end,
                OccupancySource::LegacyEmbeddedTimeBlock {
                    owner_id: embedded.owner_id,
                    index: embedded.index,
                },
            );
        }

        for planned in &self.planned_times {
            if exclusions
                .planned_time_work_items
                .contains(&planned.work_item_id)
            {
                continue;
            }
            push_clipped(
                &mut busy,
                planned.span.start_utc(),
                planned.span.end_utc(),
                window_start,
                window_end,
                OccupancySource::WorkItemPlannedTime {
                    work_item_id: planned.work_item_id,
                },
            );
        }

        busy.sort_by_key(|occ| (occ.start, occ.end, occ.source));
        Ok(busy)
    }
}

impl SchedulingService for ScheduleSnapshot {
    fn availability(
        &self,
        query: &AvailabilityQuery,
    ) -> Result<AvailabilityReport, SchedulingError> {
        ScheduleSnapshot::availability(self, query)
    }

    fn find_slots(&self, request: &SlotRequest) -> Result<Vec<DateTimeSpan>, SchedulingError> {
        ScheduleSnapshot::find_slots(self, request)
    }

    fn check_conflicts(
        &self,
        candidates: &[CandidateBlock],
        options: &ConflictCheckOptions,
    ) -> Result<ConflictReport, SchedulingError> {
        ScheduleSnapshot::check_batch_conflicts(self, candidates, options)
    }
}

#[derive(Debug, Clone, Copy)]
struct RawBusyOccupancy {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    source: OccupancySource,
}

fn push_clipped(
    target: &mut Vec<RawBusyOccupancy>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    source: OccupancySource,
) {
    let clipped_start = start.max(window_start);
    let clipped_end = end.min(window_end);
    if clipped_start < clipped_end {
        target.push(RawBusyOccupancy {
            start: clipped_start,
            end: clipped_end,
            source,
        });
    }
}

type MergedBusyUtc = (DateTime<Utc>, DateTime<Utc>, Vec<OccupancySource>);

fn merge_busy_occupancies(mut raw: Vec<RawBusyOccupancy>) -> Vec<MergedBusyUtc> {
    raw.sort_by_key(|occ| (occ.start, occ.end, occ.source));
    let mut merged: Vec<MergedBusyUtc> = Vec::new();
    for occ in raw {
        if let Some((_, last_end, sources)) = merged.last_mut()
            && occ.start <= *last_end
        {
            if occ.end > *last_end {
                *last_end = occ.end;
            }
            if !sources.contains(&occ.source) {
                sources.push(occ.source);
                sources.sort_unstable();
            }
        } else {
            merged.push((occ.start, occ.end, vec![occ.source]));
        }
    }
    merged
}

/// Computes `minuends \ subtrahends` on sorted, disjoint half-open UTC intervals.
fn subtract_utc_intervals(
    minuends: &[UtcInterval],
    subtrahends: &[UtcInterval],
) -> Vec<UtcInterval> {
    let busy = coalesce_utc_intervals(subtrahends.to_vec());
    let mut result = Vec::new();
    for &(w_start, w_end) in minuends {
        let mut cursor = w_start;
        for &(b_start, b_end) in &busy {
            if b_end <= cursor {
                continue;
            }
            if b_start >= w_end {
                break;
            }
            if b_start > cursor {
                result.push((cursor, b_start.min(w_end)));
            }
            cursor = cursor.max(b_end);
            if cursor >= w_end {
                break;
            }
        }
        if cursor < w_end {
            result.push((cursor, w_end));
        }
    }
    result
}

fn check_span_limit(span: DateTimeSpan) -> Result<(), SchedulingError> {
    if span.duration() > TimeDelta::days(MAX_QUERY_DAYS) {
        return Err(SchedulingError::QueryWindowTooLarge {
            max_days: MAX_QUERY_DAYS,
        });
    }
    Ok(())
}

fn query_date_span_in_zone(window: DateTimeSpan, zone: Tz) -> Result<DateSpan, SchedulingError> {
    let start_date = window.start_utc().with_timezone(&zone).date_naive();
    let end_date = window
        .end_utc()
        .checked_sub_signed(TimeDelta::nanoseconds(1))
        .unwrap_or(window.start_utc())
        .with_timezone(&zone)
        .date_naive();
    let clamped_start = start_date
        .checked_sub_days(Days::new(1))
        .unwrap_or(NaiveDate::MIN);
    let clamped_end = end_date
        .checked_add_days(Days::new(1))
        .unwrap_or(NaiveDate::MAX);
    // Keep within CalendarRecurrence's 366-day window check when the UTC span
    // itself is near 366 days.
    let through = if (clamped_end - clamped_start).num_days() > MAX_QUERY_DAYS {
        end_date.max(start_date)
    } else {
        clamped_end
    };
    let start = if (through - clamped_start).num_days() > MAX_QUERY_DAYS {
        start_date
    } else {
        clamped_start
    };
    Ok(DateSpan::new(start, through.max(start))?)
}
