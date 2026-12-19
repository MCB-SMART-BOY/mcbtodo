//! Interactive terminal client for mcbtodo.

pub mod proposal;
mod tui;

#[cfg(unix)]
pub use tui::run_workspace;
pub use tui::{TuiStart, repair_config, run, validate_keymap};
