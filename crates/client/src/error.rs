use mcbtodo_protocol::{
    ProtocolError,
    workspace::{ExchangeError, Failure, FailureCode, FailureReason},
};

/// Safe to display without disclosing a path, credential, title or raw frame.
/// For writes the enclosing outcome determines whether a retry is safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    #[error("workspace service unavailable")]
    Unavailable,
    #[error("workspace request timed out")]
    Timeout,
    #[error("unsupported workspace protocol or capability")]
    Incompatible,
    #[error(
        "earlier SQLite format. Stop the old service and run `mcbtodo upgrade SOURCE NEW_ROOT` with a new directory"
    )]
    UpgradeRequired,
    #[error("invalid or closed workspace session")]
    Authentication,
    #[error("access denied in the selected scope")]
    PermissionDenied,
    #[error("{}", FailureCode::RootChanged)]
    RootChanged,
    #[error("the request belongs to another identity, scope or view")]
    ContextMismatch,
    #[error("workspace changed; refresh and review again")]
    Conflict,
    #[error("invalid request")]
    InvalidRequest,
    #[error("no visible receipt yet")]
    ReceiptUnavailable,
    #[error("workspace reply too large")]
    ReplyTooLarge,
    #[error("unverified workspace response")]
    InvalidResponse,
    #[error("the service declined the request")]
    Rejected,
    /// A more specific, safe business reason supplied by the decision maker.
    #[error("{0}")]
    Reason(#[source] FailureReason),
}

impl ClientError {
    pub fn reason(self) -> Option<FailureReason> {
        match self {
            Self::Reason(reason) => Some(reason),
            _ => None,
        }
    }

    /// A category for presentation. Only a definite rejection establishes
    /// that a write did not happen.
    pub fn is_conflict(self) -> bool {
        matches!(self, Self::Conflict)
            || self
                .reason()
                .is_some_and(|r| r.code() == FailureCode::Conflict)
    }

    /// Stable category for adapters. Use reason() for more precise dispatch.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reason(reason) => Self::code(reason.code()).as_str(),
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::Incompatible => "incompatible",
            Self::UpgradeRequired => "upgrade_required",
            Self::Authentication => "authentication",
            Self::PermissionDenied => "permission_denied",
            Self::RootChanged => "root_changed",
            Self::ContextMismatch => "context_mismatch",
            Self::Conflict => "conflict",
            Self::InvalidRequest => "invalid_request",
            Self::ReceiptUnavailable => "receipt_unavailable",
            Self::ReplyTooLarge => "reply_too_large",
            Self::InvalidResponse => "invalid_response",
            Self::Rejected => "rejected",
        }
    }

    #[cfg(all(any(unix, windows), feature = "interactive"))]
    pub(crate) fn failure_code(self) -> Option<FailureCode> {
        Some(match self {
            Self::Reason(reason) => reason.code(),
            Self::Unavailable => FailureCode::Unavailable,
            Self::Incompatible => FailureCode::UnsupportedVersion,
            Self::Authentication => FailureCode::Authentication,
            Self::PermissionDenied => FailureCode::PermissionDenied,
            Self::RootChanged => FailureCode::RootChanged,
            Self::Conflict => FailureCode::Conflict,
            Self::InvalidRequest => FailureCode::InvalidRequest,
            Self::ReceiptUnavailable => FailureCode::ReceiptUnavailable,
            Self::ReplyTooLarge => FailureCode::ReplyTooLarge,
            Self::Rejected => FailureCode::Rejected,
            Self::UpgradeRequired
            | Self::ContextMismatch
            | Self::Timeout
            | Self::InvalidResponse => return None,
        })
    }

    pub(crate) fn failure(failure: &Failure) -> Self {
        failure
            .reason
            .map_or_else(|| Self::code(failure.code), Self::Reason)
    }

    pub(crate) fn code(code: FailureCode) -> Self {
        match code {
            FailureCode::Authentication => Self::Authentication,
            FailureCode::PermissionDenied => Self::PermissionDenied,
            FailureCode::RootChanged => Self::RootChanged,
            FailureCode::Conflict => Self::Conflict,
            FailureCode::InvalidRequest => Self::InvalidRequest,
            FailureCode::UnsupportedVersion => Self::Incompatible,
            FailureCode::Unavailable => Self::Unavailable,
            FailureCode::ReplyTooLarge => Self::ReplyTooLarge,
            FailureCode::Rejected => Self::Rejected,
            FailureCode::ReceiptUnavailable => Self::ReceiptUnavailable,
        }
    }

    pub(crate) fn protocol(error: ProtocolError) -> Self {
        Self::from_protocol(&error)
    }

    pub(crate) fn from_protocol(error: &ProtocolError) -> Self {
        use std::io::ErrorKind;
        match error {
            ProtocolError::Io(e)
                if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
            {
                Self::Timeout
            }
            ProtocolError::Io(e) if e.kind() == ErrorKind::PermissionDenied => {
                Self::PermissionDenied
            }
            ProtocolError::Io(_) => Self::Unavailable,
            ProtocolError::UnsupportedVersion(_) | ProtocolError::UnsupportedContract => {
                Self::Incompatible
            }
            ProtocolError::MissingDaemonCredential => Self::Authentication,
            ProtocolError::WorkspaceFailure(failure) => Self::failure(failure),
            ProtocolError::FrameSize(_) => Self::ReplyTooLarge,
            _ => Self::InvalidResponse,
        }
    }

    pub(crate) fn exchange(error: ExchangeError) -> Self {
        match error {
            ExchangeError::NotSent(e) | ExchangeError::Unknown(e) => Self::protocol(e),
            ExchangeError::Rejected(failure) => Self::failure(&failure),
        }
    }
}
