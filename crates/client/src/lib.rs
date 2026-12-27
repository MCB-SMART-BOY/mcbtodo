#![doc = include_str!("../README.md")]

/// Version of the SDK actually linked by the consumer.
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Contract required by workspace exchanges and the optional local host adapter.
pub use mcbtodo_protocol::wire::{PROTOCOL_VERSION as WORKSPACE_IPC, WORKSPACE_CONTRACT};
#[cfg(any(windows, target_os = "macos"))]
pub use mcbtodo_protocol::workspace::serve_attached;

mod changes;
mod daily;
mod error;
mod grants;
mod outcome;
mod plans;
mod session;
mod view;
pub use mcbtodo_domain::ProjectionWarning;
pub use mcbtodo_domain::planning::{
    NoteRevision, PlanBasis, PlanConflict, PlanIssue, PlanIssueReason,
};
pub use mcbtodo_domain::workspace::access::ScopeMember;
pub use mcbtodo_domain::workspace::service::FailureReason;
pub use mcbtodo_domain::workspace::{
    AgentDelivery, Assignment, Execution, Performer, Run, RunStatus, RunUpdate,
};

pub use changes::{ChangeBatch, ChangePage};
pub use chrono::{DateTime, NaiveDate as Date, Utc};
pub use chrono_tz::Tz as TimeZone;
pub use daily::{DailyAction, DailyReview, PreparedDaily};
pub use error::ClientError;
pub use grants::{AccessSnapshot, AccessUser, Grant, GrantOutcome, GrantReview, GrantSubject};
pub use outcome::{Pending, Receipt, SubmitOutcome};
pub use plans::{PlanOutcome, PlanReview, PlanRow};
pub use session::{
    Capabilities, Capability, Client, CommitId, Credentials, Cursor, Endpoint, EpochId, GrantId,
    Identity, ItemId, PlanId, RequestId, Right, RootId, ScopeId, Session, SessionId, UserId,
};
pub use view::{
    BoardDelta, BoardSnapshot, Item, PlanStatus, PlanSummary, Query, QueryResult, Resolved, Row,
    Scope, Status, Week, WeekItem,
};

#[cfg(feature = "native-agent")]
pub mod agent_discovery;
#[cfg(feature = "markdown")]
pub mod calendar_format;
#[cfg(feature = "markdown")]
pub mod daemon_client;
#[cfg(all(any(unix, windows), feature = "interactive"))]
pub mod desk;
#[cfg(all(any(unix, windows), feature = "host"))]
pub mod host;
#[cfg(all(any(unix, windows), feature = "interactive"))]
mod interactive;
#[cfg(feature = "interactive")]
pub mod model;
#[cfg(feature = "interactive")]
pub mod preferences;
#[cfg(all(any(unix, windows), feature = "interactive"))]
pub mod vault;
#[cfg(all(any(unix, windows), feature = "interactive"))]
pub mod workspace;

#[cfg(any(feature = "interactive", feature = "markdown"))]
use chrono::NaiveDate;
#[cfg(any(feature = "interactive", feature = "markdown"))]
use mcbtodo_domain::time::parse_date;
#[cfg(any(feature = "interactive", feature = "markdown"))]
use mcbtodo_protocol::{TimerState, TimerStatus};

/// Only selected, draft-local edges, oriented from prerequisite to successor.
/// A fork says nothing about resource availability or external blockers.
#[cfg(any(feature = "interactive", feature = "markdown"))]
pub fn creation_graph(plan: &mcbtodo_domain::planning::DayPlan) -> Vec<String> {
    use mcbtodo_domain::{Edit, planning::PlanStatus};
    if plan.status != PlanStatus::Draft || !plan.issues.is_empty() {
        return Vec::new();
    }
    let mut edges = std::collections::BTreeMap::<_, Vec<_>>::new();
    for row in &plan.rows {
        if row.selected
            && let Edit::Create { key, requires, .. } = &row.edit
        {
            for prior in requires.iter().filter(|k| k.starts_with('@')) {
                edges.entry(prior).or_default().push(format!("@{key}"));
            }
        }
    }
    edges
        .into_iter()
        .map(|(from, to)| format!("{from} → {}", to.join("、")))
        .collect()
}

#[cfg(any(feature = "interactive", feature = "markdown"))]
pub fn parse_day(value: &str) -> Result<NaiveDate, String> {
    parse_date(value).map_err(|error| error.to_string())
}

#[cfg(any(feature = "interactive", feature = "markdown"))]
pub fn timer_label(status: &TimerStatus) -> String {
    let state = match status.state {
        TimerState::Idle => "idle",
        TimerState::Running => "running",
        TimerState::Paused => "paused",
        TimerState::NeedsReview => "needs review",
    };
    match &status.session {
        Some(session) => format!(
            "Timer {state} · {}s · {}",
            session.elapsed_seconds, session.id
        ),
        None => format!("Timer {state}"),
    }
}
