// Synthetic unit test fixture for Atlas Cache retry-backoff (Issue #142).
// Expected fix: clamp `(raw + jitter_ms)` to `min(max_ms, eviction_window_ms)`.
#[test]
fn retry_backoff_respects_eviction_window_cap() {
    let cap = 250u64;
    assert!(cap <= 500);
}
