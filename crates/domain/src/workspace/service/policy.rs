//! Static requirements of a native operation. Only the resident can authorize
//! it against the current session, grants, scope and reviewed facts.
use super::{Admin, Command, Id};
use crate::{planning::PlanRequest, workspace::access::Right};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationPolicy {
    pub access: AccessRequirement,
    pub effect: OperationEffect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessRequirement {
    /// Identity discovery requires a live caller, even with no grants.
    Authenticated,
    Scope(Right),
    /// A management credential backed by a current management grant.
    Management,
    /// Management on the whole root, without an explicit or session scope.
    RootManagement,
    Invalid(&'static str),
}

/// Possible durable effect and how to check it after an ambiguous exchange.
/// This does not predict whether an individual command will commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationEffect {
    ReadOnly,
    Receipt(Id),
    Plan,
    Administration,
}

impl OperationEffect {
    pub fn is_write(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }
}

impl Command {
    /// Classify the request as sent, consuming at most one scope wrapper.
    pub fn policy(&self) -> OperationPolicy {
        match self {
            Self::Scoped { operation, .. } => OperationPolicy::for_operation(operation, true),
            _ => OperationPolicy::for_operation(self, false),
        }
    }
}

impl OperationPolicy {
    /// The resident has removed the outer wrapper and resolved any implicit
    /// scope from a session. A second wrapper must never reopen scope selection.
    pub fn for_operation(operation: &Command, scoped: bool) -> Self {
        use AccessRequirement::*;
        use OperationEffect::*;

        let (access, effect) = match operation {
            Command::Scoped { .. } => (Invalid("cannot nest scope operations"), ReadOnly),
            Command::Capabilities | Command::Whoami => (Authenticated, ReadOnly),
            Command::ScopeNotes => (Scope(Right::Notes), ReadOnly),
            Command::Head
            | Command::ScopeMembers
            | Command::Query { .. }
            | Command::Resolve { .. }
            | Command::Board { .. }
            | Command::Week { .. }
            | Command::Environment { .. }
            | Command::Activity { .. }
            | Command::Scopes { .. }
            | Command::Receipt { .. } => (Scope(Right::Read), ReadOnly),
            Command::Show
            | Command::Resource { .. }
            | Command::Read { .. }
            | Command::Status
            | Command::Changes { .. } => (RootManagement, ReadOnly),
            Command::Manage { request_id, .. } => (Management, Receipt(*request_id)),
            Command::Apply(request) if !scoped => (RootManagement, Receipt(request.request_id)),
            Command::RunStatus { .. } | Command::RunReceipt { .. } => {
                (Scope(Right::Write), ReadOnly)
            }
            Command::SubmitRun { request_id, .. } => (Scope(Right::Write), Receipt(*request_id)),
            Command::Daily { preview: true, .. } => (Scope(Right::Write), ReadOnly),
            Command::Work(request) | Command::Apply(request) | Command::Daily { request, .. } => {
                (Scope(Right::Write), Receipt(request.request_id))
            }
            Command::Plan { request, .. } => match request {
                PlanRequest::List | PlanRequest::Show { .. } | PlanRequest::Workbench { .. } => {
                    (Scope(Right::Read), ReadOnly)
                }
                PlanRequest::Draft { .. } | PlanRequest::DraftFromNotes { .. } => {
                    (Scope(Right::Draft), Plan)
                }
                PlanRequest::Revise { .. }
                | PlanRequest::Apply { .. }
                | PlanRequest::Undo { .. } => (Scope(Right::Decide), Plan),
            },
            Command::Admin(admin)
            | Command::AdminAt {
                operation: admin, ..
            } => match admin {
                Admin::Grant { .. } | Admin::Revoke { .. } => {
                    (Scope(Right::Delegate), Administration)
                }
                Admin::EditRoster(_) => (Management, Administration),
                // Even an invalid reviewed edit retains the conservative
                // recovery advice until a matching rejection is received.
                _ if matches!(operation, Command::AdminAt { .. }) => (
                    Invalid("expected a grant, revocation or roster change"),
                    Administration,
                ),
                Admin::Grants | Admin::ScopeAccess => (Scope(Right::Read), ReadOnly),
                Admin::Sessions | Admin::Users | Admin::Roster { .. } | Admin::Audit { .. } => {
                    (Management, ReadOnly)
                }
                Admin::Open { .. }
                | Admin::Close { .. }
                | Admin::OpenManagement { .. }
                | Admin::AddUser { .. } => (Management, Administration),
            },
        };
        Self { access, effect }
    }
}
