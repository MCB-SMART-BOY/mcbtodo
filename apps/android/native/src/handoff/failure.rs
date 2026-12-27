//! Local causes stay on the Rust error chain. Only these pairs cross the
//! Activity boundary, never an exception, journal, identifier or path.
use super::*;
use std::{fmt, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    InvalidRequest,
    SetupBusy,
    SetupUnreadable,
    LedgerUnreadable,
    Pending,
    WorkspaceChanged,
    OwnerUnavailable,
    OwnerBusy,
    Poisoned,
    RecoveryRequired,
    IdentityDenied,
    IdentityUnavailable,
    Snapshot,
    VerifyBusy,
    WrongInstallation,
    Verification,
    Archive,
    Publish,
    Sync,
    Migration,
    Internal,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Failure {}

impl Failure {
    fn reply(self) -> Value {
        use Failure::*;
        let (code, stage) = match self {
            InvalidRequest => ("invalid_request", "request"),
            SetupBusy => ("busy", "setup"),
            SetupUnreadable => ("state_unreadable", "setup"),
            LedgerUnreadable => ("state_unreadable", "ledger"),
            Pending => ("pending", "ledger"),
            WorkspaceChanged => ("workspace_changed", "setup"),
            OwnerUnavailable => ("owner_unavailable", "owner"),
            OwnerBusy => ("busy", "owner"),
            Poisoned => ("poisoned", "owner"),
            RecoveryRequired => ("recovery_required", "owner"),
            IdentityDenied => ("identity_denied", "identity"),
            IdentityUnavailable => ("identity_unavailable", "identity"),
            Snapshot => ("snapshot_failed", "snapshot"),
            VerifyBusy => ("busy", "verify"),
            WrongInstallation => ("workspace_changed", "verify"),
            Verification => ("verification_failed", "verify"),
            Archive => ("archive_failed", "archive"),
            Publish => ("publish_failed", "publish"),
            Sync => ("sync_failed", "sync"),
            Migration => ("migration_failed", "migration"),
            Internal => ("internal", "handoff"),
        };
        json!({"ok":false,"code":code,"stage":stage})
    }
}

#[derive(Debug)]
struct Cleanup(io::Error);

impl fmt::Display for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "private cleanup ({:?})", self.0.kind())
    }
}

fn warn(mut reply: Value) -> Value {
    reply["warning"] = json!("private_cleanup");
    reply
}

// The owner's cold copy and the verification scratch directory can both
// require cleanup. Neither a failure nor a receipt may be replaced by it.
pub(super) fn finish(result: Result<Value>, cleanup: io::Result<()>) -> Result<Value> {
    match cleanup {
        Ok(()) => result,
        Err(error) => result.map(warn).context(Cleanup(error)),
    }
}

pub(super) fn reply(error: anyhow::Error) -> Value {
    let reply = error
        .downcast_ref::<Failure>()
        .copied()
        .unwrap_or(Failure::Internal)
        .reply();
    if error.is::<Cleanup>() {
        warn(reply)
    } else {
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_cleanup_preserves_receipt_or_first_failure_and_its_source() {
        let denied = || {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "private path",
            ))
        };
        let receipt = json!({"ok":true,"count":3,"sha256":"digest"});
        let saved = finish(Ok(receipt), denied()).unwrap();
        assert_eq!(
            saved,
            json!({"ok":true,"count":3,"sha256":"digest","warning":"private_cleanup"})
        );

        let cause = io::Error::new(io::ErrorKind::StorageFull, "private request");
        let error = finish(Err(cause).context(Failure::Archive), denied()).unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::StorageFull
        );
        assert_eq!(
            reply(error),
            json!({"ok":false,"stage":"archive","code":"archive_failed","warning":"private_cleanup"})
        );
    }
}
