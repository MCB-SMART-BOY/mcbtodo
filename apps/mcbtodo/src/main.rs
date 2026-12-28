#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
compile_error!("The mcbtodo CLI requires Apple Silicon and macOS 27.0 or later on Mac.");

#[cfg(any(windows, target_os = "macos"))]
mod attached;
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut args = std::env::args_os().skip(1);
        if args
            .next()
            .is_some_and(|arg| arg == "--internal-workspace-owner")
        {
            let (Some(root), None) = (args.next(), args.next()) else {
                return ExitCode::FAILURE;
            };
            return match attached::run(std::path::Path::new(&root)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("workspace owner: {err:#}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    // Dispatch before CLI setup. In the sandbox even an error printed to
    // stderr would write into the private binary model stream.
    #[cfg(target_os = "linux")]
    {
        let mut args = std::env::args_os().skip(1);
        match args.next().as_deref() {
            Some(role) if role == "--background-worker" => {
                return if args.next().is_none()
                    && mcbtodo_client::desk::Desk::background_worker().is_ok()
                {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }
            Some(role) if role == "--internal-codex-session" => {
                return match (args.next(), args.next()) {
                    (Some(ms), None)
                        if ms.to_str().is_some_and(mcbtodo_worker::isolated_session) =>
                    {
                        ExitCode::SUCCESS
                    }
                    _ => ExitCode::FAILURE,
                };
            }
            Some(role) if role == "--internal-worker" => {
                if args.next().is_some() {
                    return ExitCode::FAILURE;
                }
                return match mcbtodo_worker::run() {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("worker: {error:#}");
                        ExitCode::FAILURE
                    }
                };
            }
            _ => {}
        }
    }
    mcbtodo::main()
}
