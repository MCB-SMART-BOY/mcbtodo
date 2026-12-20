use std::{
    env, fs,
    io::{ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rustix::fs::{Mode, OFlags, open};

const UNIT_NAME: &str = "mcbtodo-daemon.service";
const UNIT_TEMPLATE: &str = include_str!("../assets/mcbtodo-daemon.service");
const SYSTEM_CORE: &str = "/usr/bin/mcbtodo";
const SYSTEM_UNIT: &str = "/usr/lib/systemd/user/mcbtodo-daemon.service";

pub(super) fn install(home: &Path) -> Result<()> {
    let executable = env::current_exe().context("locating the installed mcbtodo")?;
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

fn user_unit(executable: &str) -> Result<String> {
    ensure!(
        Path::new(executable).is_absolute() && !executable.chars().any(char::is_control),
        "the mcbtodo executable path must be absolute and contain no control characters"
    );
    // ExecStart is parsed by systemd. Quote the executable as one argument and
    // escape specifiers so a literal percent in a Cargo root stays a percent.
    let escaped = executable
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    Ok(UNIT_TEMPLATE.replace(SYSTEM_CORE, &format!("\"{escaped}\"")))
}

// Keep doctor passive, including for masks, symlinks and special files.
fn same_contents(unit: &Path, expected: &str) -> bool {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let len = expected.len() as u64;
    fs::symlink_metadata(unit).is_ok_and(|meta| meta.is_file() && meta.len() == len)
        && open(unit, flags, Mode::empty()).is_ok_and(|fd| {
            let mut bytes = Vec::new();
            fs::File::from(fd)
                .take(len + 1)
                .read_to_end(&mut bytes)
                .is_ok()
                && bytes == expected.as_bytes()
        })
}

/// Check the installed base unit without contacting systemd or exposing
/// custom arguments. Drop-ins and effective argv are verified at startup.
pub fn matches_unit(unit: &Path, executable: &Path) -> bool {
    executable.to_str().is_some_and(|exe| {
        user_unit(exe).is_ok_and(|contents| same_contents(unit, &contents))
            || (exe == SYSTEM_CORE && same_contents(unit, UNIT_TEMPLATE))
    })
}

fn install_in(executable: &str, directory: &Path, system_unit: &Path) -> Result<()> {
    let contents = user_unit(executable)?;
    let unit = directory.join(UNIT_NAME);
    match fs::symlink_metadata(&unit) {
        Ok(_) => {
            // Preserve custom units and masks. Repeating a successful install
            // must not replace the user's file, even if it is byte-identical.
            ensure!(
                matches_unit(&unit, Path::new(executable)),
                "{} already exists. Expected {executable} serve. Inspect it with systemctl --user cat {UNIT_NAME}. Back up any old unit and review custom settings before retrying mcbtodo service install.",
                unit.display()
            );
            println!("Already installed {}", unit.display());
            return Ok(());
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("checking {}", unit.display())),
    }

    // A per-user copy would take priority over future package updates.
    if executable == SYSTEM_CORE {
        ensure!(
            same_contents(system_unit, UNIT_TEMPLATE),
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
    fn user_unit_quotes_the_executable_and_requires_serve_as_a_separate_argument() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let user = tmp.path().join("user");
        let vendor = tmp.path().join(UNIT_NAME);
        let executable = "/test/cargo bin %n/mcbtodo";
        let install = || install_in(executable, &user, &vendor);
        install()?;
        let unit = user.join(UNIT_NAME);
        let contents = fs::read_to_string(&unit)?;
        assert!(contents.contains("ExecStart=\"/test/cargo bin %%n/mcbtodo\" serve\n"));
        assert!(matches_unit(&unit, Path::new(executable)));
        assert!(!matches_unit(&unit, Path::new(SYSTEM_CORE)));
        install()?;
        for invalid in [
            contents.replace(" serve\n", "\n"),
            contents.replace(" serve\n", " serve --attached\n"),
            contents.replace("mcbtodo\" serve\n", "mcbtodo-daemon\"\n"),
        ] {
            fs::write(&unit, &invalid)?;
            assert!(install().is_err());
            assert_eq!(fs::read_to_string(&unit)?, invalid);
        }
        Ok(())
    }

    #[test]
    fn packaged_daemon_does_not_shadow_or_replace_units() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let user = tmp.path().join("user");
        let vendor = tmp.path().join(UNIT_NAME);
        let install = || install_in(SYSTEM_CORE, &user, &vendor);
        assert!(install().is_err());
        fs::write(&vendor, "ExecStart=/old/mcbtodo-daemon\n")?;
        assert!(install().is_err());
        assert!(UNIT_TEMPLATE.contains("ExecStart=/usr/bin/mcbtodo serve\n"));
        fs::write(&vendor, UNIT_TEMPLATE.replace(" serve\n", "\n"))?;
        assert!(install().is_err());
        fs::write(&vendor, UNIT_TEMPLATE)?;
        assert!(matches_unit(&vendor, Path::new(SYSTEM_CORE)));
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
