#[cfg(target_os = "linux")]
mod dependencies;
#[cfg(target_os = "linux")]
mod publication;
#[cfg(target_os = "linux")]
mod workloads;
#[cfg(target_os = "linux")]
mod workspace;

fn main() -> anyhow::Result<()> {
    // Cargo also launches custom harnesses under test --all-targets.
    if matches!(
        std::env::args().nth(1).as_deref(),
        None | Some("--test" | "--bench")
    ) {
        eprintln!("Use cargo xtask bench --list to select one release workload");
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    return workloads::dispatch();
    #[cfg(not(target_os = "linux"))]
    anyhow::bail!("runtime measurements require Linux file notifications")
}
