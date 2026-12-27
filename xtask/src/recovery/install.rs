//! Disposable prefix only. Inputs are trusted native release builds.
use super::{Cli, service};
use crate::engineering::digest;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, symlink},
    path::Path,
};

pub(super) const UNIT: &str = "lib/systemd/user/mcbtodo-daemon.service";
const CURRENT: &[&str] = &[
    "bin/mcbtodo",
    UNIT,
    "share/licenses/mcbtodo/LICENSE",
    "share/licenses/mcbtodo/third-party-notices.md",
];

struct Payload<'a> {
    usr: &'a Path,
}

impl Payload<'_> {
    fn install(&self, usr: &Path) -> Result<()> {
        // Check the complete set before copying anything, including dangling symlinks.
        for name in CURRENT {
            ensure!(
                self.usr.join(name).symlink_metadata()?.is_file(),
                "expected regular file {name}"
            );
            ensure!(
                matches!(usr.join(name).symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound),
                "occupied destination {name}"
            );
        }
        for name in CURRENT {
            let path = usr.join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            fs::copy(self.usr.join(name), path)?;
        }
        Ok(())
    }

    fn uninstall(&self, usr: &Path) -> Result<()> {
        for name in CURRENT {
            let path = usr.join(name);
            ensure!(
                path.symlink_metadata()?.is_file()
                    && digest(&self.usr.join(name))? == digest(&path)?,
                "refusing to remove changed {name}"
            );
        }
        for name in CURRENT {
            fs::remove_file(usr.join(name))?;
        }
        Ok(())
    }
}

fn conflicts(new: &Payload<'_>) -> Result<()> {
    for dangling in [false, true] {
        let prefix = tempfile::tempdir()?;
        let usr = prefix.path();
        fs::create_dir(usr.join("bin"))?;
        let core = usr.join("bin/mcbtodo");
        let other = usr.join("bin/mcb");
        if dangling {
            symlink("foreign", &core)?;
        } else {
            fs::write(&core, "foreign")?;
        }
        // A collision with the product must abort before any files are installed.
        ensure!(new.install(usr).is_err() && !usr.join(UNIT).exists());
        fs::rename(core, &other)?;
        // A different program may own this name. Leave it alone in both directions.
        let preserved = || -> Result<()> {
            if dangling {
                ensure!(fs::read_link(&other)? == Path::new("foreign"));
            } else {
                ensure!(fs::read_to_string(&other)? == "foreign");
            }
            Ok(())
        };
        new.install(usr)?;
        preserved()?;
        new.uninstall(usr)?;
        preserved()?;
    }
    println!("occupied mcbtodo refused, unrelated mcb files and dangling symlinks preserved");
    Ok(())
}

// Use the already checked, extracted payload. No host unit or installation is touched.
pub(crate) fn check(extracted: &Path) -> Result<()> {
    let trial = tempfile::Builder::new()
        .prefix("mcb-install-")
        .tempdir_in("/tmp")?;
    let home = trial.path().join("home");
    let usr = trial.path().join("prefix %n/usr");
    let payload = Payload { usr: extracted };
    conflicts(&payload)?;
    payload.install(&usr)?;
    fs::DirBuilder::new().mode(0o700).create(&home)?;
    let paths = mcbtodo_platform::WorkspacePaths::from_home(home.clone());
    paths.initialize()?;
    let settings = "timezone = \"Asia/Shanghai\"\n";
    fs::write(paths.config_path(), settings)?;
    let mut cli = Cli {
        home: &home,
        bin: usr.join("bin/mcbtodo"),
    };
    ensure!(cli.execute(&["--version"])? == concat!("mcbtodo ", env!("CARGO_PKG_VERSION")));
    cli.json(&["workspace", "init", "Clean"])?;
    service::install(&home, &usr)?;
    let owner = service::Service::start(&home, &usr)?;
    let receipt = cli.json(&["add", "Clean", "--json"])?;
    let key = receipt["request_id"]
        .as_str()
        .context("missing request ID")?;
    let verify = |cli: &Cli<'_>, published: u64| -> Result<()> {
        let status = cli.json(&["workspace", "status"])?;
        ensure!(status["head"] == receipt["cursor"] && status["published"] == published);
        ensure!(cli.json(&["workspace", "receipt", key])? == receipt);
        ensure!(cli.execute(&["next", "--ids"])? == receipt["created"][0]);
        Ok(())
    };
    verify(&cli, 1)?;
    owner.stop()?;
    let restarted = service::Service::start(&home, &usr)?;
    verify(&cli, 0)?;
    restarted.stop()?;

    let unit = fs::read(service::user_unit(&home))?;
    let vendor = usr.join(UNIT);
    let original = fs::read(&vendor)?;
    fs::write(&vendor, "custom")?;
    ensure!(payload.uninstall(&usr).is_err() && fs::read_to_string(&vendor)? == "custom");
    ensure!(cli.bin.is_file(), "changed unit caused partial uninstall");
    fs::write(&vendor, original)?;
    let other = usr.join("bin/unrelated");
    fs::write(&other, "preserve")?;
    payload.uninstall(&usr)?;
    ensure!(
        fs::read_to_string(other)? == "preserve" && fs::read(service::user_unit(&home))? == unit
    );
    ensure!(fs::read_to_string(paths.config_path())? == settings);
    cli.bin = extracted.join("bin/mcbtodo");
    verify(&cli, 0)?;
    println!(
        "Verified clean install, restart and uninstall preserving the workspace, settings and user unit"
    );
    Ok(())
}
