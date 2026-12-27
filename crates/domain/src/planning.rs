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

/// One-based row in this preview, never a durable identity or permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanIssue {
    pub row: Option<usize>,
    pub reason: PlanIssueReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum PlanIssueReason {
    #[error("与原值相同，请调整或跳过")]
    NoChange,
    #[error("同一项工作有重复改动，请保留一项")]
    DuplicateField,
    #[error("同一时段被多次修改")]
    DuplicateInterval,
    #[error("同一工作的多条时段变更请一起勾选或取消")]
    PartialIntervals,
    #[error("原时段已变化，请按最新日程重新安排")]
    IntervalChanged,
    #[error("请同时选择前置项或调整依赖")]
    PrerequisiteUnselected,
    #[error("工作或前置项已移出当前范围，请重新拟定计划")]
    OutsideScope,
    #[error("至少选择一项改动")]
    EmptySelection,
    #[error("范围资料已变化，请重新阅读并起草计划")]
    NotesChanged,
    #[error("依赖形成环路，请检查前置项")]
    Cycle,
    #[error("改动不满足当前工作约束，请重新核对")]
    Invalid,
    #[error("已保存，请重新打开计划后核对")]
    Unavailable,
    #[error("时区已变化，请重新拟定排期")]
    TimezoneChanged,
    #[error("工作已变化，请重新查看或跳过此项")]
    RevisionChanged,
    #[error("新建工作已被修改")]
    CreatedChanged,
    #[error("新建工作已有后续事件")]
    CreatedHistory,
    #[error("另一份已提交计划引用了新建工作")]
    CreatedReferenced,
    #[error("新建工作已存在其他关系")]
    CreatedRelations,
    #[error("新建工作或依赖已加入集合")]
    CreatedCollected,
    #[serde(other)]
    #[error("出现无法识别的阻断项，请重新核对")]
    Unknown,
}

impl PlanIssueReason {
    pub fn at(self, row: usize) -> PlanIssue {
        PlanIssue {
            row: Some(row),
            reason: self,
        }
    }
}

impl From<PlanIssueReason> for PlanIssue {
    fn from(reason: PlanIssueReason) -> Self {
        Self { row: None, reason }
    }
}

impl std::error::Error for PlanIssue {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.reason)
    }
}

impl std::fmt::Display for PlanIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(n) = self.row {
            write!(f, "第 {n} 项 · ")?;
        }
        self.reason.fmt(f)
    }
}

/// Advisory only. The location refers to the reviewed work, never a hidden peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanConflict {
    pub row: Option<usize>,
    pub work: Option<Id>,
    pub hidden: bool,
    pub detail: String,
}

impl std::fmt::Display for PlanConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(work) = self.work {
            write!(f, "{work} · ")?;
        }
        if let Some(n) = self.row {
            write!(f, "第 {n} 行 · ")?;
        }
        f.write_str(&self.detail)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Box<PlanBasis>>,
    pub id: Id,
    pub source: String,
    pub status: PlanStatus,
    pub proof: String,
    pub rows: Vec<PlanRow>,
    /// Advisory overlap notices. Only issues block a decision.
    pub conflicts: Vec<PlanConflict>,
    pub issues: Vec<PlanIssue>,
}

impl DayPlan {
    /// Approval covers intent and validation, excluding translations, UI
    /// labels, and the proof itself. Callers must bind the actual revisions
    /// and calendar observations alongside this value.
    pub fn approval(&self) -> impl Serialize + '_ {
        let rows: Vec<_> = self
            .rows
            .iter()
            .map(|r| (r.id, r.selected, &r.edit))
            .collect();
        (
            "plan-v2",
            self.id,
            self.status,
            &self.source,
            &self.basis,
            rows,
            &self.issues,
        )
    }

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
