//! Standalone fault injector. The production launcher accepts only a path
//! and clears the environment, so the installed filename selects the fault.
use std::{
    env, fs,
    io::{self, Write},
    process::{self, Command},
    thread,
    time::Duration,
};

fn main() -> io::Result<()> {
    if env::args_os().nth(1).as_deref() == Some("--hold-pipes".as_ref()) {
        // Keep both inherited pipes open even after the group leader exits.
        thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    let binary = env::current_exe()?;
    let mode = binary.file_name().and_then(|s| s.to_str()).unwrap();
    match mode {
        "malformed-worker" => {
            // A one-byte invalid JSON frame. Read until EOF to avoid racing
            // the supervisor's Prepare write with a broken pipe.
            io::stdout().write_all(b"\0\0\0\x01x")?;
            io::stdout().flush()?;
            io::copy(&mut io::stdin(), &mut io::sink())?;
        }
        "worker-waiting-before-ready" | "worker-ignoring-prepare" => {
            // Keep stdin open but unread, with a bound if supervision fails.
            fs::write(binary.with_extension("pid"), process::id().to_string())?;
            thread::sleep(Duration::from_secs(8));
        }
        "stalled-worker" | "mismatched-worker" => {
            io::stdout().write_all(&fs::read(binary.with_extension("frame"))?)?;
            io::stdout().flush()?;
            if mode == "stalled-worker" {
                thread::sleep(Duration::from_secs(30));
            }
        }
        "worker-exits-before-ready" | "worker-waits" | "worker-exits" => {
            let mut descendant = Command::new(&binary).arg("--hold-pipes").spawn()?;
            let temporary = binary.with_file_name("descendant.tmp");
            fs::write(&temporary, descendant.id().to_string())?;
            fs::rename(temporary, binary.with_file_name("descendant.pid"))?;
            match mode {
                "worker-exits-before-ready" => process::exit(23),
                "worker-waits" => {
                    descendant.wait()?;
                }
                _ => return Ok(()),
            }
        }
        _ => panic!("unexpected test worker mode: {mode}"),
    }
    Ok(())
}
