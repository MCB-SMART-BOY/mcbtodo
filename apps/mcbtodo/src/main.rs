use std::process::ExitCode;

fn main() -> ExitCode {
    // Dispatch before CLI setup. In the sandbox even an error printed to
    // stderr would write into the private binary model stream.
    #[cfg(target_os = "linux")]
    {
        let mut args = std::env::args_os().skip(1);
        match args.next().as_deref() {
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
