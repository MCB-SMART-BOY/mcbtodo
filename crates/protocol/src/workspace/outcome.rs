//! Operation-specific response validation shared by the SDK and workspace transports.
use super::{Command, Id, ProtocolError};
use super::{Cursor, Reply};
pub use mcbtodo_domain::workspace::service::FailureCode;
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
/// Classification and SDK messages use the code, never the private diagnostic.
#[derive(Error, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[error("{code}")]
pub struct Failure {
    pub code: FailureCode,
    pub request_id: Option<Id>,
    decision: Decision,
    detail: String,
}

impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Failure")
            .field("code", &self.code)
            .field("request_id", &self.request_id)
            .field("decision", &self.decision)
            .finish_non_exhaustive()
    }
}

impl Failure {
    pub fn rejected(code: FailureCode, request_id: Option<Id>, detail: impl Into<String>) -> Self {
        Self {
            code,
            request_id,
            decision: Decision::Rejected,
            detail: detail.into(),
        }
    }

    pub fn unknown(code: FailureCode, request_id: Option<Id>, detail: impl Into<String>) -> Self {
        Self {
            code,
            request_id,
            decision: Decision::Unknown,
            detail: detail.into(),
        }
    }

    /// Preserve the decision and retry key without exposing host diagnostics.
    pub fn redacted(mut self) -> Self {
        self.detail = self.code.to_string();
        self
    }

    /// Only for failures while reading/authenticating the incoming request.
    pub fn admission(error: ProtocolError) -> Self {
        let code = match error {
            ProtocolError::WorkspaceFailure(failure) => return failure,
            ProtocolError::UnsupportedVersion(_) => FailureCode::UnsupportedVersion,
            _ => FailureCode::InvalidRequest,
        };
        Self::rejected(code, None, error.to_string())
    }
}

fn inner(command: &Command) -> &Command {
    match command {
        Command::Scoped { operation, .. } => operation.as_ref(),
        _ => command,
    }
}

pub fn request_id(command: &Command) -> Option<Id> {
    match inner(command) {
        Command::Work(req) | Command::Apply(req) | Command::Daily { request: req, .. } => {
            Some(req.request_id)
        }
        Command::Manage { request_id, .. } | Command::Receipt { request_id } => Some(*request_id),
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
        if failure.request_id != expected {
            ExchangeError::Unknown(ProtocolError::Workspace("unrelated rejection".into()))
        } else if failure.decision == Decision::Rejected
            && failure.code != FailureCode::ReplyTooLarge
        {
            ExchangeError::Rejected(failure)
        } else {
            ExchangeError::Unknown(failure.into())
        }
    })?;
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
    if let Some(id) = expected
        && !matches!(&reply, Reply::Receipt(r) if r.request_id == id && matches_target(&r.cursor))
    {
        return Err(ExchangeError::Unknown(ProtocolError::Workspace(
            "unexpected receipt".into(),
        )));
    }
    Ok(reply)
}

impl ExchangeError {
    /// Report ambiguous writes with the relevant receipt or review instructions.
    pub fn into_protocol_error(self, command: &Command) -> ProtocolError {
        let error = match self {
            Self::NotSent(error) => return error,
            // Setup must distinguish a responding owner on another root from
            // a missing listener, without inspecting its diagnostic text.
            Self::Rejected(failure) if failure.code == FailureCode::RootChanged => {
                return failure.into();
            }
            Self::Rejected(failure) => return ProtocolError::Workspace(failure.detail),
            Self::Unknown(ProtocolError::WorkspaceFailure(failure)) => {
                ProtocolError::Workspace(failure.detail)
            }
            Self::Unknown(error) => error,
        };
        use mcbtodo_domain::{planning::PlanRequest, workspace::access::Admin};
        match inner(command) {
            Command::Receipt { .. }
            | Command::Daily { preview: true, .. }
            | Command::Admin(
                Admin::ScopeAccess
                | Admin::Roster { .. }
                | Admin::Users
                | Admin::Sessions
                | Admin::Grants
                | Admin::Audit { .. },
            ) => error,
            Command::Plan { request, .. }
                if !matches!(
                    request,
                    PlanRequest::Show { .. } | PlanRequest::List | PlanRequest::Workbench { .. }
                ) =>
            {
                ProtocolError::OutcomeUnknown(format!(
                    "{error}. Check plan list and show before retrying"
                ))
            }
            Command::Admin(_) | Command::AdminAt { .. } => ProtocolError::OutcomeUnknown(format!(
                "{error}. Inspect grants, users or audit before retrying"
            )),
            _ => match request_id(command) {
                Some(id) => ProtocolError::OutcomeUnknown(format!(
                    "{error}. Check receipt {id} or retry the identical request"
                )),
                None => error,
            },
        }
    }
}
