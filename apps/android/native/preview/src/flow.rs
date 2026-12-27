//! Persist only presentation state. A URI, permission or unconfirmed result must
//! never be replayed on process recreation.
use crate::transfer::{Cleanup, Verified};
use serde::{Deserialize, Serialize};

pub const REQUEST: i32 = 4103;
pub const MAX_SAVED: usize = 512;

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flow {
    #[default]
    Idle,
    Picking,
    Cancelled,
    Unavailable,
    Writing,
    Failed,
    FailedCleanup,
    Done(Verified),
}

impl Flow {
    pub fn restore(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::Idle;
        }
        if bytes.len() > MAX_SAVED {
            return Self::Failed;
        }
        match serde_json::from_slice(bytes) {
            Ok(Self::Writing) | Err(_) => Self::Failed,
            Ok(Self::Done(verified)) => Self::complete(Ok(verified)),
            Ok(other) => other,
        }
    }
    pub fn reattach(&mut self, saved: Self) {
        // A live worker owns the transfer. A result obtained after Android
        // saved the writing state wins over its conservative failure fallback.
        if *self == Self::Writing
            || (matches!(self, Self::Done(_) | Self::FailedCleanup) && saved == Self::Failed)
        {
            return;
        }
        *self = saved;
    }
    pub fn complete(summary: anyhow::Result<Verified>) -> Self {
        match summary {
            Ok(receipt)
                if receipt.digest.len() == 64
                    && receipt
                        .digest
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) =>
            {
                Self::Done(receipt)
            }
            Err(error) if error.is::<Cleanup>() => Self::FailedCleanup,
            _ => Self::Failed,
        }
    }
    pub fn begin(&mut self) -> bool {
        if matches!(self, Self::Picking | Self::Writing) {
            return false;
        }
        *self = Self::Picking;
        true
    }
    pub fn result(&mut self, request: i32, result: i32, granted: bool) -> bool {
        if request != REQUEST || *self != Self::Picking {
            return false;
        }
        *self = match result {
            0 => Self::Cancelled,
            -1 if granted => Self::Writing,
            _ => Self::Failed,
        };
        *self == Self::Writing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn null_result_or_cancel_never_starts_a_write() {
        let mut s = Flow::Idle;
        assert!(!s.result(REQUEST, -1, true));
        assert!(s.begin());
        assert!(!s.begin());
        assert!(!s.result(REQUEST + 1, -1, true));
        assert_eq!(s, Flow::Picking);
        assert!(!s.result(REQUEST, 0, true));
        assert_eq!(s, Flow::Cancelled);
        for (code, granted) in [(-1, false), (1, true), (42, false)] {
            assert!(s.begin());
            assert!(!s.result(REQUEST, code, granted));
            assert_eq!(s, Flow::Failed);
        }
    }
    #[test]
    fn rotation_keeps_a_live_worker_and_discards_obsolete_receipts() {
        let mut live = Flow::Writing;
        live.reattach(Flow::Failed);
        assert_eq!(live, Flow::Writing);
        let done = Flow::complete(Ok(Verified {
            count: 2,
            digest: "a".repeat(64),
            cleanup_failed: false,
        }));
        let mut completed = done.clone();
        completed.reattach(Flow::restore(&serde_json::to_vec(&Flow::Writing).unwrap()));
        assert_eq!(completed, done);
        completed.reattach(Flow::Picking);
        assert_eq!(completed, Flow::Picking);
        assert!(completed.result(REQUEST, -1, true));
        let mut reopened = done;
        reopened.reattach(Flow::Idle);
        assert_eq!(reopened, Flow::Idle);
    }

    #[test]
    fn saved_state_never_replays_writes() {
        let mut s = Flow::restore(&serde_json::to_vec(&Flow::Picking).unwrap());
        assert!(s.result(REQUEST, -1, true));
        assert!(!s.result(REQUEST, -1, true));
        assert!(!s.begin());
        assert_eq!(
            Flow::restore(&serde_json::to_vec(&s).unwrap()),
            Flow::Failed
        );
        assert_eq!(Flow::restore(&[]), Flow::Idle);
        assert_eq!(Flow::restore(b"invalid"), Flow::Failed);
        assert_eq!(Flow::restore(&[1; MAX_SAVED + 1]), Flow::Failed);
        let receipt = |digest| {
            Ok(Verified {
                count: 4,
                digest,
                cleanup_failed: true,
            })
        };
        assert_eq!(Flow::complete(receipt("no".to_owned())), Flow::Failed);
        let done = Flow::complete(receipt("a".repeat(64)));
        assert!(matches!(
            done,
            Flow::Done(Verified {
                cleanup_failed: true,
                ..
            })
        ));
        assert_eq!(Flow::restore(&serde_json::to_vec(&done).unwrap()), done);
        let mut again = Flow::Unavailable;
        assert!(again.begin());
    }
}
