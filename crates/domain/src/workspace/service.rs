//! Single-root commands shared by local callers and the daemon.
//! A view describes current facts on a specified civil day. A change page
//! advances an exact durable cursor, independent of any view's progress.
use super::access::{Admin, Grant, Identity, SessionInfo, UserView};
use super::{Change, Cursor, Id, Receipt, Request, Resource, Snapshot, WorkItem};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

mod assigned;
pub use assigned::{AssignedRun, AssignedRunStatus, RunOperation, RunReceipt};
mod policy;
pub use policy::{AccessRequirement, OperationEffect, OperationPolicy};

#[cfg(test)]
mod policy_tests;

/// A service operation can be available even when this caller cannot perform it.
/// Always authorize the actual request again on the resident's queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Board,
    Query,
    Resolve,
    Daily,
    Receipt,
    Changes,
    Plans,
    Access,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    SingleRoot,
}

/// The wire envelope carries the negotiated protocol version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub identity: Identity,
    pub build: String,
    pub workspace: WorkspaceKind,
    pub operations: Vec<Capability>,
}

/// Public business reasons disclose no document, credential or service detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    #[error("plan proof expired")]
    StalePlanProof,
    #[error("expected revision changed")]
    StaleVersion,
    #[error("plan already decided")]
    PlanDecided,
    #[error("review blocking plan issues")]
    PlanBlocked,
    #[error("use the reviewed plan operation")]
    PlanRequired,
    #[error("review in the original time zone")]
    PlanTimezoneMismatch,
}

impl FailureReason {
    pub fn code(self) -> FailureCode {
        match self {
            Self::PlanRequired | Self::PlanTimezoneMismatch => FailureCode::InvalidRequest,
            Self::PlanBlocked | Self::PlanDecided | Self::StalePlanProof | Self::StaleVersion => {
                FailureCode::Conflict
            }
        }
    }
}

/// Stable error categories. A code alone never proves whether a write landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    #[error("workspace authentication failed")]
    Authentication,
    #[error("workspace permission denied")]
    PermissionDenied,
    #[error("workspace root or epoch changed. Check the selected root and reconnect explicitly")]
    RootChanged,
    #[error("workspace facts changed")]
    Conflict,
    #[error("invalid workspace request")]
    InvalidRequest,
    #[error("unsupported protocol version")]
    UnsupportedVersion,
    #[error("workspace unavailable")]
    Unavailable,
    #[error("workspace reply too large")]
    ReplyTooLarge,
    #[error("workspace request rejected")]
    Rejected,
    #[error("no visible receipt")]
    ReceiptUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Capabilities,
    Whoami,
    ScopeMembers,
    ScopeNotes,
    Week {
        timezone: String,
        date: Option<NaiveDate>,
    },
    /// Current inventory and civil-day membership under one cursor.
    Environment {
        timezone: String,
        date: NaiveDate,
    },
    /// Actual transitions in the selected home, inclusive local dates.
    Activity {
        timezone: String,
        start: NaiveDate,
        through: NaiveDate,
    },
    /// Local structural edits, attributed to the active Scope.
    Manage {
        request_id: Id,
        base: Cursor,
        edit: Management,
    },
    Admin(Admin),
    /// A reviewed grant or revocation is valid only for the observed facts.
    AdminAt {
        base: Cursor,
        operation: Admin,
    },
    Scopes {
        on: Option<NaiveDate>,
    },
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
    RunStatus {
        item: Id,
    },
    RunReceipt {
        item: Id,
        request_id: Id,
        run: Id,
        operation: RunOperation,
    },
    SubmitRun {
        item: Id,
        base: Cursor,
        request_id: Id,
        run: Id,
        action: AssignedRun,
    },
    Apply(Request),
    /// Only daily actions, checked against the selected scope.
    Work(Request),
    /// Single edits allow overlapping schedules. Review on request or for a batch.
    Daily {
        request: Request,
        timezone: String,
        preview: bool,
        confirm: Option<String>,
    },
    Plan {
        timezone: String,
        request: crate::planning::PlanRequest,
    },
    Board {
        /// Include the full visible calendar and its direct relationships.
        calendar: bool,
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
    Capabilities(Box<Capabilities>),
    ScopeAccess(Box<super::access::ScopeAccess>),
    ScopeMembers {
        cursor: Cursor,
        scope: Id,
        members: Vec<super::access::ScopeMember>,
    },
    Identity(Identity),
    ScopeNotes(Box<ScopeNotes>),
    Week(Box<Week>),
    Environment(Box<Environment>),
    Activity(Box<Activity>),
    User(UserView),
    Users(Vec<UserView>),
    Roster(Vec<Id>),
    Session(SessionInfo),
    Sessions(Vec<SessionInfo>),
    Grant(Grant),
    Grants(Vec<Grant>),
    Audit(Vec<Receipt>),
    Scopes(Vec<super::Scope>),
    Head(Cursor),
    Show(PublicSnapshot),
    Receipt(Receipt),
    RunStatus(Box<AssignedRunStatus>),
    RunReceipt(Option<RunReceipt>),
    Review(Box<DailyReview>),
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
pub struct DailyReview {
    pub request_id: Id,
    pub base: Cursor,
    pub changes: Vec<String>,
    /// Advisory overlap notices. A final summary may replace excess notices.
    pub conflicts: Vec<String>,
    pub proof: String,
    /// Reuse the ordinary shared draft if the user needs to adjust this slot.
    pub schedule: Option<crate::Edit>,
}

impl DailyReview {
    /// A one-shot client can reconstruct the reviewed request ID on confirmation.
    /// The resident still recomputes the entire proof and checks current rights.
    pub fn request_id_from_proof(proof: &str) -> Option<Id> {
        let (id, digest) = proof.split_once('.')?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        id.parse().ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Management {
    Batch(Vec<super::Action>),
    /// One ordinary work item described by an existing Markdown resource.
    FromResource {
        resource: Id,
        revision: Id,
        title: String,
        item: Id,
    },
    RenameScope {
        id: Id,
        name: String,
    },
    Unlink {
        id: Id,
    },
    ReplaceCitation {
        id: Id,
        replacement: Id,
        target: Id,
        binding: super::Binding,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub cursor: Cursor,
    pub scope: Id,
    /// Counts include the entire interval, even when the detail is capped.
    pub completed: usize,
    pub reopened: usize,
    /// Latest transitions first, in durable commit order.
    pub events: Vec<ActivityEvent>,
    pub omitted: usize,
    /// Owner only. Last edits in this home by commit, independent of the date
    /// filter. The durable change journal has no wall clock for these edits.
    pub recent: Vec<RecentEdit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEdit {
    pub id: Id,
    pub seq: u64,
    pub kind: RecentKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecentKind {
    WorkCreated,
    WorkUpdated,
    Markdown,
    Resource,
    Scope,
}

/// A batch can span multiple homes. Do not expose its ordinal or identities
/// outside the work a reader is allowed to see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub item: Id,
    pub status: crate::WorkItemStatus,
    pub at_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub cursor: Cursor,
    pub date: NaiveDate,
    pub scopes: Vec<super::Scope>,
    pub items: Vec<WorkItem>,
    pub resources: Vec<Resource>,
    /// Optional, bounded display labels derived from authorized text revisions.
    pub labels: std::collections::BTreeMap<Id, String>,
    /// Explicit references. Neither the Home tree nor transitive members.
    pub members: Vec<super::Member>,
    pub relations: Vec<super::Relation>,
    pub today: std::collections::BTreeSet<Id>,
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeNotes {
    pub scope_revision: u64,
    pub cursor: Cursor,
    pub scope: Id,
    pub name: String,
    pub project: Option<super::Project>,
    pub notes: Vec<Note>,
    pub omitted: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub link: Id,
    pub resource: Id,
    pub revision: Id,
    pub bytes: u64,
    /// A missing body means the entire revision exceeded the remaining budget.
    pub text: Option<String>,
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

impl View {
    /// Drop execution details before sending a read result to a tool.
    pub fn omit_execution(&mut self) {
        for row in &mut self.rows {
            row.item.execution = Default::default();
        }
    }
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

/// Both in-process clients and IPC readers see exactly the same session fields.
pub type PublicSnapshot = Snapshot<SessionInfo>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub cursor: Cursor,
    pub changes: Vec<Change<SessionInfo>>,
}

impl Batch {
    /// Project once on publication or on a cold journal read. The in-memory
    /// history window is public too. Only durable facts need the verifier.
    pub fn from_changes(cursor: Cursor, changes: Vec<Change>) -> Self {
        let changes = changes
            .into_iter()
            .map(|change| match change {
                Change::Session(s) => Change::Session(s.info()),
                Change::Restored { from, local } => Change::Restored { from, local },

                Change::User(v) => Change::User(v),
                Change::Grant(v) => Change::Grant(v),
                Change::Proposal(v) => Change::Proposal(v),
                Change::Scope(v) => Change::Scope(v),
                Change::Item(v) => Change::Item(v),
                Change::RemovedItem(v) => Change::RemovedItem(v),
                Change::Resource(v) => Change::Resource(v),
                Change::Relation(v) => Change::Relation(v),
                Change::RemovedRelation(v) => Change::RemovedRelation(v),
                Change::Roster(edit) => Change::Roster(edit),
                Change::Membership { member, present } => Change::Membership { member, present },
                Change::Event(v) => Change::Event(v),
            })
            .collect();
        Self { cursor, changes }
    }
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
            if r.item.blocks_on(self.date, zone).next().is_some() {
                groups[2].push(i)
            }
        }
        groups[2].sort_by_key(|&i| {
            let r = &self.rows[i];
            (
                r.item.blocks_on(self.date, zone).map(|b| b.start).min(),
                r.item.id,
            )
        });
        groups
    }
}

#[test]
fn confirmation_needs_a_well_formed_request_and_fingerprint() {
    let id = Id::new_v4();
    let digest = "a".repeat(64);
    let token = format!("{id}.{digest}");
    assert_eq!(DailyReview::request_id_from_proof(&token), Some(id));
    for invalid in [
        digest,
        format!("{id}."),
        format!("{id}.{}", "f".repeat(65)),
        format!("{id}.{}", "x".repeat(64)),
        format!("{token}.1"),
    ] {
        assert_eq!(DailyReview::request_id_from_proof(&invalid), None);
    }
}

pub const NOTE_LIMIT: usize = 16;
pub const NOTE_BYTES: u64 = 16 * 1024;

impl ScopeNotes {
    pub fn basis(&self) -> crate::planning::PlanBasis {
        use crate::planning::{NoteRevision, PlanBasis};
        PlanBasis {
            scope: self.scope,
            scope_revision: self.scope_revision,
            notes: self
                .notes
                .iter()
                .map(|n| NoteRevision {
                    link: n.link,
                    resource: n.resource,
                    revision: n.revision,
                    included: n.text.is_some(),
                })
                .collect(),
            omitted: self.omitted,
        }
    }
}

/// One visibility-filtered snapshot, grouped by work identity, never by membership.
/// No assignment, output, private conversation or document content travels here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Week {
    pub cursor: Cursor,
    pub monday: NaiveDate,
    pub through: NaiveDate,
    pub timezone: String,
    pub scope: Option<Id>,
    pub names: std::collections::BTreeMap<Id, String>,
    pub rows: Vec<WeekRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeekRow {
    pub id: Id,
    pub title: String,
    pub status: crate::WorkItemStatus,
    pub inbox: bool,
    pub home: Id,
    /// First is the home when available. Selecting a target never confers a grant.
    pub targets: Vec<Id>,
    pub can_draft: bool,
    pub can_write: bool,
    pub due: Option<NaiveDate>,
    pub blocks: Vec<super::TimeBlock>,
    /// None denotes carry-over or unscheduled work.
    pub first_day: Option<NaiveDate>,
}
