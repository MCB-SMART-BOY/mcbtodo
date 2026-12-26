use mcbtodo_protocol::{
    ProtocolError,
    workspace::{ExchangeError, FailureCode},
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
}

impl ClientError {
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
}

impl ClientError {
    pub(crate) fn protocol(error: ProtocolError) -> Self {
        use std::io::ErrorKind;
        match error {
            ProtocolError::Io(e)
                if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
            {
                Self::Timeout
            }
            ProtocolError::Io(_) => Self::Unavailable,
            ProtocolError::UnsupportedVersion(_) | ProtocolError::UnsupportedContract => {
                Self::Incompatible
            }
            ProtocolError::MissingDaemonCredential => Self::Authentication,
            ProtocolError::WorkspaceFailure(failure) => Self::code(failure.code),
            ProtocolError::FrameSize(_) => Self::ReplyTooLarge,
            _ => Self::InvalidResponse,
        }
    }
}
impl ClientError {
    pub(crate) fn exchange(error: ExchangeError) -> Self {
        match error {
            ExchangeError::NotSent(e) | ExchangeError::Unknown(e) => Self::protocol(e),
            ExchangeError::Rejected(failure) => Self::code(failure.code),
        }
    }
}
