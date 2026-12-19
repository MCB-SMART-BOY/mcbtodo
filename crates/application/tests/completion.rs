//! Small deterministic cases run on every change. The same operations and
//! postconditions are exercised at larger sizes in the runtime benchmark.
#![cfg(all(feature = "meros-graph", target_os = "linux"))]
mod support;
use anyhow::Result;

#[test]
fn completion_batch_oracle() -> Result<()> {
    support::case(65, 80, true, 0)?;
    support::case(8, 32, false, 0)
}

#[test]
fn completion_shared_patches() -> Result<()> {
    support::run_case(8, false, 0)?;
    support::run_case(8, true, 0)
}
