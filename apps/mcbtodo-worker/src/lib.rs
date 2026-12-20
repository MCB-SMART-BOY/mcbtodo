//! Process entry points for one supervised Linux workflow attempt.
#![cfg(target_os = "linux")]

mod linux;

pub fn run() -> anyhow::Result<()> {
    linux::run()
}

/// FD 2 is the private model stream until the isolated relay takes it over.
/// No diagnostics, even for invalid arguments.
pub fn isolated_session(timeout: &str) -> bool {
    mcbtodo_execution::codex_host::run_isolated_session(timeout).is_ok()
}
