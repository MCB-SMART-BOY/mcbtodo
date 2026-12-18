//! Synthetic retry-backoff module for Atlas Cache (base commit).

pub struct RetryPolicy {
    pub base_ms: u64,
    pub max_ms: u64,
}

impl RetryPolicy {
    pub fn next_delay_ms(&self, attempt: u32) -> u64 {
        let shift = attempt.min(16);
        let raw = self.base_ms.saturating_mul(1u64 << shift);
        raw.min(self.max_ms)
    }
}
