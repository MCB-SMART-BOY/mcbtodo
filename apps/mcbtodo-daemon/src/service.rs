use std::{
    env, fs,
    io::{ErrorKind, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

const UNIT_NAME: &str = "mcbtodo-daemon.service";
const UNIT_TEMPLATE: &str = include_str!("../assets/mcbtodo-daemon.service");
const SYSTEM_DAEMON: &str = "/usr/bin/mcbtodo-daemon";
const SYSTEM_UNIT: &str = "/usr/lib/systemd/user/mcbtodo-daemon.service";

pub(super) fn install(home: &Path) -> Result<()> {
    let executable = env::current_exe().context("locating the installed mcbtodo-daemon")?;
    let executable = executable
        .to_str()
        .context("use a UTF-8 Cargo installation path for the systemd service")?;
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    install_in(
        executable,
        &config_home.join("systemd/user"),
        Path::new(SYSTEM_UNIT),
    )
}

fn install_in(executable: &str, directory: &Path, system_unit: &Path) -> Result<()> {
    ensure!(
        !executable.chars().any(char::is_control),
        "the daemon executable path contains a control character"
    );
    // ExecStart is parsed by systemd. Quote the executable as one argument and
    // escape specifiers so a literal percent in a Cargo root stays a percent.
    let escaped = executable
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    let contents = UNIT_TEMPLATE.replace(SYSTEM_DAEMON, &format!("\"{escaped}\""));

    let unit = directory.join(UNIT_NAME);
    match fs::symlink_metadata(&unit) {
        Ok(meta) => {
            // Preserve custom units and masks. Repeating a successful install
            // must not replace the user's file, even if it is byte-identical.
            let matches = meta.is_file()
                && meta.len() <= contents.len() as u64
                && fs::read(&unit).is_ok_and(|bytes| {
                    bytes == contents.as_bytes()
                        || (executable == SYSTEM_DAEMON && bytes == UNIT_TEMPLATE.as_bytes())
                });
            ensure!(
                matches,
                "{} already exists. Expected {executable}. Inspect it with systemctl --user cat {UNIT_NAME} before switching installations.",
                unit.display()
            );
            println!("Already installed {}", unit.display());
            return Ok(());
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("checking {}", unit.display())),
    }

    // A per-user copy would take priority over future package updates.
    if executable == SYSTEM_DAEMON {
        ensure!(
            fs::read(system_unit).is_ok_and(|bytes| bytes == UNIT_TEMPLATE.as_bytes()),
            "Missing or different {SYSTEM_UNIT}. Check the installation of {executable}."
        );
        println!("Already installed {SYSTEM_UNIT}");
        return Ok(());
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_daemon_does_not_shadow_or_replace_units() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let user = tmp.path().join("user");
        let vendor = tmp.path().join(UNIT_NAME);
        let install = || install_in(SYSTEM_DAEMON, &user, &vendor);
        assert!(install().is_err());
        fs::write(&vendor, "ExecStart=/old/mcbtodo-daemon\n")?;
        assert!(install().is_err());
        fs::write(&vendor, UNIT_TEMPLATE)?;
        install()?;
        assert!(!user.exists());
        fs::create_dir(&user)?;
        fs::write(user.join(UNIT_NAME), "ExecStart=/custom/mcbtodo-daemon\n")?;
        assert!(install().is_err());
        assert_eq!(
            fs::read_to_string(user.join(UNIT_NAME))?,
            "ExecStart=/custom/mcbtodo-daemon\n"
        );
        Ok(())
    }
}
