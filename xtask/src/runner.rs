//! Provision only the disposable GitHub-hosted Linux images used by CI.
//! Never run this step as part of local verification.
use crate::engineering::{digest, run};
use anyhow::{Result, ensure};
use std::{env, fs, process::Command};

fn probe() -> Result<bool> {
    Ok(Command::new("/usr/bin/bwrap")
        .args([
            "--unshare-user",
            "--disable-userns",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup",
            "--cap-drop",
            "ALL",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/",
            "/",
            "--chdir",
            "/",
            "--",
            "/usr/bin/true",
        ])
        .status()?
        .success())
}

pub(crate) fn setup(bubblewrap_only: bool) -> Result<()> {
    ensure!(
        env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            && env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
        "setup-runner only provisions GitHub-hosted runners"
    );
    let arch = env::consts::ARCH;
    let expected = match arch {
        "aarch64" => "858142296927292095623c05c7ff0a79a53c9071949ca8867e672083ba87b73c",
        "x86_64" => "9c803a1b2019c80e75b4170edc2d3ccbf02aebc784bc9b243881ac178d27f381",
        _ => anyhow::bail!("unsupported Linux architecture {arch}"),
    };
    let temp = tempfile::tempdir_in(env::var("RUNNER_TEMP")?)?;
    run(Command::new("sudo").args(["apt-get", "update"]))?;
    run(Command::new("sudo").args(["apt-get", "install", "--yes", "bubblewrap"]))?;
    // Ubuntu 24.04 may require an explicit user-namespace grant for /usr/bin/bwrap.
    if !probe()? {
        ensure!(
            fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")?.trim()
                == "1",
            "Bubblewrap probe failed"
        );
        let policy = temp.path().join("bwrap");
        fs::write(
            &policy,
            "abi <abi/4.0>,\nprofile mcbtodo-ci-bwrap /usr/bin/bwrap flags=(unconfined) {\n  userns,\n}\n",
        )?;
        run(Command::new("sudo")
            .args(["apparmor_parser", "--add"])
            .arg(policy))?;
        ensure!(probe()?, "Bubblewrap probe still failed");
    }
    if bubblewrap_only {
        return Ok(());
    }
    let version = "0.107.0";
    let url = format!(
        "https://github.com/nushell/nushell/releases/download/{version}/nu-{version}-{arch}-unknown-linux-gnu.tar.gz"
    );
    let archive = temp.path().join("nu.tar.gz");
    run(Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            &url,
            "--output",
        ])
        .arg(&archive))?;
    ensure!(
        digest(&archive)? == expected,
        "Nushell archive checksum mismatch"
    );
    run(Command::new("tar")
        .args(["-xzf"])
        .arg(&archive)
        .arg("--strip-components=1")
        .arg("-C")
        .arg(temp.path()))?;
    run(Command::new("sudo")
        .args(["install", "--mode", "0755"])
        .arg(temp.path().join("nu"))
        .arg("/usr/bin/nu"))
}
