//! One response check for CLI, MCP and interactive plan operations.
use super::{Workspace, WorkspaceError, plan_command};
use crate::ClientError;
use crate::plans::expected::Expected;
use anyhow::Result;
use chrono_tz::Tz;
use mcbtodo_domain::planning::{PlanRequest, PlanResponse};

impl Workspace {
    pub fn plan(&mut self, zone: Tz, request: PlanRequest) -> Result<PlanResponse> {
        let read = self.material.lock().expect("scope material").clone();
        let mut command = plan_command(zone, request);
        let invalid = WorkspaceError::invalid(&command, self.scope);
        let super::Command::Plan { request, .. } = &mut command else {
            unreachable!()
        };
        if let Some(basis) = read {
            match request {
                PlanRequest::Draft { source, edits } => {
                    *request = PlanRequest::DraftFromNotes {
                        source: std::mem::take(source),
                        edits: std::mem::take(edits),
                        basis,
                    };
                }
                PlanRequest::Revise { id, .. } => {
                    let show = plan_command(zone, PlanRequest::Show { id: *id });
                    let reply = self.call(show).map_err(|err| {
                        let cause = err
                            .downcast_ref::<ClientError>()
                            .copied()
                            .unwrap_or(ClientError::InvalidResponse);
                        invalid.not_sent(cause).report()
                    })?;
                    let plan = Expected::Show(*id).check(reply);
                    match plan {
                        Ok(PlanResponse::Plan(plan)) if plan.basis.as_ref() == Some(&basis) => {}
                        Ok(_) => {
                            return Err(invalid.not_sent(ClientError::ContextMismatch).report());
                        }
                        Err(cause) => return Err(invalid.not_sent(cause).report()),
                    }
                }
                PlanRequest::DraftFromNotes {
                    basis: supplied, ..
                } if *supplied != basis => {
                    return Err(invalid.not_sent(ClientError::ContextMismatch).report());
                }
                _ => {}
            }
        }
        let expected = Expected::for_request(request);
        expected
            .check(self.call(command)?)
            .map_err(|_| invalid.report())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Reply;
    use super::*;
    use mcbtodo_domain::{
        Id,
        planning::{DayPlan, PlanStatus},
    };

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
            assert_eq!(
                Expected::for_request(&request).check(wrong).unwrap_err(),
                ClientError::InvalidResponse
            );
        }
        assert!(
            Expected::for_request(&request)
                .check(reply(id, PlanStatus::Applied))
                .is_ok()
        );
        assert!(
            Expected::List
                .check(reply(id, PlanStatus::Applied))
                .is_err()
        );
    }
}
