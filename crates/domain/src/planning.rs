//! Shared day-planning protocol. Saving a draft never publishes its edits.
use crate::{CalendarItem, Edit, Id, ReviewItem, WorkSummary};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_PLAN_ROWS: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanRequest {
    Draft {
        source: String,
        edits: Vec<Edit>,
    },
    /// The exact scope material read before composing these edits.
    DraftFromNotes {
        source: String,
        edits: Vec<Edit>,
        basis: Box<PlanBasis>,
    },
    Show {
        id: Id,
    },
    Revise {
        id: Id,
        proof: String,
        rows: Vec<PlanChoice>,
    },
    Apply {
        id: Id,
        proof: String,
    },
    Undo {
        id: Id,
        proof: String,
    },
    List,
    Workbench {
        date: NaiveDate,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum PlanResponse {
    Plan(Box<DayPlan>),
    Plans(Vec<PlanSummary>),
    Workbench(Box<Workbench>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Draft,
    Applied,
    Undone,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanChoice {
    pub selected: bool,
    pub edit: Edit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRow {
    pub id: Id,
    pub title: String,
    pub selected: bool,
    pub edit: Edit,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanBasis {
    pub scope: Id,
    pub scope_revision: u64,
    pub notes: Vec<NoteRevision>,
    /// Additional descriptions outside the visible page.
    pub omitted: usize,
}

impl PlanBasis {
    pub fn omitted_count(&self) -> usize {
        self.omitted
            .saturating_add(self.notes.iter().filter(|n| !n.included).count())
    }
}

/// Never persist the text or a derived excerpt in a proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRevision {
    pub link: Id,
    pub resource: Id,
    pub revision: Id,
    pub included: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayPlan {
    /// Keep historical record encodings (and their proofs) byte-for-byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Box<PlanBasis>>,
    pub id: Id,
    pub source: String,
    pub status: PlanStatus,
    pub proof: String,
    pub rows: Vec<PlanRow>,
    /// Advisory overlap notices. Only issues block a decision.
    pub conflicts: Vec<String>,
    pub issues: Vec<String>,
}

impl DayPlan {
    pub fn choices(&self) -> Vec<PlanChoice> {
        self.rows
            .iter()
            .map(|row| PlanChoice {
                selected: row.selected,
                edit: row.edit.clone(),
            })
            .collect()
    }
    pub fn summary(&self) -> PlanSummary {
        PlanSummary {
            id: self.id,
            source: self.source.clone(),
            status: self.status,
            selected: self.rows.iter().filter(|r| r.selected).count(),
            total: self.rows.len(),
            first_selected: None,
        }
    }

    /// Project only an already authorised proposal. Omitted rows may have
    /// left the scope since approval. Never follow a reference for a label.
    pub fn workspace_summary(&self) -> PlanSummary {
        let mut summary = self.summary();
        summary.first_selected = self
            .rows
            .iter()
            .find(|row| row.selected)
            .map(|row| PlanHint {
                title: row.title.chars().take(64).collect(),
                due: match &row.edit {
                    Edit::Due { date, .. } => *date,
                    _ => None,
                },
            });
        summary
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanHint {
    pub title: String,
    pub due: Option<NaiveDate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSummary {
    pub id: Id,
    pub source: String,
    pub status: PlanStatus,
    pub selected: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_selected: Option<PlanHint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workbench {
    pub date: NaiveDate,
    pub pending: Vec<ReviewItem>,
    pub ready: Vec<WorkSummary>,
    pub timeline: Vec<CalendarItem>,
    pub revisions: BTreeMap<Id, String>,
}
