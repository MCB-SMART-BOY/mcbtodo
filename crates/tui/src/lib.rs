//! Interactive terminal client for mcbtodo.

pub mod proposal;
mod tui;
#[cfg(target_os = "linux")]
pub use tui::choose_workspace;

pub use tui::{TuiOptions, TuiStart, repair_config, run, run_with_options, validate_keymap};
#[cfg(unix)]
pub use tui::{run_week, run_workspace, run_workspace_with_options};
