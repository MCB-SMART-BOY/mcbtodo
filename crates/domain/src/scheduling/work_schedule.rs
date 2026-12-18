use std::{collections::BTreeMap, fmt, str::FromStr};

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeDelta, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::{
    recurrence::{DstPolicy, FoldPolicy, GapPolicy, resolve_local},
    time::{DateTimeSpan, day_start},
};

use super::{MAX_QUERY_DAYS, SchedulingError};

pub(crate) type UtcInterval = (DateTime<Utc>, DateTime<Utc>);

/// Ordered weekday enum with snake_case serialization for [`WorkSchedule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    pub const WORKDAYS: [Self; 5] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
    ];
}

impl From<chrono::Weekday> for Weekday {
    fn from(value: chrono::Weekday) -> Self {
        match value {
            chrono::Weekday::Mon => Self::Monday,
            chrono::Weekday::Tue => Self::Tuesday,
            chrono::Weekday::Wed => Self::Wednesday,
            chrono::Weekday::Thu => Self::Thursday,
            chrono::Weekday::Fri => Self::Friday,
            chrono::Weekday::Sat => Self::Saturday,
            chrono::Weekday::Sun => Self::Sunday,
        }
    }
}

/// A local wall-clock boundary within a single civil day, supporting `24:00`
/// as an explicit end-of-day boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocalDayTime {
    Time(NaiveTime),
    EndOfDay,
}

impl LocalDayTime {
    pub fn hm(hour: u32, minute: u32) -> Result<Self, SchedulingError> {
        Self::hms(hour, minute, 0)
    }

    pub fn hms(hour: u32, minute: u32, second: u32) -> Result<Self, SchedulingError> {
        if hour == 24 && minute == 0 && second == 0 {
            return Ok(Self::EndOfDay);
        }
        NaiveTime::from_hms_opt(hour, minute, second)
            .map(Self::Time)
            .ok_or_else(|| SchedulingError::InvalidLocalTime {
                value: format!("{hour:02}:{minute:02}:{second:02}"),
            })
    }

    pub const fn end_of_day() -> Self {
        Self::EndOfDay
    }
}

impl fmt::Display for LocalDayTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Time(time) => write!(f, "{}", time.format("%H:%M:%S")),
            Self::EndOfDay => f.write_str("24:00:00"),
        }
    }
}

impl FromStr for LocalDayTime {
    type Err = SchedulingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if matches!(value, "24:00" | "24:00:00") {
            return Ok(Self::EndOfDay);
        }
        let parsed = if value.len() == 5 && value.as_bytes()[2] == b':' {
            NaiveTime::parse_from_str(value, "%H:%M").ok()
        } else if value.len() == 8 && value.as_bytes()[2] == b':' && value.as_bytes()[5] == b':' {
            NaiveTime::parse_from_str(value, "%H:%M:%S").ok()
        } else {
            None
        };
        parsed
            .map(Self::Time)
            .ok_or_else(|| SchedulingError::InvalidLocalTime {
                value: value.to_owned(),
            })
    }
}

impl Serialize for LocalDayTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for LocalDayTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(de::Error::custom)
    }
}

/// One half-open `[start, end)` local working window within a civil day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "WorkWindowFields", into = "WorkWindowFields")]
pub struct WorkWindow {
    start: NaiveTime,
    end: LocalDayTime,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkWindowFields {
    start: NaiveTime,
    end: LocalDayTime,
}

impl TryFrom<WorkWindowFields> for WorkWindow {
    type Error = SchedulingError;

    fn try_from(fields: WorkWindowFields) -> Result<Self, Self::Error> {
        Self::new(fields.start, fields.end)
    }
}

impl From<WorkWindow> for WorkWindowFields {
    fn from(window: WorkWindow) -> Self {
        Self {
            start: window.start,
            end: window.end,
        }
    }
}

impl WorkWindow {
    pub fn new(start: NaiveTime, end: LocalDayTime) -> Result<Self, SchedulingError> {
        let start_boundary = LocalDayTime::Time(start);
        if start_boundary >= end {
            return Err(SchedulingError::InvalidWorkWindowOrder {
                start: start_boundary,
                end,
            });
        }
        Ok(Self { start, end })
    }

    pub fn from_times(start: NaiveTime, end: NaiveTime) -> Result<Self, SchedulingError> {
        Self::new(start, LocalDayTime::Time(end))
    }

    pub fn from_hm(
        start_hour: u32,
        start_minute: u32,
        end_hour: u32,
        end_minute: u32,
    ) -> Result<Self, SchedulingError> {
        let start = NaiveTime::from_hms_opt(start_hour, start_minute, 0).ok_or_else(|| {
            SchedulingError::InvalidLocalTime {
                value: format!("{start_hour:02}:{start_minute:02}"),
            }
        })?;
        let end = LocalDayTime::hm(end_hour, end_minute)?;
        Self::new(start, end)
    }

    pub fn start(self) -> NaiveTime {
        self.start
    }

    pub fn end(self) -> LocalDayTime {
        self.end
    }
}

fn default_work_schedule_dst() -> DstPolicy {
    DstPolicy {
        gap: GapPolicy::NextValid,
        fold: FoldPolicy::Earlier,
    }
}

/// Recurring weekly working windows with optional per-date overrides, anchored
/// to an explicit IANA timezone and DST policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WorkScheduleFields", into = "WorkScheduleFields")]
pub struct WorkSchedule {
    timezone: Tz,
    dst: DstPolicy,
    weekly: BTreeMap<Weekday, Vec<WorkWindow>>,
    overrides: BTreeMap<NaiveDate, Vec<WorkWindow>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkScheduleFields {
    timezone: Tz,
    #[serde(default = "default_work_schedule_dst")]
    dst: DstPolicy,
    #[serde(default)]
    weekly: BTreeMap<Weekday, Vec<WorkWindow>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    overrides: BTreeMap<NaiveDate, Vec<WorkWindow>>,
}

impl TryFrom<WorkScheduleFields> for WorkSchedule {
    type Error = SchedulingError;

    fn try_from(fields: WorkScheduleFields) -> Result<Self, Self::Error> {
        let mut schedule = Self::new(fields.timezone).with_dst_policy(fields.dst);
        for (weekday, windows) in fields.weekly {
            schedule = schedule.with_day_windows(weekday, windows)?;
        }
        for (date, windows) in fields.overrides {
            schedule = schedule.with_date_override(date, windows)?;
        }
        Ok(schedule)
    }
}

impl From<WorkSchedule> for WorkScheduleFields {
    fn from(schedule: WorkSchedule) -> Self {
        Self {
            timezone: schedule.timezone,
            dst: schedule.dst,
            weekly: schedule.weekly,
            overrides: schedule.overrides,
        }
    }
}

impl WorkSchedule {
    pub fn new(timezone: Tz) -> Self {
        Self {
            timezone,
            dst: default_work_schedule_dst(),
            weekly: BTreeMap::new(),
            overrides: BTreeMap::new(),
        }
    }

    pub fn uniform(timezone: Tz, windows: Vec<WorkWindow>) -> Result<Self, SchedulingError> {
        let normalized = validate_and_sort_windows(windows, "uniform schedule")?;
        let mut schedule = Self::new(timezone);
        for day in Weekday::ALL {
            schedule.weekly.insert(day, normalized.clone());
        }
        Ok(schedule)
    }

    pub fn weekdays(timezone: Tz, windows: Vec<WorkWindow>) -> Result<Self, SchedulingError> {
        let normalized = validate_and_sort_windows(windows, "weekday schedule")?;
        let mut schedule = Self::new(timezone);
        for day in Weekday::WORKDAYS {
            schedule.weekly.insert(day, normalized.clone());
        }
        Ok(schedule)
    }

    pub fn with_dst_policy(mut self, dst: DstPolicy) -> Self {
        self.dst = dst;
        self
    }

    pub fn with_day_windows(
        mut self,
        weekday: Weekday,
        windows: Vec<WorkWindow>,
    ) -> Result<Self, SchedulingError> {
        let normalized = validate_and_sort_windows(windows, &format!("{weekday:?}"))?;
        if normalized.is_empty() {
            self.weekly.remove(&weekday);
        } else {
            self.weekly.insert(weekday, normalized);
        }
        Ok(self)
    }

    /// Overrides the working windows for a specific civil date in this
    /// schedule's timezone. Passing an empty vector marks the date as a day off.
    pub fn with_date_override(
        mut self,
        date: NaiveDate,
        windows: Vec<WorkWindow>,
    ) -> Result<Self, SchedulingError> {
        let normalized = validate_and_sort_windows(windows, &date.to_string())?;
        self.overrides.insert(date, normalized);
        Ok(self)
    }

    pub fn timezone(&self) -> Tz {
        self.timezone
    }

    pub fn dst(&self) -> DstPolicy {
        self.dst
    }

    pub fn windows_for_date(&self, date: NaiveDate) -> &[WorkWindow] {
        if let Some(windows) = self.overrides.get(&date) {
            return windows.as_slice();
        }
        let weekday = Weekday::from(date.weekday());
        self.weekly.get(&weekday).map_or(&[], Vec::as_slice)
    }

    /// Expands this schedule's working windows across the half-open `query`
    /// interval, clipping to `query` in UTC and formatting returned spans in
    /// `display_zone`.
    pub fn working_intervals(
        &self,
        query: DateTimeSpan,
        display_zone: Tz,
    ) -> Result<Vec<DateTimeSpan>, SchedulingError> {
        let intervals = self.working_utc_intervals(query.start_utc(), query.end_utc())?;
        intervals
            .into_iter()
            .map(|(start, end)| Ok(DateTimeSpan::from_utc(start, end, display_zone)?))
            .collect()
    }

    pub(crate) fn working_utc_intervals(
        &self,
        query_start: DateTime<Utc>,
        query_end: DateTime<Utc>,
    ) -> Result<Vec<UtcInterval>, SchedulingError> {
        if query_end - query_start > TimeDelta::days(MAX_QUERY_DAYS) {
            return Err(SchedulingError::QueryWindowTooLarge {
                max_days: MAX_QUERY_DAYS,
            });
        }
        if query_start >= query_end {
            return Ok(Vec::new());
        }

        let start_local_date = query_start.with_timezone(&self.timezone).date_naive();
        let end_local_date = query_end.with_timezone(&self.timezone).date_naive();
        let first_date = start_local_date
            .checked_sub_days(Days::new(2))
            .unwrap_or(NaiveDate::MIN);
        let last_date = end_local_date
            .checked_add_days(Days::new(2))
            .unwrap_or(NaiveDate::MAX);

        let mut intervals = Vec::new();
        let mut current = Some(first_date);
        while let Some(day) = current.filter(|date| *date <= last_date) {
            for &window in self.windows_for_date(day) {
                if let Some((start_utc, end_utc)) = self.resolve_window(day, window) {
                    let clipped_start = start_utc.max(query_start);
                    let clipped_end = end_utc.min(query_end);
                    if clipped_start < clipped_end {
                        intervals.push((clipped_start, clipped_end));
                    }
                }
            }
            current = day.succ_opt();
        }

        Ok(coalesce_utc_intervals(intervals))
    }

    fn resolve_window(&self, day: NaiveDate, window: WorkWindow) -> Option<UtcInterval> {
        let start = resolve_local(day.and_time(window.start), self.timezone, self.dst)?.to_utc();
        let end = match window.end {
            LocalDayTime::Time(end_time) => {
                resolve_local(day.and_time(end_time), self.timezone, self.dst)?.to_utc()
            }
            LocalDayTime::EndOfDay => day_start(day.succ_opt()?, self.timezone)?,
        };
        (start < end).then_some((start, end))
    }
}

fn validate_and_sort_windows(
    mut windows: Vec<WorkWindow>,
    context: &str,
) -> Result<Vec<WorkWindow>, SchedulingError> {
    windows.sort_unstable();
    for pair in windows.windows(2) {
        let first = pair[0];
        let second = pair[1];
        if first.end > LocalDayTime::Time(second.start) {
            return Err(SchedulingError::OverlappingWorkWindows {
                context: context.to_owned(),
                first_start: LocalDayTime::Time(first.start),
                first_end: first.end,
                second_start: LocalDayTime::Time(second.start),
                second_end: second.end,
            });
        }
    }
    Ok(windows)
}

pub(crate) fn coalesce_utc_intervals(mut intervals: Vec<UtcInterval>) -> Vec<UtcInterval> {
    intervals.sort_unstable();
    let mut merged: Vec<UtcInterval> = Vec::with_capacity(intervals.len());
    for (start, end) in intervals {
        if let Some((_, last_end)) = merged.last_mut()
            && start <= *last_end
        {
            if end > *last_end {
                *last_end = end;
            }
        } else {
            merged.push((start, end));
        }
    }
    merged
}
