//! Shared workspace access for the mcbtodo clients.

pub mod agent_discovery;
pub mod calendar_format;
pub mod daemon_client;
#[cfg(unix)]
pub mod desk;
pub mod model;
pub mod proposal;
pub mod saved_views;

use chrono::NaiveDate;
use mcbtodo_domain::time::parse_date;
use mcbtodo_protocol::{TimerState, TimerStatus};

/// Only selected, draft-local edges, oriented from prerequisite to successor.
/// A fork says nothing about resource availability or external blockers.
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

pub fn parse_day(value: &str) -> Result<NaiveDate, String> {
    parse_date(value).map_err(|error| error.to_string())
}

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
