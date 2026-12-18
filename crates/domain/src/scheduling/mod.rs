//! Pure Phase 4 scheduling domain primitives: working schedules, standalone
//! time blocks, recurring occurrence exceptions, shared availability, conflict
//! detection, and lock-time commit verification.
//!
//! All calculations in this module are decoupled from UI, filesystem/SQLite IO,
//! and the host machine's local timezone. Callers pass explicit [`chrono_tz::Tz`]
//! values and immutable snapshots so read projections (CLI/TUI/MCP/daemon) and
//! locked Vault re-verification share identical semantics.
//!
//! # Integration seams for Vault, Application, and CLI/TUI
//!
//! 1. **Read projection (lock-free)**: Load a validated Vault snapshot (or a
//!    cached read snapshot in daemon/TUI), project its [`WorkSchedule`],
//!    [`ScheduledCalendarEvent`]s, [`StandaloneTimeBlock`]s, legacy embedded
//!    [`crate::TimeBlock`]s, native [`crate::WorkItem`] `planned_time` spans,
//!    and non-busy temporal markers into a [`ScheduleSnapshot`], and record
//!    observed document revision digests as [`RevisionExpectation`]s. Query
//!    [`ScheduleSnapshot::availability`], [`ScheduleSnapshot::find_slots`], and
//!    [`ScheduleSnapshot::check_batch_conflicts`] without mutating disk bytes.
//! 2. **Revision binding**: Bind reviewed previews or proposals to concrete
//!    candidate [`CandidateBlock`] UUIDs, spans, targets, sources, exclusions,
//!    and the observed [`RevisionExpectation`] set.
//! 3. **Locked re-verification (inside Vault writer lock)**: Acquire the
//!    canonical Vault write lock, load a fresh validated snapshot from disk
//!    (never reusing an unlocked watcher cache), build a fresh
//!    [`ScheduleSnapshot`] and current revision digest map, and invoke
//!    [`ScheduleSnapshot::verify_commit_under_lock`]. Publish changes only when
//!    [`CommitVerification::is_approved`] returns `true`; otherwise abort with
//!    zero bytes written and surface the structured stale revisions and
//!    conflicts.

mod availability;
mod time_block;
mod work_schedule;

use chrono::NaiveDate;
use thiserror::Error;

use crate::{
    Id,
    recurrence::{FoldPolicy, RecurrenceError},
    time::{DateTimeSpan, TimeError},
};

pub use availability::{
    AvailabilityQuery, AvailabilityReport, BatchSelfConflict, BusyInterval, CandidateBlock,
    CommitVerification, ConflictCheckOptions, ConflictReport, EmbeddedTimeBlockInput, ExclusionSet,
    NonBusyTemporalMarker, OccupancyConflict, OccupancySource, OutsideWorkSchedule,
    PlannedTimeInput, RevisionExpectation, ScheduleSnapshot, SlotRequest, StaleRevision,
};
pub use time_block::{
    ExceptionApplication, ExpandedTimeBlock, OccurrenceKey, OccurrenceSlot, RecurrenceException,
    RecurrenceExceptionAction, ScheduledCalendarEvent, SchedulingSource, StandaloneTimeBlock,
    StandaloneTimeBlock as TimeBlock, TimeBlockIdentity, TimeBlockStatus,
};
pub use work_schedule::{LocalDayTime, Weekday, WorkSchedule, WorkWindow};

/// Maximum query span supported by availability and scheduling calculations.
pub const MAX_QUERY_DAYS: i64 = 366;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SchedulingError {
    #[error(transparent)]
    Time(#[from] TimeError),
    #[error(transparent)]
    Recurrence(#[from] RecurrenceError),
    #[error("invalid local time-of-day '{value}': expected HH:MM, HH:MM:SS, or 24:00")]
    InvalidLocalTime { value: String },
    #[error("work window must start before it ends ({start}..{end})")]
    InvalidWorkWindowOrder {
        start: LocalDayTime,
        end: LocalDayTime,
    },
    #[error(
        "work windows overlap on {context}: {first_start}..{first_end} and {second_start}..{second_end}"
    )]
    OverlappingWorkWindows {
        context: String,
        first_start: LocalDayTime,
        first_end: LocalDayTime,
        second_start: LocalDayTime,
        second_end: LocalDayTime,
    },
    #[error("query window exceeds the {max_days}-day limit")]
    QueryWindowTooLarge { max_days: i64 },
    #[error("date window {start}..={through} resolves to an empty UTC interval in {timezone}")]
    EmptyDateWindow {
        start: NaiveDate,
        through: NaiveDate,
        timezone: chrono_tz::Tz,
    },
    #[error("minimum slot duration must be greater than zero minutes")]
    ZeroMinimumSlotDuration,
    #[error("invalid occurrence key '{value}'")]
    InvalidOccurrenceKey { value: String },
    #[error("time block {block_id} defines recurrence exceptions without a recurrence rule")]
    ExceptionsWithoutRecurrence { block_id: Id },
    #[error("calendar event {event_id} defines recurrence exceptions without a recurrence rule")]
    EventExceptionsWithoutRecurrence { event_id: Id },
    #[error(
        "calendar event {event_id} cannot use timed recurrence exceptions on an all-day date span"
    )]
    AllDayEventTimedExceptions { event_id: Id },
    #[error(
        "recurrence exception for {series_id} targets {original_date}, which does not match the recurrence rule"
    )]
    InvalidExceptionDate {
        series_id: Id,
        original_date: NaiveDate,
    },
    #[error(
        "recurrence exception for {series_id} targets {original_date}, which is skipped by the DST gap policy"
    )]
    SkippedGapExceptionDate {
        series_id: Id,
        original_date: NaiveDate,
    },
    #[error(
        "recurrence exception for {series_id} on {original_date} requires DST fold {expected:?}"
    )]
    MissingExceptionFold {
        series_id: Id,
        original_date: NaiveDate,
        expected: FoldPolicy,
    },
    #[error(
        "recurrence exception for {series_id} on {original_date} specifies fold {fold:?} for an unambiguous local time"
    )]
    UnexpectedExceptionFold {
        series_id: Id,
        original_date: NaiveDate,
        fold: FoldPolicy,
    },
    #[error(
        "recurrence exception for {series_id} on {original_date} specifies fold {actual:?}, but the series resolves to {expected:?}"
    )]
    ExceptionFoldMismatch {
        series_id: Id,
        original_date: NaiveDate,
        expected: FoldPolicy,
        actual: FoldPolicy,
    },
    #[error("duplicate recurrence exception for {series_id} on {original_date} (fold {fold:?})")]
    DuplicateExceptionKey {
        series_id: Id,
        original_date: NaiveDate,
        fold: Option<FoldPolicy>,
    },
    #[error("cannot modify cancelled time block {block_id}")]
    BlockCancelled { block_id: Id },
    #[error(
        "cannot directly reschedule recurring time block {block_id}; apply a recurrence exception or update the series"
    )]
    CannotRescheduleRecurringDirectly { block_id: Id },
    #[error("duplicate standalone time block {0} in schedule snapshot")]
    DuplicateTimeBlockId(Id),
    #[error("duplicate calendar event {0} in schedule snapshot")]
    DuplicateCalendarEventId(Id),
    #[error("duplicate candidate block {0} in conflict check batch")]
    DuplicateCandidateId(Id),
    #[error("a reviewed recurring TimeBlock must have a finite through date")]
    UnboundedReviewedSeries,
    #[error("conflicting revision expectations for document {document_id}")]
    ConflictingRevisionExpectation { document_id: Id },
}

/// Shared pure scheduling queries over a validated snapshot (Roadmap §7.2).
pub trait SchedulingService {
    fn availability(
        &self,
        query: &AvailabilityQuery,
    ) -> Result<AvailabilityReport, SchedulingError>;

    fn find_slots(&self, request: &SlotRequest) -> Result<Vec<DateTimeSpan>, SchedulingError>;

    fn check_conflicts(
        &self,
        candidates: &[CandidateBlock],
        options: &ConflictCheckOptions,
    ) -> Result<ConflictReport, SchedulingError>;
}
