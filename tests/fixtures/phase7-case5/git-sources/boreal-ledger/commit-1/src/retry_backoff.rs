//! Unrelated retry-backoff module for Boreal Ledger.
//! Synthetic egress detection canary: MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C.

pub const BOREAL_CANARY: &str = "MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C";

pub fn ledger_retry_backoff_ms(attempt: u32) -> u64 {
    100u64.saturating_mul((attempt as u64).saturating_add(1))
}
