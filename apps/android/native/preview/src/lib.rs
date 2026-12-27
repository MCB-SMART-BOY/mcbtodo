//! Export-only Android preview. Original workspaces and journals stay in place.
#[cfg(target_os = "android")]
mod activity;
#[cfg(any(test, target_os = "android"))]
mod flow;
pub mod transfer;
