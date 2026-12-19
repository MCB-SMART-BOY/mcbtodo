//! Single-root commands shared by local callers and the daemon.
//! A view describes current facts on a specified civil day. A change page
//! advances an exact durable cursor, independent of any view's progress.
use super::access::{Admin, Grant, Identity, SessionInfo, User};
use super::{Change, Cursor, Id, Receipt, Request, Resource, Snapshot, WorkItem};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Whoami,
    Admin(Admin),
    Scopes,
    Scoped {
        scope: Id,
        operation: Box<Command>,
    },
    Head,
    Show,
    Receipt {
        request_id: Id,
    },
    Resource {
        id: Id,
    },
    Read {
        id: Id,
        revision: Option<Id>,
    },
    Apply(Request),
    /// Only daily actions, checked against the selected scope.
    Work(Request),
    Plan {
        timezone: String,
        request: crate::planning::PlanRequest,
    },
    Board {
        timezone: String,
        date: Option<NaiveDate>,
        since: Option<(Cursor, NaiveDate)>,
    },
    Resolve {
        targets: Vec<String>,
    },
    Query {
        query: Query,
        timezone: String,
        date: Option<NaiveDate>,
        #[serde(default)]
        limit: Option<usize>,
    },
    Changes {
        base: Cursor,
        limit: usize,
    },
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Today,
    Next,
    Review,
    Inbox,
    Workbench,
    Calendar { through: NaiveDate },
    Show { targets: Vec<String> },
    Why { targets: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Identity(Identity),
    User(User),
    Users(Vec<User>),
    Session(SessionInfo),
    Sessions(Vec<SessionInfo>),
    Grant(Grant),
    Grants(Vec<Grant>),
    Audit(Vec<Receipt>),
    Scopes(Vec<super::Scope>),
    Head(Cursor),
    Show(Snapshot),
    Receipt(Receipt),
    Resource {
        cursor: Cursor,
        resource: Option<Resource>,
    },
    Read(String),
    Resolved {
        cursor: Cursor,
        items: Vec<WorkItem>,
    },
    View(View),
    Plan(crate::planning::PlanResponse),
    Board(Box<BoardUpdate>),
    Changes(Page),
    Status(Status),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub item: WorkItem,
    pub requires: Vec<Id>,
    pub dependents: Vec<Id>,
    pub blocked_by: Vec<Id>,
    /// Only detail queries enumerate unsatisfied prerequisites.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_blockers: Option<usize>,
    pub ready: bool,
    pub today: bool,
    pub overdue: bool,
    pub yesterday: bool,
    pub unscheduled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub cursor: Cursor,
    pub timezone: String,
    pub date: NaiveDate,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardUpdate {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scopes: Option<Vec<super::Scope>>,
    pub view: View,
    pub reset: bool,
    pub removed: Vec<Id>,
    /// Newest first. On reset replace the list. Otherwise upsert these
    /// summaries at the front, keeping untouched entries in their order.
    pub plans: Option<Vec<crate::planning::PlanSummary>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub cursor: Cursor,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub base: Cursor,
    pub head: Cursor,
    pub batches: Vec<Batch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub cursor: Cursor,
    pub rebuilds: u64,
    pub batches: u64,
    pub refreshed_items: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub head: Cursor,
    pub published: u64,
    pub window: usize,
    /// Canonical changes JSON only. Excludes heap overhead and indexes.
    pub window_bytes: usize,
    pub memory_pages: u64,
    pub journal_pages: u64,
    pub titles: Option<Progress>,
    pub readiness: Option<Progress>,
    pub calendar: Option<Progress>,
}

impl Row {
    pub fn board_order(&self, other: &Self) -> std::cmp::Ordering {
        let key = |r: &Row| {
            (
                !r.overdue,
                !r.yesterday,
                !r.unscheduled,
                !r.ready,
                r.item.due.is_none(),
                r.item.due,
            )
        };
        key(self)
            .cmp(&key(other))
            .then_with(|| self.item.title.cmp(&other.item.title))
            .then(self.item.id.cmp(&other.item.id))
    }
}

impl View {
    /// The lanes overlap. A deadline alone never reserves a time slot.
    pub fn group_indices(&self, zone: chrono_tz::Tz) -> [Vec<usize>; 3] {
        let mut groups = [vec![], vec![], vec![]];
        for (i, r) in self.rows.iter().enumerate() {
            if r.overdue || r.yesterday || r.unscheduled || !r.ready {
                groups[0].push(i)
            }
            if r.ready {
                groups[1].push(i)
            }
            if r.item.block.is_some_and(|b| {
                b.start.with_timezone(&zone).date_naive() <= self.date
                    && (b.end - chrono::Duration::nanoseconds(1))
                        .with_timezone(&zone)
                        .date_naive()
                        >= self.date
            }) {
                groups[2].push(i)
            }
        }
        groups[2].sort_by_key(|&i| {
            let r = &self.rows[i];
            (r.item.block.map(|b| b.start), r.item.id)
        });
        groups
    }
}
