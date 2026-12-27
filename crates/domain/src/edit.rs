//! Intent shared by the daily clients. A date is a deadline, never a reservation.
use crate::{
    Id,
    time::{DateTimeSpan, parse_date},
};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// A new row in a scoped plan. `@key` refers to another creation in
    /// the same plan. Existing prerequisites use their business UUID.
    Create {
        key: String,
        title: String,
        requires: Vec<String>,
    },
    Add {
        title: String,
        to: Option<String>,
        after: Vec<String>,
    },
    Capture {
        title: String,
    },
    File {
        target: String,
        revision: Option<String>,
    },
    Rename {
        target: String,
        revision: Option<String>,
        title: String,
    },
    Unschedule {
        target: String,
        revision: Option<String>,
        remove: DateTimeSpan,
    },
    Reopen {
        target: String,
        revision: Option<String>,
    },
    PreviewUndo {
        target: String,
        revision: Option<String>,
    },
    Undo {
        target: String,
        revision: Option<String>,
        proof: Option<String>,
    },
    Dependency {
        target: String,
        revision: Option<String>,
        prerequisite: String,
        add: bool,
    },
    Due {
        target: String,
        revision: Option<String>,
        date: Option<NaiveDate>,
    },
    Schedule {
        target: String,
        revision: Option<String>,
        start: String,
        end: String,
        replace: Option<DateTimeSpan>,
        preview: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditReceipt {
    pub id: Id,
    pub title: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Box<UndoChange>>,
    pub date: Option<NaiveDate>,
    pub before: Option<DateTimeSpan>,
    pub after: Option<DateTimeSpan>,
    pub conflicts: Vec<crate::CalendarItem>,
    pub preview: bool,
    pub changed: bool,
    pub projection_warning: Option<crate::ProjectionWarning>,
}

/// The preimage digest pins the change even if the current bytes recur.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoChange {
    pub proof: String,
    #[serde(flatten)]
    pub change: Restore,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum Restore {
    Title {
        title: String,
    },
    Deadline {
        deadline: Option<crate::time::Deadline>,
    },
    Status {
        status: crate::WorkUnitStatus,
    },
    Dependency {
        prerequisite: Id,
        title: String,
        add: bool,
    },
    Block {
        remove: Option<DateTimeSpan>,
        restore: Option<DateTimeSpan>,
    },
}
impl UndoChange {
    pub fn summary(&self) -> String {
        self.label(false)
    }
    pub fn summary_zh(&self) -> String {
        self.label(true)
    }
    fn label(&self, zh: bool) -> String {
        use crate::{WorkUnitStatus as S, time::Deadline};
        let word = |en: &'static str, cn: &'static str| if zh { cn } else { en };
        let span = |s: DateTimeSpan| {
            format!(
                "{} → {}",
                s.start().format("%F %R %:z"),
                s.end().format("%F %R %:z")
            )
        };
        match &self.change {
            Restore::Title { title } => format!("{} {title}", word("Restore title", "恢复标题")),
            Restore::Status { status } => word(
                match status {
                    S::Completed => "Restore completed",
                    S::Cancelled => "Restore cancelled",
                    S::Todo => "Restore todo",
                    S::InProgress => "Restore in progress",
                    S::WaitingReview => "Restore waiting for review",
                },
                match status {
                    S::Completed => "恢复为已完成",
                    S::Cancelled => "恢复为已取消",
                    S::Todo => "恢复为待办",
                    S::InProgress => "恢复为进行中",
                    S::WaitingReview => "恢复为待复核",
                },
            )
            .into(),
            Restore::Deadline { deadline } => match deadline {
                None => word("Clear deadline", "清除截止日期").into(),
                Some(d) => format!(
                    "{} {}",
                    word("Restore deadline", "恢复截止"),
                    match d {
                        Deadline::Date { value } => value.to_string(),
                        Deadline::DateTime(t) => t.fixed_offset().to_string(),
                    }
                ),
            },
            Restore::Dependency { title, add, .. } => format!(
                "{} {title}",
                if *add {
                    word("Restore prerequisite", "恢复前置")
                } else {
                    word("Remove prerequisite", "移除前置")
                }
            ),
            Restore::Block { remove, restore } => match (remove, restore) {
                (_, Some(s)) => format!("{} {}", word("Restore block", "恢复时段"), span(*s)),
                (Some(s), _) => format!("{} {}", word("Remove block", "移除时段"), span(*s)),
                _ => String::new(),
            },
        }
    }
}

pub fn parse_start(text: &str, tz: Tz) -> Result<DateTime<FixedOffset>, String> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        let local = time.with_timezone(&tz).fixed_offset();
        parse_date(&local.date_naive().to_string()).map_err(|e| e.to_string())?;
        return Ok(local);
    }
    let (day, clock) = text
        .split_once(['T', ' '])
        .ok_or("Expected YYYY-MM-DD HH:MM or RFC3339")?;
    let day = parse_date(day).map_err(|e| e.to_string())?;
    let clock = NaiveTime::parse_from_str(clock, "%H:%M").map_err(|_| "Expected HH:MM")?;
    tz.from_local_datetime(&day.and_time(clock))
        .single()
        .map(|d| d.fixed_offset())
        .ok_or_else(|| {
            format!("Missing or ambiguous time in {tz}. Specify an explicit RFC3339 offset")
        })
}

pub fn parse_block(start: &str, end: &str, tz: Tz) -> Result<DateTimeSpan, String> {
    let start = parse_start(start, tz)?;
    let end = if end.contains(['T', ' ']) {
        parse_start(end, tz)?
    } else {
        parse_start(&format!("{} {end}", start.date_naive()), tz)?
    };
    DateTimeSpan::new(start, end, tz).map_err(|e| e.to_string())
}

#[test]
fn local_clocks_require_an_unambiguous_instant() {
    let tz = chrono_tz::America::New_York;
    assert!(parse_start("2026-03-08 02:30", tz).is_err());
    assert!(parse_start("2026-11-01 01:30", tz).is_err());
    let block = parse_block("2026-11-01T01:30:00-04:00", "2026-11-01T01:30:00-05:00", tz).unwrap();
    assert_eq!((block.end() - block.start()).num_hours(), 1);
    assert!(parse_block("2026-12-18T19:00", "18:00", tz).is_err());
}
