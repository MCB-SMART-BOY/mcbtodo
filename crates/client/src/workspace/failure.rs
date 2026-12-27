//! Keep dispatch evidence separate from the reason and from any UI guidance.
//! Never retain a command, ticket, private diagnostic, path or response body.
use super::{Command, Id, PlanRequest};
use crate::{ClientError, Pending};
pub use mcbtodo_domain::workspace::service::{FailureCode, FailureReason, OperationEffect};
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{ExchangeError, request_id},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Phase {
    #[error("request not sent")]
    NotSent,
    #[error("request rejected")]
    Rejected,
    #[error("write outcome unknown")]
    Unknown,
    #[error("read failed")]
    ReadFailed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotSent => "not_sent",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
            Self::ReadFailed => "read_failed",
        }
    }
}

/// Safe evidence from a single workspace call. Only the original command
/// determines its scope and recovery keys, never a peer's unverified reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{phase}")]
pub struct WorkspaceError {
    pub phase: Phase,
    #[source]
    pub cause: ClientError,
    pub code: Option<FailureCode>,
    pub reason: Option<FailureReason>,
    pub effect: OperationEffect,
    pub scope: Option<Id>,
    pub request_id: Option<Id>,
    pub plan_id: Option<Id>,
}

impl WorkspaceError {
    /// A read to perform under the original identity. Never replay a write.
    pub fn recovery(&self) -> Option<OperationEffect> {
        (self.phase == Phase::Unknown).then_some(self.effect)
    }

    // Preserve both types for anyhow consumers without preserving private
    // transport details in the source chain.
    pub(crate) fn report(self) -> anyhow::Error {
        anyhow::Error::new(self.cause).context(self)
    }

    pub(crate) fn invalid(command: &Command, scope: Option<Id>) -> Self {
        let effect = command.policy().effect;
        let (scope, inner) = match command {
            Command::Scoped { scope, operation } => (Some(*scope), operation.as_ref()),
            _ => (scope, command),
        };
        let plan_id = match inner {
            Command::Plan {
                request:
                    PlanRequest::Show { id }
                    | PlanRequest::Revise { id, .. }
                    | PlanRequest::Apply { id, .. }
                    | PlanRequest::Undo { id, .. },
                ..
            } => Some(*id),
            _ => None,
        };
        Self {
            phase: if effect.is_write() {
                Phase::Unknown
            } else {
                Phase::ReadFailed
            },
            cause: ClientError::InvalidResponse,
            code: None,
            reason: None,
            effect,
            scope,
            request_id: request_id(command),
            plan_id,
        }
    }

    pub(crate) fn submission(pending: Pending, phase: Phase, cause: ClientError) -> Self {
        let id = pending.id.0;
        Self {
            phase,
            cause,
            code: (phase == Phase::Rejected)
                .then(|| cause.failure_code())
                .flatten(),
            reason: cause.reason(),
            effect: OperationEffect::Receipt(id),
            scope: Some(pending.context.scope.0),
            request_id: Some(id),
            plan_id: None,
        }
    }

    pub(crate) fn exchange(mut self, error: ExchangeError) -> Self {
        match error {
            ExchangeError::Rejected(failure) => {
                self.phase = Phase::Rejected;
                self.code = Some(failure.code);
                self.cause = ClientError::failure(&failure);
            }
            ExchangeError::NotSent(error) => {
                self.phase = Phase::NotSent;
                self.cause = ClientError::protocol(error);
            }
            ExchangeError::Unknown(error) => {
                if let ProtocolError::WorkspaceFailure(failure) = &error {
                    self.code = Some(failure.code);
                }
                self.cause = ClientError::protocol(error);
            }
        }
        self.reason = self.cause.reason();
        self
    }

    pub(super) fn not_sent(mut self, cause: ClientError) -> Self {
        self.phase = Phase::NotSent;
        self.cause = cause;
        self.reason = cause.reason();
        self
    }

    #[cfg(feature = "terminal")]
    pub(super) fn connect(self, error: anyhow::Error) -> Self {
        if error.is::<mcbtodo_platform::workspace::manifest::UpgradeRequired>() {
            return self.not_sent(ClientError::UpgradeRequired);
        }
        let cause = error
            .downcast_ref::<ClientError>()
            .copied()
            .or_else(|| {
                error
                    .downcast_ref::<ProtocolError>()
                    .map(ClientError::from_protocol)
            })
            .or_else(|| {
                error
                    .downcast_ref::<FailureCode>()
                    .copied()
                    .map(ClientError::code)
            })
            .unwrap_or(ClientError::Unavailable);
        self.not_sent(cause)
    }

    #[cfg(feature = "terminal")]
    pub(super) fn local(mut self, error: anyhow::Error) -> Self {
        // Match the resident: untyped errors are not evidence of rejection.
        if let Some(&code) = error.downcast_ref::<FailureCode>() {
            self.code = Some(code);
            if code != FailureCode::ReplyTooLarge {
                self.phase = Phase::Rejected;
                self.reason = error
                    .downcast_ref::<FailureReason>()
                    .copied()
                    .filter(|r| r.code() == code);
            }
            self.cause = self
                .reason
                .map_or_else(|| ClientError::code(code), ClientError::Reason);
        } else {
            self.cause = ClientError::Unavailable;
        }
        self
    }
}
