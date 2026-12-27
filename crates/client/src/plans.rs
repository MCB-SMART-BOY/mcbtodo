//! Workspace plans have review proofs, not daily request IDs.

#[cfg(any(feature = "markdown", all(any(unix, windows), feature = "interactive")))]
pub(crate) mod expected;

use crate::{
    Capability, ClientError, ItemId, PlanId, PlanStatus, PlanSummary, ScopeId, Session, TimeZone,
    session::Context,
};
use mcbtodo_domain::{
    planning::{self, PlanRequest, PlanResponse},
    workspace::service::{Command, Reply},
};
use mcbtodo_protocol::workspace::ExchangeError;

#[derive(Clone)]
pub struct PlanRow(planning::PlanRow);

impl PlanRow {
    /// The affected item, possibly a creation that only exists in the draft.
    pub fn id(&self) -> ItemId {
        ItemId(self.0.id)
    }
    pub fn title(&self) -> &str {
        &self.0.title
    }
    pub fn selected(&self) -> bool {
        self.0.selected
    }
    pub fn before(&self) -> &str {
        &self.0.before
    }
    pub fn after(&self) -> &str {
        &self.0.after
    }
}

/// The visible differences and an opaque proof for this exact plan.
/// A draft is reviewed for application, an applied plan for undo.
#[derive(Clone)]
pub struct PlanReview {
    context: Context,
    zone: TimeZone,
    basis: Option<Box<crate::PlanBasis>>,
    summary: PlanSummary,
    rows: Vec<PlanRow>,
    proof: String,
    conflicts: Vec<crate::PlanConflict>,
    issues: Vec<crate::PlanIssue>,
}

/// A remote row is a one-based position in this exact review. It cannot
/// designate an unrelated work item or an absent row.
pub(crate) fn valid_locations(plan: &planning::DayPlan) -> bool {
    let row = |n: usize| n.checked_sub(1).and_then(|i| plan.rows.get(i));
    plan.issues
        .iter()
        .all(|issue| issue.row.is_none_or(|n| row(n).is_some()))
        && plan.conflicts.iter().all(|notice| match notice.row {
            Some(n) => row(n).is_some_and(|r| notice.work.is_none_or(|id| r.id == id)),
            None => notice
                .work
                .is_none_or(|id| plan.rows.iter().any(|r| r.id == id)),
        })
}

impl PlanReview {
    pub fn id(&self) -> PlanId {
        self.summary.id()
    }
    pub fn status(&self) -> PlanStatus {
        self.summary.status()
    }
    pub fn scope(&self) -> ScopeId {
        self.context.scope
    }
    /// Exact scope material used by a note-based draft. Excludes text.
    pub fn basis(&self) -> Option<&crate::PlanBasis> {
        self.basis.as_deref()
    }
    pub fn summary(&self) -> &PlanSummary {
        &self.summary
    }
    pub fn rows(&self) -> &[PlanRow] {
        &self.rows
    }
    /// Advisory overlap notices, possibly summarized. See issues for blockers.
    pub fn conflicts(&self) -> &[crate::PlanConflict] {
        &self.conflicts
    }
    pub fn issues(&self) -> &[crate::PlanIssue] {
        &self.issues
    }

    fn decode(
        context: Context,
        id: PlanId,
        zone: TimeZone,
        reply: Reply,
    ) -> Result<Self, ClientError> {
        let Reply::Plan(PlanResponse::Plan(plan)) = reply else {
            return Err(ClientError::InvalidResponse);
        };
        if plan.id != id.0 || plan.id.is_nil() || plan.proof.is_empty() || !valid_locations(&plan) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(Self {
            context,
            zone,
            summary: PlanSummary(plan.summary()),
            basis: plan.basis,
            rows: plan.rows.into_iter().map(PlanRow).collect(),
            proof: plan.proof,
            conflicts: plan.conflicts,
            issues: plan.issues,
        })
    }

    fn check(&self, context: Context) -> Result<(), ClientError> {
        if context != self.context {
            return Err(ClientError::ContextMismatch);
        }
        Ok(())
    }

    fn request(&self, context: Context, target: PlanStatus) -> Result<PlanRequest, ClientError> {
        self.check(context)?;
        if !self.issues.is_empty() {
            return Err(ClientError::Reason(crate::FailureReason::PlanBlocked));
        }
        let id = self.id().0;
        let proof = self.proof.clone();
        match (self.status(), target) {
            (PlanStatus::Draft, PlanStatus::Applied) => Ok(PlanRequest::Apply { id, proof }),
            (PlanStatus::Applied, PlanStatus::Undone) => Ok(PlanRequest::Undo { id, proof }),
            _ => Err(ClientError::InvalidRequest),
        }
    }
}

/// A plan has no daily receipt key. On uncertainty, keep the review and use
/// [`Session::recheck_plan`] to inspect the current decision and differences.
/// A matching state alone does not prove who applied it.
#[must_use = "recheck the reviewed plan when its outcome is unknown"]
#[non_exhaustive]
pub enum PlanOutcome {
    Acknowledged(PlanSummary),
    Rejected(ClientError),
    NotSent(ClientError),
    OutcomeUnknown {
        id: PlanId,
        target: PlanStatus,
        reason: ClientError,
    },
}

fn outcome(id: PlanId, target: PlanStatus, reply: Result<Reply, ExchangeError>) -> PlanOutcome {
    let unknown = |reason| PlanOutcome::OutcomeUnknown { id, target, reason };
    match reply {
        Err(ExchangeError::NotSent(e)) => PlanOutcome::NotSent(ClientError::protocol(e)),
        Err(ExchangeError::Rejected(e)) => PlanOutcome::Rejected(ClientError::failure(&e)),
        Err(ExchangeError::Unknown(e)) => unknown(ClientError::protocol(e)),
        Ok(Reply::Plan(PlanResponse::Plan(plan))) => {
            // A committed decision may lack its next proof if the subsequent
            // advisory read failed. Only a fresh review permits another write.
            let summary = PlanSummary(plan.summary());
            if summary.id() == id && summary.status() == target && valid_locations(&plan) {
                PlanOutcome::Acknowledged(summary)
            } else {
                unknown(ClientError::InvalidResponse)
            }
        }
        _ => unknown(ClientError::InvalidResponse),
    }
}

impl Session {
    fn plan_command(&self, zone: TimeZone, request: PlanRequest) -> Result<Command, ClientError> {
        if !self.client.capabilities().supports(Capability::Plans) {
            return Err(ClientError::Incompatible);
        }
        Ok(Command::Plan {
            timezone: zone.name().to_owned(),
            request,
        })
    }

    pub fn plans(&self, zone: TimeZone) -> Result<Vec<PlanSummary>, ClientError> {
        let command = self.plan_command(zone, PlanRequest::List)?;
        let Reply::Plan(PlanResponse::Plans(rows)) = self.read(command)? else {
            return Err(ClientError::InvalidResponse);
        };
        Ok(rows.into_iter().map(PlanSummary).collect())
    }

    /// Read the current differences and their service-issued proof. The service
    /// evaluates dates against the plan's original timezone.
    pub fn review_plan(&self, id: PlanId, zone: TimeZone) -> Result<PlanReview, ClientError> {
        let command = self.plan_command(zone, PlanRequest::Show { id: id.0 })?;
        let reply = self.read(command)?;
        PlanReview::decode(self.context, id, zone, reply)
    }

    /// Read without replaying a decision, bound to the original principal.
    pub fn recheck_plan(&self, review: &PlanReview) -> Result<PlanReview, ClientError> {
        review.check(self.context)?;
        self.review_plan(review.id(), review.zone)
    }

    pub fn apply_plan(&self, review: &PlanReview) -> PlanOutcome {
        self.decide_plan(review, PlanStatus::Applied)
    }

    pub fn undo_plan(&self, review: &PlanReview) -> PlanOutcome {
        self.decide_plan(review, PlanStatus::Undone)
    }

    fn decide_plan(&self, review: &PlanReview, target: PlanStatus) -> PlanOutcome {
        let command = review
            .request(self.context, target)
            .and_then(|request| self.plan_command(review.zone, request));
        match command {
            Err(e) => PlanOutcome::NotSent(e),
            Ok(command) => outcome(review.id(), target, self.exchange(command)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EpochId, RootId, SessionId, UserId};
    use mcbtodo_domain::{Id, planning};
    use mcbtodo_protocol::{
        ProtocolError,
        workspace::{Failure, FailureCode},
    };

    fn context() -> Context {
        Context {
            root: RootId(Id::new_v4()),
            epoch: EpochId(Id::new_v4()),
            scope: ScopeId(Id::new_v4()),
            user: UserId(Id::new_v4()),
            session: Some(SessionId(Id::new_v4())),
        }
    }
    fn plan(id: PlanId, status: planning::PlanStatus, proof: &str) -> Reply {
        Reply::Plan(PlanResponse::Plan(Box::new(planning::DayPlan {
            basis: None,
            id: id.0,
            status,
            proof: proof.into(),
            source: "example".into(),
            rows: vec![planning::PlanRow {
                id: Id::new_v4(),
                title: "Test".into(),
                before: "Test".into(),
                after: "Changed".into(),
                selected: true,
                edit: mcbtodo_domain::Edit::Rename {
                    target: "Test".into(),
                    title: "Changed".into(),
                    revision: None,
                },
            }],
            conflicts: vec![],
            issues: vec![],
        })))
    }
    #[test]
    fn advisory_conflicts_and_unknown_blockers_have_distinct_effects() {
        let ctx = context();
        let id = PlanId(Id::new_v4());
        let Reply::Plan(PlanResponse::Plan(mut day)) =
            plan(id, planning::PlanStatus::Draft, "proof")
        else {
            unreachable!()
        };
        let decode =
            |day| PlanReview::decode(ctx, id, TimeZone::UTC, Reply::Plan(PlanResponse::Plan(day)));
        day.conflicts.push(crate::PlanConflict {
            row: Some(1),
            work: Some(day.rows[0].id),
            hidden: true,
            detail: "overlap".into(),
        });
        let reviewed = decode(day.clone()).unwrap();
        assert_eq!(reviewed.conflicts(), day.conflicts);
        assert!(reviewed.request(ctx, PlanStatus::Applied).is_ok());
        day.issues
            .push(serde_json::from_str(r#"{"row":1,"reason":"future"}"#).unwrap());
        let blocked = decode(day.clone()).unwrap();
        assert_eq!(blocked.issues(), &[crate::PlanIssueReason::Unknown.at(1)]);
        assert_eq!(
            blocked.request(ctx, PlanStatus::Applied),
            Err(ClientError::Reason(crate::FailureReason::PlanBlocked))
        );
        for row in [0, 2] {
            day.issues[0].row = Some(row);
            assert!(matches!(
                decode(day.clone()),
                Err(ClientError::InvalidResponse)
            ));
        }
        day.issues.clear();
        day.conflicts[0].work = Some(Id::new_v4());
        assert!(matches!(
            decode(day.clone()),
            Err(ClientError::InvalidResponse)
        ));
        day.status = planning::PlanStatus::Applied;
        assert!(
            matches!(outcome(id, PlanStatus::Applied, Ok(Reply::Plan(PlanResponse::Plan(day)))), PlanOutcome::OutcomeUnknown {id: original, reason: ClientError::InvalidResponse, ..} if original == id)
        );
    }

    #[test]
    fn plan_confirmation_reuses_proof_only_for_the_reviewed_context() {
        let ctx = context();
        let id = PlanId(Id::new_v4());
        let review = PlanReview::decode(
            ctx,
            id,
            TimeZone::UTC,
            plan(id, planning::PlanStatus::Draft, "draft-proof"),
        )
        .unwrap();
        assert_eq!(review.rows()[0].before(), "Test");
        assert!(
            matches!(review.request(ctx, PlanStatus::Applied), Ok(PlanRequest::Apply{id:p,proof}) if p==id.0 && proof=="draft-proof")
        );
        for changed in [
            Context {
                epoch: EpochId(Id::new_v4()),
                ..ctx
            },
            Context {
                scope: ScopeId(Id::new_v4()),
                ..ctx
            },
            Context {
                session: None,
                ..ctx
            },
            Context {
                user: UserId(Id::new_v4()),
                ..ctx
            },
        ] {
            assert_eq!(
                review.request(changed, PlanStatus::Applied),
                Err(ClientError::ContextMismatch)
            );
        }
        assert_eq!(
            review.request(ctx, PlanStatus::Undone),
            Err(ClientError::InvalidRequest)
        );
        let applied = PlanReview::decode(
            ctx,
            id,
            TimeZone::UTC,
            plan(id, planning::PlanStatus::Applied, "undo-proof"),
        )
        .unwrap();
        assert!(
            matches!(applied.request(ctx,PlanStatus::Undone),Ok(PlanRequest::Undo{id:p,proof}) if p==id.0 && proof=="undo-proof")
        );
    }
    #[test]
    fn plan_acknowledgement_does_not_require_a_new_proof() {
        let id = PlanId(Id::new_v4());
        let apply = |reply| outcome(id, PlanStatus::Applied, reply);
        let accepted = plan(id, planning::PlanStatus::Applied, "");
        assert!(
            matches!(apply(Ok(accepted)),PlanOutcome::Acknowledged(s) if s.id()==id && s.status()==PlanStatus::Applied)
        );
        let denied = Failure::rejected(FailureCode::PermissionDenied, None);
        assert!(matches!(
            apply(Err(ExchangeError::Rejected(denied))),
            PlanOutcome::Rejected(ClientError::PermissionDenied)
        ));
        for event in [
            Err(ExchangeError::Unknown(ProtocolError::Workspace(
                "lost".into(),
            ))),
            Ok(plan(
                PlanId(Id::new_v4()),
                planning::PlanStatus::Applied,
                "wrong-plan",
            )),
            Ok(plan(id, planning::PlanStatus::Draft, "wrong-state")),
        ] {
            assert!(
                matches!(apply(event),PlanOutcome::OutcomeUnknown{id:p,target:PlanStatus::Applied,..} if p==id)
            );
        }
    }
}
