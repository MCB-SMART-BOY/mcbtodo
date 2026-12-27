//! A malformed write reply never authorizes another submission.
use crate::ClientError;
use chrono::NaiveDate;
use mcbtodo_domain::workspace::service::Reply;
use mcbtodo_domain::{
    Id,
    planning::{PlanRequest, PlanResponse, PlanStatus},
};
use std::collections::HashSet;

pub(crate) enum Expected {
    List,
    Workbench(NaiveDate),
    Show(Id),
    Write(Option<Id>, PlanStatus),
}

impl Expected {
    pub(crate) fn for_request(request: &PlanRequest) -> Self {
        use PlanRequest::*;
        match request {
            List => Self::List,
            Workbench { date } => Self::Workbench(*date),
            Show { id } => Self::Show(*id),
            Draft { .. } | DraftFromNotes { .. } => Self::Write(None, PlanStatus::Draft),
            Revise { id, .. } => Self::Write(Some(*id), PlanStatus::Draft),
            Apply { id, .. } => Self::Write(Some(*id), PlanStatus::Applied),
            Undo { id, .. } => Self::Write(Some(*id), PlanStatus::Undone),
        }
    }

    pub(crate) fn check(self, reply: Reply) -> Result<PlanResponse, ClientError> {
        if let Reply::Plan(response) = reply {
            let valid = match (&self, &response) {
                (Self::List, PlanResponse::Plans(plans)) => {
                    let mut ids = HashSet::new();
                    plans
                        .iter()
                        .all(|p| !p.id.is_nil() && ids.insert(p.id) && p.selected <= p.total)
                }
                (Self::Workbench(date), PlanResponse::Workbench(board)) => board.date == *date,
                (Self::Show(id), PlanResponse::Plan(plan)) => {
                    !plan.id.is_nil() && plan.id == *id && crate::plans::valid_locations(plan)
                }
                (Self::Write(id, status), PlanResponse::Plan(plan)) => {
                    !plan.id.is_nil()
                        && id.is_none_or(|id| id == plan.id)
                        && plan.status == *status
                        && crate::plans::valid_locations(plan)
                }
                _ => false,
            };
            if valid {
                return Ok(response);
            }
        }
        Err(ClientError::InvalidResponse)
    }
}
