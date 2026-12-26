//! Exercise a native release archive against trusted pre-merge binaries.
pub(crate) mod history;
#[cfg(target_os = "linux")]
mod install;
#[cfg(target_os = "linux")]
pub(crate) mod markdown_history;
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod previous;
#[cfg(target_os = "linux")]
mod service;

#[cfg(target_os = "linux")]
use self::{install::Payload, service::Service};
use anyhow::{Context, Result, ensure};
#[cfg(target_os = "linux")]
use mcbtodo_platform::WorkspacePaths;
use serde_json::Value;
#[cfg(target_os = "linux")]
use std::io::Write;
#[cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn command(home: &Path, binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("TZ", "UTC")
        .stdin(Stdio::null());
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin");
    #[cfg(windows)]
    {
        cmd.env("USERPROFILE", home)
            .env("TEMP", home)
            .env("TMP", home);
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", system_root);
        }
    }
    cmd
}

struct Cli<'a> {
    home: &'a Path,
    bin: PathBuf,
}

impl Cli<'_> {
    fn execute(&self, args: &[&str]) -> Result<String> {
        let out = command(self.home, &self.bin).args(args).output()?;
        ensure!(
            out.status.success(),
            "{} {args:?}: {out:?}",
            self.bin.display()
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_str(&self.execute(args)?)?)
    }

    fn verify_head(&self, head: &Value, ready: &Value, published: u64) -> Result<()> {
        let status = self.json(&["workspace", "status"])?;
        ensure!(
            status["head"] == *head
                && status["published"] == published
                && self.json(&["workspace", "head"])? == *head,
            "unexpected status {status}"
        );
        ensure!(
            self.execute(&["next", "--ids"])? == *ready,
            "unexpected ready item"
        );
        println!("verified head={head} published={published} ready={ready}");
        Ok(())
    }

    fn verify(&self, receipt: &Value, ready: &Value, published: u64) -> Result<()> {
        self.verify_head(&receipt["cursor"], ready, published)?;
        let key = receipt["request_id"]
            .as_str()
            .context("missing receipt key")?;
        ensure!(
            self.json(&["workspace", "receipt", key])? == *receipt,
            "receipt changed"
        );
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Cli<'_> {
    // Keep the stopped original in the disposable HOME. Publish the converted
    // root at the default path used by the installed service and cold-copy test.
    fn convert(&self, source: &Value) -> Result<Value> {
        let root = WorkspacePaths::from_home(self.home.into()).vault_root();
        let old = self.home.join("pre-upgrade");
        fs::rename(&root, &old)?;
        let report = self.json(&[
            "upgrade",
            old.to_str().context("invalid source path")?,
            root.to_str().context("invalid target path")?,
        ])?;
        let head = &report["head"];
        ensure!(
            report["source"] == *source
                && head["root"] == source["root"]
                && head["epoch"] != source["epoch"]
                && head["seq"] == source["seq"].as_u64().context("missing source seq")? + 1,
            "unexpected upgrade report {report}"
        );
        Ok(head.clone())
    }

    fn verify_converted(&self, head: &Value, a: &Value, b: &Value) -> Result<()> {
        self.verify_head(head, &a["created"][0], 0)?;
        let grants = self.json(&["grants"])?;
        let grant = &grants[0];
        ensure!(
            grant["scope"] == head["root"]
                && grant["user"] == a["actor"]["user"]
                && grant["rights"] == serde_json::json!(["manage"])
                && grant["revoked"] == false
                && grant["id"].is_string(),
            "expected a live root management grant"
        );
        // The import rehashes history and records the administrator's grant.
        // Both historical receipts still describe the original epoch.
        for prior in [a, b] {
            let key = prior["request_id"]
                .as_str()
                .context("missing receipt key")?;
            let actual = self.json(&["workspace", "receipt", key])?;
            let mut expected = prior.clone();
            expected["actor"]["grant"] = grant["id"].clone();
            expected["cursor"]["digest"] = actual["cursor"]["digest"].clone();
            ensure!(
                actual == expected && actual["cursor"]["digest"].is_string(),
                "changed receipt {key}"
            );
        }
        Ok(())
    }

    fn reject(&self, foreign: &Path) -> Result<()> {
        let request = self.json(&["workspace", "add", "Mixed", "--prepare"])?;
        let key = request["request_id"]
            .as_str()
            .context("missing request id")?;
        let before = self.json(&["workspace", "status"])?;
        let mut child = command(self.home, foreign)
            .args(["workspace", "apply"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .context("missing stdin")?
            .write_all(&serde_json::to_vec(&request)?)?;
        let rejected = child.wait_with_output()?;
        let message = String::from_utf8(rejected.stderr)?;
        ensure!(
            !rejected.status.success() && rejected.stdout.is_empty() && message.contains(key),
            "mixed write not rejected: {message}"
        );
        let read = command(self.home, foreign)
            .args(["workspace", "status"])
            .output()?;
        ensure!(!read.status.success() && read.stdout.is_empty());
        let after = self.json(&["workspace", "status"])?;
        ensure!(before["head"] == after["head"] && before["published"] == after["published"]);
        let missing = command(self.home, &self.bin)
            .args(["workspace", "receipt", key])
            .output()?;
        ensure!(
            !missing.status.success() && missing.stdout.is_empty(),
            "mixed write left receipt"
        );
        println!(
            "mixed read/write rejected without publication or receipt: {}",
            message.trim()
        );
        Ok(())
    }

    fn check_copy(
        &self,
        copy: &Path,
        reader: &Payload,
        receipt: &Value,
        ready: &Value,
    ) -> Result<()> {
        let root = WorkspacePaths::from_home(self.home.into()).vault_root();
        let target = WorkspacePaths::from_home(copy.into()).vault_root();
        let parent = target.parent().context("missing parent")?;
        fs::create_dir_all(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        ensure!(
            !target.exists()
                && Command::new("cp")
                    .arg("-a")
                    .arg(root)
                    .arg(target)
                    .status()?
                    .success()
        );
        println!(
            "checking cold copy {} with {}",
            copy.display(),
            reader.core().display()
        );
        Cli {
            home: copy,
            bin: reader.core(),
        }
        .verify(receipt, ready, 0)
    }
}

#[cfg(windows)]
fn create_home(home: &Path) -> Result<()> {
    mcbtodo_platform::private_file::ensure_private_dir(home)
}

#[cfg(unix)]
fn create_home(home: &Path) -> Result<()> {
    fs::create_dir_all(home)?;
    fs::set_permissions(home, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn clean(home: &Path, usr: &Path, new: &Payload) -> Result<()> {
    create_home(home)?;
    install::conflicts(new)?;
    new.install(usr)?;
    let cli = Cli {
        home,
        bin: usr.join("bin/mcbtodo"),
    };
    let version = cli.execute(&["--version"])?;
    ensure!(
        version == concat!("mcbtodo ", env!("CARGO_PKG_VERSION")),
        "unexpected {version}"
    );
    println!("clean install {version}");
    cli.json(&["workspace", "init", "Clean"])?;
    cli.execute(&["service", "install"])?;
    let owner = Service::start(home, usr, false)?;
    let receipt = cli.json(&["add", "Clean", "--json"])?;
    cli.verify(&receipt, &receipt["created"][0], 1)?;
    owner.stop()?;

    let unit = fs::read(service::user_unit(home))?;
    let vendor_unit = usr.join(install::UNIT);
    let original = fs::read(&vendor_unit)?;
    fs::write(&vendor_unit, "custom")?;
    ensure!(new.uninstall(usr).is_err() && fs::read_to_string(&vendor_unit)? == "custom");
    ensure!(cli.bin.is_file(), "changed unit caused partial uninstall");
    fs::write(&vendor_unit, original)?;
    let other = usr.join("bin/unrelated");
    fs::write(&other, "preserve")?;
    new.uninstall(usr)?;
    ensure!(
        fs::read_to_string(other)? == "preserve" && fs::read(service::user_unit(home))? == unit
    );
    Cli {
        home,
        bin: new.core(),
    }
    .verify(&receipt, &receipt["created"][0], 0)?;
    println!("clean uninstall preserved user unit, workspace and unrelated files");
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn run(old_bin_dir: &Path, old_unit: &Path, archive: &Path) -> Result<()> {
    let trial = tempfile::Builder::new()
        .prefix("mcb-upgrade-")
        .tempdir_in("/tmp")?;
    let dir = trial.path();
    let old = Payload::legacy(dir, old_bin_dir, old_unit)?;
    let new = Payload::extract(dir, archive)?;
    let usr = dir.join("prefix %n/usr");
    clean(&dir.join("clean"), &usr, &new).context("clean installation")?;

    let home = dir.join("upgrade");
    create_home(&home)?;
    let paths = WorkspacePaths::from_home(home.clone());
    paths.initialize()?;
    let config = paths.config_path();
    let settings = "timezone = \"Asia/Shanghai\"\n";
    fs::write(&config, settings)?;
    let cli = Cli {
        home: &home,
        bin: usr.join("bin/mcbtodo"),
    };
    let legacy = Cli {
        home: &home,
        bin: old.core(),
    };
    old.install(&usr)?;
    let version = cli.execute(&["--version"])?;
    ensure!(
        version == "mcbtodo 0.6.0",
        "expected 0.6.0 baseline, got {version}"
    );
    println!(
        "baseline {version} core_sha256={}",
        crate::engineering::digest(&cli.bin)?
    );
    service::vendor(&home, &usr, "/usr/bin/mcbtodo-daemon")?;
    cli.json(&["workspace", "init", "Upgrade"])?;
    Cli {
        home: &home,
        bin: usr.join("bin/mcbtodo-daemon"),
    }
    .execute(&["install-service"])?;
    let unit = service::user_unit(&home);
    let original = fs::read(&unit)?;
    let owner = Service::start(&home, &usr, true)?;
    let a = cli.json(&["add", "Alpha", "--json"])?;
    let b = cli.json(&["add", "Beta", "--after", "Alpha", "--json"])?;
    let alpha = &a["created"][0];
    let beta = &b["created"][0];
    cli.verify(&b, alpha, 2)?;
    owner.stop()?;
    let before = dir.join("before");
    create_home(&before)?;
    cli.check_copy(&before, &old, &b, alpha)?;
    ensure!(
        command(&home, Path::new("cp"))
            .arg("-a")
            .arg(home.join(".config"))
            .arg(&before)
            .status()?
            .success()
    );

    // Only a stopped, unchanged cutover can be abandoned. The old program
    // opens its own pre-cutover snapshot, never the upgraded workspace.
    let rollback = |cutover: &Value| -> Result<bool> {
        if cli.json(&["workspace", "head"])? != *cutover {
            return Ok(false);
        }
        fs::rename(&home, dir.join("first-cutover"))?;
        fs::rename(&before, &home)?;
        new.uninstall(&usr)?;
        old.install(&usr)?;
        ensure!(fs::read(&unit)? == original && fs::read_to_string(&config)? == settings);
        let owner = Service::start(&home, &usr, true)?;
        cli.verify(&b, alpha, 0)?;
        owner.stop()?;
        Ok(true)
    };

    // Fault injection: replace the files while the legacy PID is still listening.
    let owner = Service::start(&home, &usr, true)?;
    old.uninstall(&usr)?;
    new.install(&usr)?;
    ensure!(usr.join("bin/mcb").symlink_metadata().is_err());
    owner.replaced(&usr)?;
    legacy.reject(&cli.bin)?;
    owner.replaced(&usr)?;
    owner.stop()?;
    let cutover = cli.convert(&b["cursor"])?;
    service::doctor(&home, &usr, true)?;
    service::install(&home, &usr)?;
    let owner = Service::start(&home, &usr, false)?;
    cli.reject(&legacy.bin)?;
    cli.verify_converted(&cutover, &a, &b)?;
    owner.stop()?;
    ensure!(rollback(&cutover)?);
    println!("zero-write rollback used only the pre-cutover snapshot");

    // Ordinary stopped upgrade with a stray old helper outside the new manifest.
    old.uninstall(&usr)?;
    let stale = usr.join("bin/mcbtodo-worker");
    fs::copy(old_bin_dir.join("mcbtodo-worker"), &stale)?;
    new.install(&usr)?;
    let cutover = cli.convert(&b["cursor"])?;
    service::install(&home, &usr)?;
    let owner = Service::start(&home, &usr, false)?;
    cli.verify_converted(&cutover, &a, &b)?;
    let done = cli.json(&["done", "Alpha", "--json"])?;
    ensure!(
        done["completed"][0] == *alpha
            && done["unlocked"][0] == *beta
            && done["cursor"]["epoch"] == cutover["epoch"]
            && done["cursor"]["seq"] == cutover["seq"].as_u64().context("missing cutover seq")? + 1
    );
    cli.verify(&done, beta, 1)?;
    owner.stop()?;
    ensure!(!rollback(&cutover)?, "advanced head must block rollback");
    println!("advanced head blocked downgrade before changing files");
    cli.check_copy(&dir.join("latest"), &new, &done, beta)?;
    ensure!(fs::read(&stale)? == fs::read(old_bin_dir.join("mcbtodo-worker"))?);
    fs::rename(stale, dir.join("saved-worker"))?;
    ensure!(fs::read_to_string(&config)? == settings);
    let owner = Service::start(&home, &usr, false)?;
    cli.verify(&done, beta, 0)?;
    owner.stop()?;
    println!("current release verified new write on cold copy and after restart");
    Ok(())
}
