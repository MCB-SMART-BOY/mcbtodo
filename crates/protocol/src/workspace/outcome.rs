//! Operation-specific response validation shared by the SDK and workspace transports.
use super::{Command, Id, ProtocolError};
use super::{Cursor, Reply};
use mcbtodo_domain::workspace::service::OperationEffect;
pub use mcbtodo_domain::workspace::service::{FailureCode, FailureReason};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExchangeError {
    #[error("request not sent")]
    NotSent(#[source] ProtocolError),
    #[error("request rejected: {0}")]
    Rejected(#[source] Failure),
    #[error("no reliable reply")]
    Unknown(#[source] ProtocolError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Rejected,
    Unknown,
}

/// Only a definite rejection matching this request proves non-admission.
/// Host diagnostics must never enter local, attached or remote frames.
#[derive(Error, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[error("{code}")]
pub struct Failure {
    pub code: FailureCode,
    pub request_id: Option<Id>,
    decision: Decision,
    pub reason: Option<FailureReason>,
}

impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Failure")
            .field("code", &self.code)
            .field("request_id", &self.request_id)
            .field("decision", &self.decision)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

impl Failure {
    pub fn rejected(code: FailureCode, request_id: Option<Id>) -> Self {
        Self {
            code,
            request_id,
            decision: Decision::Rejected,
            reason: None,
        }
    }

    pub fn unknown(code: FailureCode, request_id: Option<Id>) -> Self {
        Self {
            code,
            request_id,
            decision: Decision::Unknown,
            reason: None,
        }
    }

    pub fn with_reason(mut self, reason: FailureReason) -> Self {
        self.reason = Some(reason);
        self
    }

    /// The owner checks for uncertain commit *before* mapping the result.
    /// Untyped errors never prove that no write took place.
    pub fn from_owner(
        id: Option<Id>,
        code: Option<FailureCode>,
        reason: Option<FailureReason>,
    ) -> Self {
        let Some(code) = code else {
            return Self::unknown(FailureCode::Unavailable, id);
        };
        let mut failure = Self::rejected(code, id);
        failure.reason = reason.filter(|r| r.code() == code);
        failure
    }

    /// Only for failures while reading/authenticating the incoming request.
    pub fn admission(error: ProtocolError) -> Self {
        let code = match error {
            ProtocolError::WorkspaceFailure(failure) => return failure,
            ProtocolError::UnsupportedVersion(_) | ProtocolError::UnsupportedContract => {
                FailureCode::UnsupportedVersion
            }
            _ => FailureCode::InvalidRequest,
        };
        Self::rejected(code, None)
    }
}

fn inner(command: &Command) -> &Command {
    match command {
        Command::Scoped { operation, .. } => operation.as_ref(),
        _ => command,
    }
}

/// The wire correlation key also covers previews and receipt lookups. Its
/// presence alone cannot indicate a write.
pub fn request_id(command: &Command) -> Option<Id> {
    match inner(command) {
        Command::Work(req) | Command::Apply(req) | Command::Daily { request: req, .. } => {
            Some(req.request_id)
        }
        Command::Manage { request_id, .. }
        | Command::SubmitRun { request_id, .. }
        | Command::RunReceipt { request_id, .. }
        | Command::Receipt { request_id } => Some(*request_id),
        _ => None,
    }
}

pub(super) fn validate(
    command: &Command,
    identity: Option<(Id, Id)>,
    response: Result<Reply, Failure>,
) -> Result<Reply, ExchangeError> {
    let expected = request_id(command);
    let reply = response.map_err(|failure| {
        if failure.request_id != expected
            || failure
                .reason
                .is_some_and(|r| r.code() != failure.code || failure.decision != Decision::Rejected)
        {
            ExchangeError::Unknown(ProtocolError::Workspace("unrelated rejection".into()))
        } else if failure.decision == Decision::Rejected
            && failure.code != FailureCode::ReplyTooLarge
        {
            ExchangeError::Rejected(failure)
        } else {
            ExchangeError::Unknown(failure.into())
        }
    })?;
    let scope = match command {
        Command::Scoped { scope, .. } => Some(*scope),
        _ => None,
    };
    let command = inner(command);
    if let Command::Daily { request, .. } = command
        && matches!(&reply, Reply::Review(r) if r.request_id == request.request_id && r.base == request.base)
    {
        return Ok(reply);
    }
    let root = |c: &Cursor| (c.root, c.epoch);
    let matches_target = |cursor: &Cursor| match command {
        Command::Work(req) | Command::Apply(req) | Command::Daily { request: req, .. } => {
            root(cursor) == root(&req.base)
        }
        Command::Manage { base, .. } => root(cursor) == root(base),
        // The connection stays pinned to the current epoch. An audit lookup
        // can return the original cursor from before a restore or upgrade.
        Command::Receipt { .. } => {
            !cursor.epoch.is_nil() && identity.is_none_or(|(id, _)| cursor.root == id)
        }
        _ => identity.is_none_or(|key| root(cursor) == key),
    };
    let valid_run = |r: &mcbtodo_domain::workspace::service::RunReceipt, item, run, operation| {
        Some(r.request_id) == expected
            && r.item == item
            && r.run == run
            && r.operation == operation
            && r.operation.accepts(r.status)
            && !r.commit.is_nil()
            && matches_target(&r.cursor)
    };
    let matched = match (command, &reply) {
        (Command::RunStatus { item }, Reply::RunStatus(s)) => {
            *item == s.item && Some(s.scope) == scope && matches_target(&s.base)
                && !s.session.is_nil() && !s.user.is_nil() && s.can_finish == s.run.is_some()
                && (!s.can_start || (s.ready && s.run.is_none()))
        }
        (Command::SubmitRun { item, run, base, action, .. }, Reply::RunReceipt(Some(r))) => {
            valid_run(r, *item, *run, action.operation()) && r.status == action.status()
                && root(&r.cursor) == root(base) && base.seq.checked_add(1) == Some(r.cursor.seq)
        }
        (Command::RunReceipt { item, run, operation, .. }, Reply::RunReceipt(receipt)) => {
            receipt.as_ref().is_none_or(|r| valid_run(r, *item, *run, *operation))
        }
        (Command::RunStatus { .. } | Command::SubmitRun { .. } | Command::RunReceipt { .. }, _) => false,
        _ => expected.is_none_or(|id| matches!(&reply, Reply::Receipt(r) if r.request_id == id && matches_target(&r.cursor))),
    };
    if !matched {
        return Err(ExchangeError::Unknown(ProtocolError::Workspace(
            "unexpected receipt".into(),
        )));
    }
    Ok(reply)
}

impl ExchangeError {
    /// Low-level callers retain evidence without embedding UI advice.
    pub fn into_protocol_error(self, command: &Command) -> ProtocolError {
        match self {
            Self::NotSent(error) => error,
            Self::Rejected(failure) => failure.into(),
            Self::Unknown(source) => match command.policy().effect {
                OperationEffect::ReadOnly => source,
                effect => ProtocolError::WorkspaceUnknown {
                    effect,
                    source: Box::new(source),
                },
            },
        }
    }
}

#[test]
fn scoped_recovery_distinguishes_receipts_plans_and_administration() {
    use mcbtodo_domain::{
        planning::PlanRequest,
        workspace::{Request, access::Admin},
    };

    let base = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 1,
        digest: "test".into(),
    };
    let id = Id::new_v4();
    let lost = |operation| {
        let command = Command::Scoped {
            scope: base.root,
            operation: Box::new(operation),
        };
        ExchangeError::Unknown(ProtocolError::Workspace("lost".into()))
            .into_protocol_error(&command)
    };
    let plan = |request| Command::Plan {
        timezone: "UTC".into(),
        request,
    };
    for read in [
        Command::Receipt { request_id: id },
        plan(PlanRequest::Show { id }),
        Command::Admin(Admin::Roster { team: id }),
    ] {
        assert!(matches!(lost(read), ProtocolError::Workspace(_)));
    }
    let write = Command::Apply(Request {
        request_id: id,
        base: base.clone(),
        actions: vec![],
    });
    let effect = |operation| {
        let ProtocolError::WorkspaceUnknown { effect, .. } = lost(operation) else {
            panic!("expected unknown write");
        };
        effect
    };
    assert_eq!(effect(write.clone()), OperationEffect::Receipt(id));
    let publish = plan(PlanRequest::Apply {
        id,
        proof: String::new(),
    });
    assert_eq!(effect(publish), OperationEffect::Plan);
    for operation in [Admin::Revoke { id }, Admin::Users] {
        let edit = Command::AdminAt {
            base: base.clone(),
            operation,
        };
        assert_eq!(effect(edit), OperationEffect::Administration);
    }
    let rejected = Failure::rejected(FailureCode::PermissionDenied, Some(id));
    let result = validate(&write, None, Err(rejected)).unwrap_err();
    assert!(matches!(
        result.into_protocol_error(&write),
        ProtocolError::WorkspaceFailure(f) if f.code == FailureCode::PermissionDenied
    ));
    assert!(matches!(
        ExchangeError::NotSent(ProtocolError::Workspace("offline".into()))
            .into_protocol_error(&write),
        ProtocolError::Workspace(_)
    ));
}

#[test]
fn admission_never_serializes_host_diagnostics() {
    let error = ProtocolError::Workspace("private-path-123".into());
    let value = serde_json::to_value(Failure::admission(error)).unwrap();
    assert!(value.get("detail").is_none(), "diagnostic field escaped");
    assert_eq!(value["decision"], "rejected");
    assert_eq!(value["code"], "invalid_request");
}

#[test]
fn mismatched_reason_does_not_establish_a_rejection() {
    let failure = Failure::rejected(FailureCode::PermissionDenied, None)
        .with_reason(FailureReason::StalePlanProof);
    assert!(matches!(
        validate(&Command::Head, None, Err(failure)),
        Err(ExchangeError::Unknown(_))
    ));
}

#[test]
fn run_confirmation_matches_the_exact_decision_and_generation() {
    use mcbtodo_domain::workspace::{
        RunStatus,
        service::{AssignedRun, RunOperation, RunReceipt},
    };
    let base = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 5,
        digest: "a".into(),
    };
    let item = Id::new_v4();
    let run = Id::new_v4();
    let request_id = Id::new_v4();
    let send = Command::SubmitRun {
        item,
        run,
        request_id,
        base: base.clone(),
        action: AssignedRun::Finish {
            success: true,
            result: "done".into(),
        },
    };
    let lookup = Command::RunReceipt {
        item,
        run,
        request_id,
        operation: RunOperation::Finish,
    };
    let decision = RunReceipt {
        item,
        run,
        request_id,
        operation: RunOperation::Finish,
        status: RunStatus::PendingReview,
        commit: Id::new_v4(),
        cursor: Cursor {
            seq: 6,
            digest: "b".into(),
            ..base.clone()
        },
    };
    let check = |command: &Command, receipt| {
        validate(
            command,
            Some((base.root, base.epoch)),
            Ok(Reply::RunReceipt(receipt)),
        )
    };
    assert_eq!(self::request_id(&send), Some(request_id));
    assert_eq!(self::request_id(&lookup), Some(request_id));
    for command in [&send, &lookup] {
        check(command, Some(decision.clone())).unwrap();
        for changed in [
            RunReceipt {
                run: Id::new_v4(),
                ..decision.clone()
            },
            RunReceipt {
                item: Id::new_v4(),
                ..decision.clone()
            },
            RunReceipt {
                request_id: Id::new_v4(),
                ..decision.clone()
            },
            RunReceipt {
                status: RunStatus::Stopped,
                ..decision.clone()
            },
            RunReceipt {
                operation: RunOperation::Stop,
                ..decision.clone()
            },
            RunReceipt {
                commit: Id::nil(),
                ..decision.clone()
            },
            RunReceipt {
                cursor: Cursor {
                    epoch: Id::new_v4(),
                    ..decision.cursor.clone()
                },
                ..decision.clone()
            },
        ] {
            assert!(matches!(
                check(command, Some(changed)),
                Err(ExchangeError::Unknown(_))
            ));
        }
    }
    assert!(matches!(check(&send, None), Err(ExchangeError::Unknown(_))));
    check(&lookup, None).unwrap();
    let failed = RunReceipt {
        status: RunStatus::Failed,
        ..decision
    };
    assert!(matches!(
        check(&send, Some(failed.clone())),
        Err(ExchangeError::Unknown(_))
    ));
    check(&lookup, Some(failed)).unwrap();
}
