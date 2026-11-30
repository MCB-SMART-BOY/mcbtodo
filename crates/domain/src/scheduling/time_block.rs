use std::{collections::BTreeMap, fmt, str::FromStr};

use chrono::{
    DateTime, Days, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeDelta, TimeZone,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{
    Availability, CalendarEvent, Id,
    recurrence::{
        CalendarRecurrence, FoldPolicy, RecurrenceError, check_occurrence_limit, resolve_local,
        template_local_start,
    },
    time::{DateTimeSpan, Span, day_start, parse_date},
};

use super::{MAX_QUERY_DAYS, SchedulingError};

/// Provenance of a standalone [`StandaloneTimeBlock`].
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SchedulingSource {
    #[default]
    Manual,
    Scheduler,
    Agent,
    Workflow,
}

/// Lifecycle state of a standalone [`StandaloneTimeBlock`].
/// Cancelled blocks remain readable for audit/history but do not appear in
/// active calendar projections or busy occupancy.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TimeBlockStatus {
    #[default]
    Active,
    Cancelled,
}

/// Stable occurrence identity for a recurring series:
/// `(series UUID, original local date, optional DST fold when ambiguous)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceKey {
    pub series_id: Id,
    pub original_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold: Option<FoldPolicy>,
}

impl OccurrenceKey {
    pub fn new(series_id: Id, original_date: NaiveDate, fold: Option<FoldPolicy>) -> Self {
        Self {
            series_id,
            original_date,
            fold,
        }
    }

    pub fn slot(self) -> OccurrenceSlot {
        OccurrenceSlot {
            original_date: self.original_date,
            fold: self.fold,
        }
    }
}

impl fmt::Display for OccurrenceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.series_id, self.original_date)?;
        if let Some(fold) = self.fold {
            let label = match fold {
                FoldPolicy::Earlier => "earlier",
                FoldPolicy::Later => "later",
            };
            write!(f, "@{label}")?;
        }
        Ok(())
    }
}

impl FromStr for OccurrenceKey {
    type Err = SchedulingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid = || SchedulingError::InvalidOccurrenceKey {
            value: value.to_owned(),
        };
        let (series_raw, rest) = value.split_once('/').ok_or_else(invalid)?;
        let series_id = Id::parse_str(series_raw).map_err(|_| invalid())?;
        let (date_raw, fold) = match rest.split_once('@') {
            Some((date_part, "earlier")) => (date_part, Some(FoldPolicy::Earlier)),
            Some((date_part, "later")) => (date_part, Some(FoldPolicy::Later)),
            Some(_) => return Err(invalid()),
            None => (rest, None),
        };
        let original_date = parse_date(date_raw).map_err(|_| invalid())?;
        Ok(Self {
            series_id,
            original_date,
            fold,
        })
    }
}

/// Series-local selector identifying one original occurrence within a recurring
/// block or event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceSlot {
    pub original_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold: Option<FoldPolicy>,
}

impl OccurrenceSlot {
    pub fn new(original_date: NaiveDate, fold: Option<FoldPolicy>) -> Self {
        Self {
            original_date,
            fold,
        }
    }

    pub fn key(self, series_id: Id) -> OccurrenceKey {
        OccurrenceKey {
            series_id,
            original_date: self.original_date,
            fold: self.fold,
        }
    }
}

/// Stable identity for an expanded time block row in calendar/UI/conflict views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TimeBlockIdentity {
    Single { block_id: Id },
    Recurring { occurrence: OccurrenceKey },
}

impl TimeBlockIdentity {
    pub fn block_id(self) -> Id {
        match self {
            Self::Single { block_id } => block_id,
            Self::Recurring { occurrence } => occurrence.series_id,
        }
    }

    pub fn occurrence_key(self) -> Option<OccurrenceKey> {
        match self {
            Self::Single { .. } => None,
            Self::Recurring { occurrence } => Some(occurrence),
        }
    }
}

/// Skip or replacement semantics for a single occurrence of a recurring series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecurrenceExceptionAction {
    Skip,
    Replace {
        span: DateTimeSpan,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        availability: Option<Availability>,
    },
}

/// One exception targeting an original occurrence slot in a recurring series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecurrenceException {
    pub original_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold: Option<FoldPolicy>,
    pub action: RecurrenceExceptionAction,
}

impl RecurrenceException {
    pub fn skip(original_date: NaiveDate, fold: Option<FoldPolicy>) -> Self {
        Self {
            original_date,
            fold,
            action: RecurrenceExceptionAction::Skip,
        }
    }

    pub fn replace(
        original_date: NaiveDate,
        fold: Option<FoldPolicy>,
        span: DateTimeSpan,
        availability: Option<Availability>,
    ) -> Self {
        Self {
            original_date,
            fold,
            action: RecurrenceExceptionAction::Replace { span, availability },
        }
    }

    pub fn slot(&self) -> OccurrenceSlot {
        OccurrenceSlot {
            original_date: self.original_date,
            fold: self.fold,
        }
    }
}

/// Outcome of applying an exception to a recurring series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionApplication {
    Added,
    Updated,
    Unchanged,
}

/// Independent TimeBlock entity with stable identity, optional WorkItem target,
/// half-open timed span, Busy/Free availability, scheduling source, lifecycle
/// status, and optional recurrence with skip/replace exceptions (Roadmap §7.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "StandaloneTimeBlockFields",
    into = "StandaloneTimeBlockFields"
)]
pub struct StandaloneTimeBlock {
    id: Id,
    target: Option<Id>,
    span: DateTimeSpan,
    availability: Availability,
    source: SchedulingSource,
    status: TimeBlockStatus,
    recurrence: Option<CalendarRecurrence>,
    exceptions: Vec<RecurrenceException>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StandaloneTimeBlockFields {
    id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<Id>,
    span: DateTimeSpan,
    #[serde(default)]
    availability: Availability,
    #[serde(default)]
    source: SchedulingSource,
    #[serde(default)]
    status: TimeBlockStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recurrence: Option<CalendarRecurrence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exceptions: Vec<RecurrenceException>,
}

impl TryFrom<StandaloneTimeBlockFields> for StandaloneTimeBlock {
    type Error = SchedulingError;

    fn try_from(fields: StandaloneTimeBlockFields) -> Result<Self, Self::Error> {
        let mut block = Self {
            id: fields.id,
            target: fields.target,
            span: fields.span,
            availability: fields.availability,
            source: fields.source,
            status: fields.status,
            recurrence: fields.recurrence,
            exceptions: fields.exceptions,
        };
        block.validate_and_normalize()?;
        Ok(block)
    }
}

impl From<StandaloneTimeBlock> for StandaloneTimeBlockFields {
    fn from(block: StandaloneTimeBlock) -> Self {
        Self {
            id: block.id,
            target: block.target,
            span: block.span,
            availability: block.availability,
            source: block.source,
            status: block.status,
            recurrence: block.recurrence,
            exceptions: block.exceptions,
        }
    }
}

/// One materialized instance of a [`StandaloneTimeBlock`] intersecting a query
/// window. Replacements keep their original [`OccurrenceKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpandedTimeBlock {
    pub identity: TimeBlockIdentity,
    pub block_id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Id>,
    pub span: DateTimeSpan,
    pub availability: Availability,
    pub source: SchedulingSource,
    pub is_replacement: bool,
}

impl StandaloneTimeBlock {
    pub fn new(
        id: Id,
        target: Option<Id>,
        span: DateTimeSpan,
        availability: Availability,
        source: SchedulingSource,
    ) -> Self {
        Self {
            id,
            target,
            span,
            availability,
            source,
            status: TimeBlockStatus::Active,
            recurrence: None,
            exceptions: Vec::new(),
        }
    }

    pub fn new_recurring(
        id: Id,
        target: Option<Id>,
        span: DateTimeSpan,
        availability: Availability,
        source: SchedulingSource,
        recurrence: CalendarRecurrence,
        exceptions: Vec<RecurrenceException>,
    ) -> Result<Self, SchedulingError> {
        let mut block = Self {
            id,
            target,
            span,
            availability,
            source,
            status: TimeBlockStatus::Active,
            recurrence: Some(recurrence),
            exceptions,
        };
        block.validate_and_normalize()?;
        Ok(block)
    }

    pub fn id(&self) -> Id {
        self.id
    }

    pub fn target(&self) -> Option<Id> {
        self.target
    }

    pub fn span(&self) -> DateTimeSpan {
        self.span
    }

    pub fn availability(&self) -> Availability {
        self.availability
    }

    pub fn source(&self) -> SchedulingSource {
        self.source
    }

    pub fn status(&self) -> TimeBlockStatus {
        self.status
    }

    pub fn is_active(&self) -> bool {
        self.status == TimeBlockStatus::Active
    }

    pub fn recurrence(&self) -> Option<CalendarRecurrence> {
        self.recurrence
    }

    pub fn exceptions(&self) -> &[RecurrenceException] {
        &self.exceptions
    }

    /// Moves a single (non-recurring) active time block to `new_span`,
    /// preserving its stable UUID, target, availability, and source.
    pub fn reschedule(&mut self, new_span: DateTimeSpan) -> Result<(), SchedulingError> {
        self.ensure_active()?;
        if self.recurrence.is_some() {
            return Err(SchedulingError::CannotRescheduleRecurringDirectly { block_id: self.id });
        }
        self.span = new_span;
        Ok(())
    }

    /// Cancels this time block. Cancelled blocks are omitted from active
    /// calendar views and busy sets while keeping their identity for audit.
    pub fn cancel(&mut self) -> bool {
        if self.status == TimeBlockStatus::Cancelled {
            return false;
        }
        self.status = TimeBlockStatus::Cancelled;
        true
    }

    pub fn set_availability(&mut self, availability: Availability) -> Result<(), SchedulingError> {
        self.ensure_active()?;
        self.availability = availability;
        Ok(())
    }

    /// Applies a skip or replace exception to one occurrence of a recurring
    /// block. Re-submitting the identical exception for the same occurrence key
    /// is idempotent and returns [`ExceptionApplication::Unchanged`].
    pub fn apply_exception(
        &mut self,
        exception: RecurrenceException,
    ) -> Result<ExceptionApplication, SchedulingError> {
        self.ensure_active()?;
        let rule = self
            .recurrence
            .ok_or(SchedulingError::ExceptionsWithoutRecurrence { block_id: self.id })?;
        validate_timed_exception(self.id, self.span, rule, exception)?;
        let slot = exception.slot();
        if let Some(existing) = self.exceptions.iter_mut().find(|item| item.slot() == slot) {
            if *existing == exception {
                return Ok(ExceptionApplication::Unchanged);
            }
            *existing = exception;
            return Ok(ExceptionApplication::Updated);
        }
        self.exceptions.push(exception);
        self.exceptions.sort_by_key(RecurrenceException::slot);
        Ok(ExceptionApplication::Added)
    }

    pub fn remove_exception(&mut self, slot: OccurrenceSlot) -> Result<bool, SchedulingError> {
        self.ensure_active()?;
        if self.recurrence.is_none() {
            return Err(SchedulingError::ExceptionsWithoutRecurrence { block_id: self.id });
        }
        let before = self.exceptions.len();
        self.exceptions.retain(|item| item.slot() != slot);
        Ok(self.exceptions.len() != before)
    }

    /// Resolves the canonical [`OccurrenceKey`] (including the DST fold when
    /// ambiguous) for a rule-generated `original_date`.
    pub fn occurrence_key_for_date(
        &self,
        original_date: NaiveDate,
    ) -> Result<OccurrenceKey, SchedulingError> {
        let rule = self
            .recurrence
            .ok_or(SchedulingError::ExceptionsWithoutRecurrence { block_id: self.id })?;
        let fold = resolve_occurrence_fold(self.id, self.span, rule, original_date)?;
        Ok(OccurrenceKey::new(self.id, original_date, fold))
    }

    /// Expands active block occurrences intersecting `window`.
    /// Cancelled blocks yield an empty vector.
    pub fn expand_in_window(
        &self,
        window: DateTimeSpan,
    ) -> Result<Vec<ExpandedTimeBlock>, SchedulingError> {
        check_query_window(window)?;
        if !self.is_active() {
            return Ok(Vec::new());
        }
        let Some(rule) = self.recurrence else {
            return Ok(if self.span.overlaps(window) {
                vec![ExpandedTimeBlock {
                    identity: TimeBlockIdentity::Single { block_id: self.id },
                    block_id: self.id,
                    target: self.target,
                    span: self.span,
                    availability: self.availability,
                    source: self.source,
                    is_replacement: false,
                }]
            } else {
                Vec::new()
            });
        };

        let expanded = expand_timed_series(
            self.id,
            self.span,
            self.availability,
            rule,
            &self.exceptions,
            window,
        )?;
        Ok(expanded
            .into_iter()
            .map(|occ| ExpandedTimeBlock {
                identity: TimeBlockIdentity::Recurring {
                    occurrence: occ.key,
                },
                block_id: self.id,
                target: self.target,
                span: occ.span,
                availability: occ.availability,
                source: self.source,
                is_replacement: occ.is_replacement,
            })
            .collect())
    }

    /// Expands the complete set of reservations for a bounded write review.
    /// Also visits replacements moved entirely outside the original series.
    pub fn expand_for_review(&self) -> Result<Vec<ExpandedTimeBlock>, SchedulingError> {
        if !self.is_active() {
            return Ok(Vec::new());
        }
        let Some(rule) = self.recurrence else {
            return self.expand_in_window(self.span);
        };
        let through = rule
            .through()
            .ok_or(SchedulingError::UnboundedReviewedSeries)?;
        let zone = self.span.timezone();
        let start = day_start(rule.start(), zone).ok_or(RecurrenceError::OccurrenceEnd)?;
        let end = through
            .succ_opt()
            .and_then(|day| day_start(day, zone))
            .and_then(|end| end.checked_add_signed(self.span.duration()))
            .ok_or(RecurrenceError::OccurrenceEnd)?;
        let window = DateTimeSpan::from_utc(start, end, zone)?;
        let replacements = self
            .exceptions
            .iter()
            .filter_map(|exception| match exception.action {
                RecurrenceExceptionAction::Replace { span, .. } if !span.overlaps(window) => {
                    Some(span)
                }
                _ => None,
            });
        let mut occurrences = BTreeMap::new();
        for span in std::iter::once(window).chain(replacements) {
            for occurrence in self.expand_in_window(span)? {
                occurrences.insert(occurrence.identity, occurrence);
            }
        }
        Ok(occurrences.into_values().collect())
    }

    fn ensure_active(&self) -> Result<(), SchedulingError> {
        if self.status == TimeBlockStatus::Cancelled {
            return Err(SchedulingError::BlockCancelled { block_id: self.id });
        }
        Ok(())
    }

    fn validate_and_normalize(&mut self) -> Result<(), SchedulingError> {
        match self.recurrence {
            None => {
                if !self.exceptions.is_empty() {
                    return Err(SchedulingError::ExceptionsWithoutRecurrence { block_id: self.id });
                }
            }
            Some(rule) => {
                rule.validate_event(Span::DateTimeSpan(self.span))?;
                validate_and_sort_exceptions(self.id, self.span, rule, &mut self.exceptions)?;
            }
        }
        Ok(())
    }
}

/// A calendar event projected into a [`super::ScheduleSnapshot`], supporting
/// v1 [`CalendarEvent`]s as well as optional timed recurrence exceptions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledCalendarEvent {
    pub id: Id,
    pub when: Span,
    #[serde(default)]
    pub availability: Availability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<CalendarRecurrence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<RecurrenceException>,
}

impl From<&CalendarEvent> for ScheduledCalendarEvent {
    fn from(event: &CalendarEvent) -> Self {
        Self {
            id: event.id,
            when: event.when,
            availability: event.availability,
            recurrence: event.recurrence,
            exceptions: Vec::new(),
        }
    }
}

impl ScheduledCalendarEvent {
    pub fn validate(&self) -> Result<(), SchedulingError> {
        match self.recurrence {
            None => {
                if !self.exceptions.is_empty() {
                    return Err(SchedulingError::EventExceptionsWithoutRecurrence {
                        event_id: self.id,
                    });
                }
            }
            Some(rule) => {
                rule.validate_event(self.when)?;
                match self.when {
                    Span::DateTimeSpan(span) => {
                        let mut copy = self.exceptions.clone();
                        validate_and_sort_exceptions(self.id, span, rule, &mut copy)?;
                    }
                    Span::DateSpan(_) => {
                        if !self.exceptions.is_empty() {
                            return Err(SchedulingError::AllDayEventTimedExceptions {
                                event_id: self.id,
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn expand_timed_in_window(
        &self,
        template: DateTimeSpan,
        rule: CalendarRecurrence,
        window: DateTimeSpan,
    ) -> Result<Vec<ExpandedTimedOccurrence>, SchedulingError> {
        expand_timed_series(
            self.id,
            template,
            self.availability,
            rule,
            &self.exceptions,
            window,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExpandedTimedOccurrence {
    pub key: OccurrenceKey,
    pub span: DateTimeSpan,
    pub availability: Availability,
    pub is_replacement: bool,
}

fn check_query_window(window: DateTimeSpan) -> Result<(), SchedulingError> {
    if window.duration() > TimeDelta::days(MAX_QUERY_DAYS) {
        return Err(SchedulingError::QueryWindowTooLarge {
            max_days: MAX_QUERY_DAYS,
        });
    }
    Ok(())
}

fn validate_and_sort_exceptions(
    series_id: Id,
    template: DateTimeSpan,
    rule: CalendarRecurrence,
    exceptions: &mut [RecurrenceException],
) -> Result<(), SchedulingError> {
    for &exception in exceptions.iter() {
        validate_timed_exception(series_id, template, rule, exception)?;
    }
    exceptions.sort_by_key(RecurrenceException::slot);
    for pair in exceptions.windows(2) {
        if pair[0].slot() == pair[1].slot() {
            return Err(SchedulingError::DuplicateExceptionKey {
                series_id,
                original_date: pair[0].original_date,
                fold: pair[0].fold,
            });
        }
    }
    Ok(())
}

fn validate_timed_exception(
    series_id: Id,
    template: DateTimeSpan,
    rule: CalendarRecurrence,
    exception: RecurrenceException,
) -> Result<(), SchedulingError> {
    let expected_fold =
        resolve_occurrence_fold(series_id, template, rule, exception.original_date)?;
    match (expected_fold, exception.fold) {
        (None, None) => Ok(()),
        (None, Some(fold)) => Err(SchedulingError::UnexpectedExceptionFold {
            series_id,
            original_date: exception.original_date,
            fold,
        }),
        (Some(expected), None) => Err(SchedulingError::MissingExceptionFold {
            series_id,
            original_date: exception.original_date,
            expected,
        }),
        (Some(expected), Some(actual)) if expected == actual => Ok(()),
        (Some(expected), Some(actual)) => Err(SchedulingError::ExceptionFoldMismatch {
            series_id,
            original_date: exception.original_date,
            expected,
            actual,
        }),
    }
}

fn resolve_occurrence_fold(
    series_id: Id,
    template: DateTimeSpan,
    rule: CalendarRecurrence,
    original_date: NaiveDate,
) -> Result<Option<FoldPolicy>, SchedulingError> {
    if !rule.matches_date(original_date) {
        return Err(SchedulingError::InvalidExceptionDate {
            series_id,
            original_date,
        });
    }
    let local_time = template_local_start(template)?.time();
    let local = original_date.and_time(local_time);
    let zone = template.timezone();
    let resolved = if original_date == rule.start() {
        template.start()
    } else if let Some(resolved) = resolve_local(local, zone, rule.dst()) {
        resolved.fixed_offset()
    } else {
        return Err(SchedulingError::SkippedGapExceptionDate {
            series_id,
            original_date,
        });
    };
    Ok(fold_for_resolved(local, resolved, zone))
}

fn fold_for_resolved(
    local: NaiveDateTime,
    resolved: DateTime<FixedOffset>,
    zone: Tz,
) -> Option<FoldPolicy> {
    match zone.from_local_datetime(&local) {
        LocalResult::Ambiguous(first, second) => {
            let earlier = first.min(second);
            if resolved.to_utc() == earlier.to_utc() {
                Some(FoldPolicy::Earlier)
            } else {
                Some(FoldPolicy::Later)
            }
        }
        LocalResult::Single(_) | LocalResult::None => None,
    }
}

fn expand_timed_series(
    series_id: Id,
    template: DateTimeSpan,
    default_availability: Availability,
    rule: CalendarRecurrence,
    exceptions: &[RecurrenceException],
    window: DateTimeSpan,
) -> Result<Vec<ExpandedTimedOccurrence>, SchedulingError> {
    check_query_window(window)?;
    rule.validate_event(Span::DateTimeSpan(template))?;

    let mut exception_map = BTreeMap::new();
    for &exception in exceptions {
        validate_timed_exception(series_id, template, rule, exception)?;
        let slot = exception.slot();
        if exception_map.insert(slot, exception.action).is_some() {
            return Err(SchedulingError::DuplicateExceptionKey {
                series_id,
                original_date: slot.original_date,
                fold: slot.fold,
            });
        }
    }

    let window_start = window.start_utc();
    let window_end = window.end_utc();
    let duration = template.duration();
    let local_start = template_local_start(template)?.time();
    let zone = template.timezone();

    let earliest = window_start
        .checked_sub_signed(duration)
        .and_then(|time| time.date_naive().checked_sub_days(Days::new(2)))
        .unwrap_or(NaiveDate::MIN);
    let latest = window_end
        .date_naive()
        .checked_add_days(Days::new(2))
        .unwrap_or(NaiveDate::MAX);

    let mut occurrences = Vec::new();
    let mut last_start: Option<DateTime<FixedOffset>> = None;

    for day in rule.dates_between(earliest, latest) {
        let local = day.and_time(local_start);
        let start = if day == rule.start() {
            template.start()
        } else if let Some(resolved) = resolve_local(local, zone, rule.dst()) {
            resolved.fixed_offset()
        } else {
            continue;
        };
        if last_start == Some(start) {
            continue;
        }
        last_start = Some(start);

        let fold = fold_for_resolved(local, start, zone);
        let slot = OccurrenceSlot::new(day, fold);
        if exception_map.contains_key(&slot) {
            continue;
        }

        if start.to_utc() >= window_end {
            continue;
        }
        let end_utc = start
            .to_utc()
            .checked_add_signed(duration)
            .ok_or(RecurrenceError::OccurrenceEnd)?;
        if end_utc <= window_start {
            continue;
        }

        check_occurrence_limit(occurrences.len())?;
        let span = DateTimeSpan::new(start, end_utc.with_timezone(&zone).fixed_offset(), zone)
            .map_err(|_| RecurrenceError::OccurrenceEnd)?;
        occurrences.push(ExpandedTimedOccurrence {
            key: slot.key(series_id),
            span,
            availability: default_availability,
            is_replacement: false,
        });
    }

    for (slot, action) in exception_map {
        if let RecurrenceExceptionAction::Replace { span, availability } = action
            && span.overlaps(window)
        {
            check_occurrence_limit(occurrences.len())?;
            occurrences.push(ExpandedTimedOccurrence {
                key: slot.key(series_id),
                span,
                availability: availability.unwrap_or(default_availability),
                is_replacement: true,
            });
        }
    }

    occurrences.sort_by_key(|occ| (occ.span.start_utc(), occ.span.end_utc(), occ.key));
    Ok(occurrences)
}
