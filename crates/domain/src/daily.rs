//! Small application queries. Versions refer to a source observation shared
//! by all actions, independently of any interactive calendar window.
use crate::{CalendarItem, Id, TimeBlock, WorkUnitStatus, time::Deadline};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DailyQuery {
    Today {
        date: Option<NaiveDate>,
    },
    Review {
        date: Option<NaiveDate>,
    },
    Next,
    /// Ordered ready UUIDs for pipelines. No titles or dependency details.
    NextIds,
    Show {
        target: String,
    },
    Summary {
        target: String,
    },
    Why {
        target: String,
    },
    /// Ordered unmet direct prerequisites for pipelines.
    WhyIds {
        target: String,
    },
    /// The outer cursor addresses the ordered targets. This inner cursor
    /// addresses each target's details exactly as for a standalone query.
    Batch {
        kind: DailyBatchKind,
        targets: Vec<String>,
        offset: u32,
        limit: u16,
    },
}

impl DailyQuery {
    /// 1,500 fixed-width UUIDs plus JSON delimiters fit a 64 KiB frame.
    pub fn max_limit(&self) -> u16 {
        if matches!(self, Self::NextIds | Self::WhyIds { .. }) {
            1500
        } else {
            100
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DailyBatchKind {
    Show,
    Summary,
    Why,
}

impl DailyBatchKind {
    pub fn single(self, target: String) -> DailyQuery {
        match self {
            Self::Show => DailyQuery::Show { target },
            Self::Summary => DailyQuery::Summary { target },
            Self::Why => DailyQuery::Why { target },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSummary {
    pub id: Id,
    pub title: String,
    pub status: WorkUnitStatus,
    pub project: String,
    pub task: String,
    pub blocked: bool,
    pub deadline: Option<Deadline>,
}

/// Independent reasons, one row per unfinished work unit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewItem {
    pub item: WorkSummary,
    pub revision: String,
    pub overdue: bool,
    pub yesterday: bool,
    pub unscheduled: bool,
    pub previous: Option<crate::time::DateTimeSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DailyResult {
    Today {
        date: NaiveDate,
        items: Vec<CalendarItem>,
    },
    Review {
        date: NaiveDate,
        items: Vec<ReviewItem>,
    },
    Next {
        items: Vec<WorkSummary>,
    },
    NextIds {
        ids: Vec<Id>,
    },
    WhyIds {
        target: Id,
        ids: Vec<Id>,
    },
    Summary {
        item: WorkSummary,
    },
    Batch {
        pages: Vec<DailyPage>,
    },
    /// Page offsets address time blocks, prerequisites and then dependents.
    Show {
        item: WorkSummary,
        revision: String,
        blocks: Vec<TimeBlock>,
        prerequisites: Vec<WorkSummary>,
        dependents: Vec<WorkSummary>,
    },
    /// Only unsatisfied direct prerequisites consume page slots.
    Why {
        item: WorkSummary,
        blockers: Vec<WorkSummary>,
    },
}

impl DailyResult {
    /// Number of cursor positions consumed at this level.
    pub fn rows(&self) -> usize {
        match self {
            Self::Today { items, .. } => items.len(),
            Self::Review { items, .. } => items.len(),
            Self::Next { items } => items.len(),
            Self::NextIds { ids } | Self::WhyIds { ids, .. } => ids.len(),
            Self::Summary { .. } => 1,
            Self::Batch { pages } => pages.len(),
            Self::Why { blockers, .. } => blockers.len(),
            Self::Show {
                blocks,
                prerequisites,
                dependents,
                ..
            } => blocks.len() + prerequisites.len() + dependents.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyPage {
    pub version: Id,
    pub timezone: String,
    pub next_offset: Option<u32>,
    pub total: u32,
    pub data: DailyResult,
}
