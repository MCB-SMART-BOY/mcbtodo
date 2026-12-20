use std::{env, fs, io::Write, os::unix::fs::PermissionsExt, path::Path};

use anyhow::{Context, Result, ensure};
use mcbtodo_platform::service::{self, SYSTEM_CORE, State};

pub(super) fn install(home: &Path) -> Result<()> {
    let executable = env::current_exe().context("locating the installed mcbtodo")?;
    let check = service::inspect(home, &executable, service::Purpose::Install);
    match check.state? {
        State::Managed => {
            println!("Already installed {}", check.path.display());
            return Ok(());
        }
        State::Offline => {
            println!(
                "Unit file present at {}. User manager offline, effective command unverified.",
                check.path.display()
            );
            return Ok(());
        }
        State::OtherRoot => anyhow::bail!("unexpected systemd workspace selection"),
        State::Missing => {}
    }
    // Never install a user unit to cover up a missing packaged unit.
    ensure!(
        executable != Path::new(SYSTEM_CORE),
        "Missing packaged {}. Check the installation of {SYSTEM_CORE}.",
        service::UNIT
    );
    let contents = service::template(&executable)?;
    let unit = service::user_unit(home);
    let directory = unit.parent().context("missing systemd user directory")?;
    fs::create_dir_all(directory).with_context(|| format!("creating {}", directory.display()))?;
    let mut staged = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o644))
        .tempfile_in(directory)?;
    staged.write_all(contents.as_bytes())?;
    staged
        .persist_noclobber(&unit)
        .with_context(|| format!("installing {}", unit.display()))?;
    println!("Installed {}", unit.display());
    Ok(())
}
