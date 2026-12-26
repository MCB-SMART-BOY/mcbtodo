//! One response check for CLI, MCP and interactive plan operations.
use super::{Reply, Workspace, plan_command};
use crate::ClientError;
use anyhow::Result;
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id,
    planning::{PlanRequest, PlanResponse, PlanStatus},
};
use mcbtodo_protocol::ProtocolError;
use std::collections::HashSet;

enum Expected {
    List,
    Workbench(NaiveDate),
    Show(Id),
    Write(Option<Id>, PlanStatus),
}

impl Expected {
    fn for_request(request: &PlanRequest) -> Self {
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

    fn check(self, reply: Reply) -> Result<PlanResponse> {
        if let Reply::Plan(response) = reply {
            let valid = match (&self, &response) {
                (Self::List, PlanResponse::Plans(plans)) => {
                    let mut ids = HashSet::new();
                    plans
                        .iter()
                        .all(|p| !p.id.is_nil() && ids.insert(p.id) && p.selected <= p.total)
                }
                (Self::Workbench(date), PlanResponse::Workbench(board)) => board.date == *date,
                (Self::Show(id), PlanResponse::Plan(plan)) => !plan.id.is_nil() && plan.id == *id,
                (Self::Write(id, status), PlanResponse::Plan(plan)) => {
                    !plan.id.is_nil() && id.is_none_or(|id| id == plan.id) && plan.status == *status
                }
                _ => false,
            };
            if valid {
                return Ok(response);
            }
        }
        if matches!(self, Self::Write(..)) {
            return Err(ProtocolError::OutcomeUnknown(
                "unexpected plan response. Check plan list and show before retrying".into(),
            )
            .into());
        }
        Err(ClientError::InvalidResponse.into())
    }
}

impl Workspace {
    pub fn plan(&mut self, zone: Tz, request: PlanRequest) -> Result<PlanResponse> {
        let read = self.material.lock().expect("scope material").clone();
        let request = match (request, read) {
            (PlanRequest::Draft { source, edits }, Some(basis)) => PlanRequest::DraftFromNotes {
                source,
                edits,
                basis,
            },
            (request @ PlanRequest::Revise { id, .. }, Some(basis)) => {
                let PlanResponse::Plan(plan) = Expected::Show(id)
                    .check(self.call(plan_command(zone, PlanRequest::Show { id }))?)?
                else {
                    return Err(ClientError::InvalidResponse.into());
                };
                anyhow::ensure!(
                    plan.basis.as_ref() == Some(&basis),
                    "本次阅读的资料与原计划不同，请新建草稿"
                );
                request
            }
            (request @ PlanRequest::DraftFromNotes { .. }, Some(read)) => {
                anyhow::ensure!(
                    matches!(&request, PlanRequest::DraftFromNotes {basis,..} if *basis == read),
                    "请核对本次阅读的资料"
                );
                request
            }
            (request, _) => request,
        };
        let expected = Expected::for_request(&request);
        expected.check(self.call(plan_command(zone, request))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::planning::DayPlan;

    #[test]
    fn unrelated_or_wrong_status_plan_is_never_a_write_acknowledgement() {
        let id = Id::new_v4();
        let request = PlanRequest::Apply {
            id,
            proof: "proof".into(),
        };
        let reply = |id, status| {
            Reply::Plan(PlanResponse::Plan(Box::new(DayPlan {
                basis: None,
                id,
                status,
                source: "test".into(),
                proof: "proof".into(),
                rows: vec![],
                conflicts: vec![],
                issues: vec![],
            })))
        };
        for wrong in [
            reply(Id::new_v4(), PlanStatus::Applied),
            reply(id, PlanStatus::Draft),
            Reply::Plan(PlanResponse::Plans(vec![])),
        ] {
            let error = Expected::for_request(&request).check(wrong).unwrap_err();
            assert!(matches!(
                error.downcast_ref::<ProtocolError>(),
                Some(ProtocolError::OutcomeUnknown(_))
            ));
        }
        assert!(
            Expected::for_request(&request)
                .check(reply(id, PlanStatus::Applied))
                .is_ok()
        );
        assert!(
            Expected::List
                .check(reply(id, PlanStatus::Applied))
                .unwrap_err()
                .is::<ClientError>()
        );
    }
}
