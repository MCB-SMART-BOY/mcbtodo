#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::Path,
    process::Command,
};

use anyhow::Result;

#[test]
fn installed_daemon_writes_user_unit_without_a_checkout() -> Result<()> {
    // A concurrent fork can inherit a writable copy until exec and make
    // launching it fail with ETXTBSY. Stage a link on the binary's filesystem.
    let binary = Path::new(env!("CARGO_BIN_EXE_mcbtodo"));
    let installation = tempfile::tempdir_in(binary.parent().unwrap())?;
    let bin = installation.path().join("cargo bin %n");
    fs::create_dir(&bin)?;
    let executable = bin.join("mcbtodo");
    fs::hard_link(binary, &executable)?;

    let home = installation.path().join("user-home");
    let config = installation.path().join("user-config");
    fs::create_dir(&home)?;
    let install = |config_home: Option<&Path>| {
        let mut command = Command::new(&executable);
        command
            .args(["service", "install"])
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "");
        if let Some(path) = config_home {
            command.env("XDG_CONFIG_HOME", path);
        }
        command.output()
    };

    let output = install(Some(&config))?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let unit = config.join("systemd/user/mcbtodo-daemon.service");
    let contents = fs::read_to_string(&unit)?;
    assert!(contents.contains(&format!(
        "ExecStart=\"{}/cargo bin %%n/mcbtodo\" serve\n",
        installation.path().display()
    )));
    assert!(contents.contains("WantedBy=default.target"));
    assert!(!home.join(".mcbtodo").exists());

    let original = fs::metadata(&unit)?.ino();
    let output = install(Some(&config))?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(original, fs::metadata(&unit)?.ino());

    fs::write(&unit, "[Service]\nExecStart=/custom/mcbtodo-daemon\n")?;
    let output = install(Some(&config))?;
    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("service unit differs"));
    assert!(!diagnostic.contains(executable.to_str().unwrap()));
    assert!(!diagnostic.contains("/custom/"));
    assert_eq!(
        fs::read_to_string(&unit)?,
        "[Service]\nExecStart=/custom/mcbtodo-daemon\n"
    );

    let output = install(None)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(home.join(".config/systemd/user/mcbtodo-daemon.service"))?,
        contents
    );

    fs::remove_file(&unit)?;
    symlink("/dev/null", &unit)?;
    assert!(!install(Some(&config))?.status.success());
    assert_eq!(fs::read_link(&unit)?, Path::new("/dev/null"));
    Ok(())
}

#[test]
fn offline_drop_ins_are_never_treated_as_an_unmodified_installation() -> Result<()> {
    let home = tempfile::tempdir()?;
    let unit_dir = home.path().join(".config/systemd/user");
    let unit = unit_dir.join("mcbtodo-daemon.service");
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .args(args)
            .output()
    };
    let install = || call(&["service", "install"]);
    let diagnose = || -> Result<serde_json::Value> {
        let report: serde_json::Value =
            serde_json::from_slice(&call(&["doctor", "--json"])?.stdout)?;
        Ok(report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "systemd_unit")
            .unwrap()
            .clone())
    };
    assert!(install()?.status.success());
    let original = fs::read(&unit)?;
    for subdir in [
        "mcbtodo-daemon.service.d",
        "mcbtodo-.service.d",
        "service.d",
    ] {
        let dir = unit_dir.join(subdir);
        fs::create_dir_all(&dir)?;
        let conf = dir.join("override.conf");
        let contents =
            "[Service]\nExecStart=\nExecStart=/bin/false\nEnvironment=HOME=/private-value\n";
        fs::write(&conf, contents)?;
        let check = diagnose()?;
        assert_eq!(check["status"], "warning", "{check}");
        assert!(
            check["message"].as_str().unwrap().contains("drop-in"),
            "{check}"
        );
        assert!(!check.to_string().contains("private-value"));
        let out = install()?;
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-value"));
        assert_eq!(fs::read(&unit)?, original);
        assert_eq!(fs::read_to_string(&conf)?, contents);
        fs::remove_file(conf)?;
    }
    let check = diagnose()?;
    assert_eq!(check["status"], "warning", "{check}");
    assert!(check["message"].as_str().unwrap().contains("offline"));
    assert!(install()?.status.success());
    fs::remove_file(&unit)?;
    // A global drop-in would affect a newly installed unit too.
    for subdir in [
        "mcbtodo-daemon.service.d",
        "mcbtodo-.service.d",
        "service.d",
    ] {
        let conf = unit_dir.join(subdir).join("override.conf");
        fs::write(&conf, "[Service]\nExecStart=/bin/false\n")?;
        assert!(!install()?.status.success(), "{subdir}");
        assert!(!unit.exists());
        fs::remove_file(conf)?;
    }
    Ok(())
}
