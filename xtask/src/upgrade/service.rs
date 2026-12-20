//! Verify systemd's offline unit resolution. Start the checked argv directly.
//! No bus, manager, systemctl, or real user configuration is involved.
use super::{command, install::UNIT};
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::Value;
use std::{
    fs,
    os::unix::{fs::symlink, net::UnixStream},
    path::{Path, PathBuf},
    process::Child,
    thread,
    time::{Duration, Instant},
};

const NAME: &str = "mcbtodo-daemon.service";

pub(super) fn user_unit(home: &Path) -> PathBuf {
    home.join(".config/systemd/user").join(NAME)
}

// The packaged unit uses an absolute path. Mount this test's image at that
// location while keeping host paths read-only and other user homes hidden.
fn offline(home: &Path, usr: &Path) -> std::process::Command {
    let mut cmd = command(home, Path::new("bwrap"));
    // systemd-analyze can leave systemd/private behind. Give each offline
    // invocation a fresh runtime so the next check never sees a stale socket.
    cmd.env("XDG_RUNTIME_DIR", "/run/rehearsal")
        .args([
            "--unshare-net",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/home",
            "--tmpfs",
            "/run",
            "--perms",
            "0700",
            "--dir",
            "/run/rehearsal",
            "--tmpfs",
            "/tmp",
            "--ro-bind",
        ])
        .arg(usr)
        .arg(usr)
        .arg("--bind")
        .arg(home)
        .arg(home)
        .args([
            "--ro-bind",
            "/usr/bin/systemd-analyze",
            "/tmp/systemd-analyze",
        ])
        .arg("--ro-bind")
        .arg(usr.join("bin"))
        .arg("/usr/bin")
        // Keep the base dependencies (basic.target etc.) available without
        // consulting the login user's unit path or their service manager.
        .args(["--ro-bind", "/usr/lib/systemd/user", "/tmp/deps"])
        .arg("--ro-bind")
        .arg(usr.join("lib/systemd/user"))
        .arg("/usr/lib/systemd/user");
    cmd
}

pub(super) fn doctor(home: &Path, usr: &Path, shadow: bool) -> Result<()> {
    let output = offline(home, usr)
        .args(["--", "/usr/bin/mcbtodo", "doctor", "--json"])
        .output()?;
    let report: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("packaged doctor: {output:?}"))?;
    ensure!(
        report["timezone"] == "Asia/Shanghai",
        "personal configuration changed"
    );
    let check = report["checks"]
        .as_array()
        .context("missing checks")?
        .iter()
        .find(|entry| entry["id"] == "systemd_unit")
        .context("missing systemd_unit")?;
    let (status, path) = if shadow {
        ("warning", user_unit(home))
    } else {
        ensure!(
            check["message"]
                .as_str()
                .is_some_and(|m| m.contains("offline")),
            "effective command cannot be confirmed without a running manager: {check}"
        );
        ("warning", Path::new("/usr").join(UNIT))
    };
    ensure!(
        check["status"] == status && check["path"] == path.to_string_lossy().as_ref(),
        "wrong unit: {check}"
    );
    println!("doctor {check}");
    Ok(())
}

fn verify(home: &Path, usr: &Path, expected: &Path, argv: &str) -> Result<()> {
    let output = offline(home, usr)
        .env(
            "SYSTEMD_UNIT_PATH",
            format!(
                "{}:/usr/lib/systemd/user:/tmp/deps",
                home.join(".config/systemd/user").display(),
            ),
        )
        .env("SYSTEMD_LOG_LEVEL", "debug")
        .args([
            "--",
            "/tmp/systemd-analyze",
            "--user",
            "--man=no",
            "--generators=no",
            "verify",
            NAME,
        ])
        .output()?;
    let text = String::from_utf8([output.stdout, output.stderr].concat())?;
    ensure!(output.status.success(), "systemd-analyze: {text}");
    for field in [
        format!("Fragment Path: {}", expected.display()),
        format!("Command Line: {argv}"),
    ] {
        ensure!(
            text.lines().any(|line| line.trim() == field),
            "systemd-analyze missing {field}"
        );
        println!("{field}");
    }
    Ok(())
}

pub(super) fn vendor(home: &Path, usr: &Path, argv: &str) -> Result<()> {
    verify(home, usr, &Path::new("/usr").join(UNIT), argv)
}

pub(super) fn install(home: &Path, usr: &Path) -> Result<()> {
    let unit = user_unit(home);
    let install = || {
        command(home, &usr.join("bin/mcbtodo"))
            .args(["service", "install"])
            .output()
    };
    let prior = fs::read(&unit)?;
    ensure!(
        !install()?.status.success() && fs::read(&unit)? == prior,
        "old user unit replaced"
    );
    fs::rename(&unit, home.join("legacy.service"))?;
    symlink("/dev/null", &unit)?;
    ensure!(
        !install()?.status.success() && fs::read_link(&unit)? == Path::new("/dev/null"),
        "mask replaced"
    );
    fs::remove_file(&unit)?;
    doctor(home, usr, false)?;
    vendor(home, usr, "/usr/bin/mcbtodo serve")?;
    ensure!(install()?.status.success());
    let generated = fs::read(&unit)?;
    ensure!(install()?.status.success() && fs::read(&unit)? == generated);
    Ok(())
}

pub(super) struct Service(Child);

impl Service {
    pub(super) fn start(home: &Path, usr: &Path, split: bool) -> Result<Self> {
        let (name, args): (_, &[&str]) = if split {
            ("mcbtodo-daemon", &[])
        } else {
            ("mcbtodo", &["serve"])
        };
        let bin = usr.join("bin").join(name);
        let argv = format!("\"{}\"{}", bin.display(), if split { "" } else { " serve" });
        verify(home, usr, &user_unit(home), &argv)?;
        let mut owner = Self(command(home, &bin).args(args).spawn()?);
        let socket = WorkspacePaths::from_home(home.into()).socket_path();
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            ensure!(
                owner.0.try_wait()?.is_none(),
                "service exited during startup"
            );
            ensure!(Instant::now() < deadline, "service did not start");
            thread::sleep(Duration::from_millis(10));
        }
        let pid = owner.0.id();
        ensure!(fs::read_link(format!("/proc/{pid}/exe"))? == bin);
        let actual = fs::read_to_string(format!("/proc/{pid}/cmdline"))?;
        let mut expected = vec![bin.to_string_lossy().into_owned()];
        expected.extend(args.iter().map(|s| s.to_string()));
        ensure!(actual.split_terminator('\0').eq(&expected));
        println!("pid={pid} argv={expected:?}");
        Ok(owner)
    }

    pub(super) fn replaced(&self, usr: &Path) -> Result<()> {
        let pid = self.0.id();
        let deleted = usr.join("bin/mcbtodo-daemon (deleted)");
        ensure!(
            fs::read_link(format!("/proc/{pid}/exe"))? == deleted,
            "old process was not retained"
        );
        println!("pid={pid} still running {}", deleted.display());
        Ok(())
    }

    pub(super) fn stop(mut self) -> Result<()> {
        ensure!(self.0.try_wait()?.is_none(), "service exited unexpectedly");
        let pid = self.0.id();
        ensure!(
            std::process::Command::new("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .status()?
                .success()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.0.try_wait()?.is_none() {
            ensure!(Instant::now() < deadline, "service did not stop");
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
