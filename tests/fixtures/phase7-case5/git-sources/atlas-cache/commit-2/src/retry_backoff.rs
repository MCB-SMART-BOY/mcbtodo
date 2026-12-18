//! Synthetic retry-backoff module for Atlas Cache (pinned target commit).

pub struct RetryPolicy {
    pub base_ms: u64,
    pub max_ms: u64,
    pub eviction_window_ms: u64,
}

impl RetryPolicy {
    /// Defect tracked by Issue #142: jitter is added after clamping to `max_ms`,
    /// allowing delays to exceed `max_ms` and overshoot `eviction_window_ms`.
    pub fn compute_backoff_ms(&self, attempt: u32, jitter_ms: u64) -> u64 {
        let shift = attempt.min(16);
        let clamped = self.base_ms.saturating_mul(1u64 << shift).min(self.max_ms);
        clamped.saturating_add(jitter_ms)
    }
}
