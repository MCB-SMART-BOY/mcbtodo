//! Installed under a different name per scenario to avoid shared environment state.
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process, thread,
    time::Duration,
};

fn main() -> io::Result<()> {
    let helper = env::current_exe()?;
    let mut args = env::args_os().skip(1);
    assert_eq!(args.next().unwrap(), "--app-name=mcbtodo");
    assert_eq!(args.next().unwrap(), "--");
    let title = args.next().unwrap().into_string().unwrap();
    let body = args.next().unwrap().into_string().unwrap();
    assert!(args.next().is_none());

    let log = helper.with_extension("log");
    let record = |path: PathBuf, line: &str| {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(file, "{line}")
    };
    match helper.file_name().unwrap().to_str().unwrap() {
        "notify-send" => {
            let home = PathBuf::from(env::var_os("HOME").unwrap());
            return record(home.join("deliveries"), &format!("{title}|{body}"));
        }
        "notify-body" => return record(log, &body),
        "notify-fail" => process::exit(7),
        "notify-timeout" => {}
        "notify-workflow" => {
            record(log, &format!("{title}|{body}"))?;
            if title != "Workflow failed" {
                return Ok(());
            }
        }
        name => panic!("unknown notification fixture {name}"),
    }

    fs::write(helper.with_extension("pid"), process::id().to_string())?;
    thread::sleep(Duration::from_secs(60));
    Ok(())
}
