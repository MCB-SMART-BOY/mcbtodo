//! Interactive terminal client for mcbtodo.

pub mod proposal;
mod tui;

pub use tui::{TuiStart, repair_config, run};
