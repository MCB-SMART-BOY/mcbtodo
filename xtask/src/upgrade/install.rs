//! Disposable prefix only. Inputs are trusted native release builds.
use crate::{engineering::digest, package::check_payload};
use anyhow::{Context, Result, ensure};
use std::{
    env::consts::ARCH,
    fs,
    io::ErrorKind,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) const UNIT: &str = "lib/systemd/user/mcbtodo-daemon.service";
const COMMON: [&str; 3] = ["bin/mcbtodo", "bin/mcb", UNIT];
const LEGACY: [&str; 2] = ["bin/mcbtodo-daemon", "bin/mcbtodo-worker"];
const LICENSES: [&str; 2] = [
    "share/licenses/mcbtodo/LICENSE",
    "share/licenses/mcbtodo/third-party-notices.md",
];

pub(super) struct Payload {
    usr: PathBuf,
    extra: [&'static str; 2],
}

impl Payload {
    pub(super) fn legacy(dir: &Path, bin: &Path, unit: &Path) -> Result<Self> {
        // Reconstruct the pre-merge executable and unit layout from a trusted build.
        let usr = dir.join("legacy/usr");
        fs::create_dir_all(usr.join("bin"))?;
        fs::create_dir_all(usr.join("lib/systemd/user"))?;
        for name in ["mcbtodo", "mcb", "mcbtodo-daemon", "mcbtodo-worker"] {
            fs::copy(bin.join(name), usr.join("bin").join(name))?;
        }
        ensure!(
            fs::read_to_string(unit)?
                .lines()
                .any(|line| line == "ExecStart=/usr/bin/mcbtodo-daemon"),
            "expected a split service unit"
        );
        fs::copy(unit, usr.join(UNIT))?;
        Ok(Self { usr, extra: LEGACY })
    }

    pub(super) fn extract(dir: &Path, archive: &Path) -> Result<Self> {
        let name = archive
            .file_name()
            .context("expected an archive")?
            .to_str()
            .context("non-UTF-8 filename")?;
        let sum = digest(archive)?;
        ensure!(
            fs::read_to_string(archive.with_file_name(format!("{name}.sha256")))?.trim()
                == format!("{sum}  {name}"),
            "checksum mismatch for {name}"
        );
        println!("archive {name} sha256={sum}");
        let unpacked = dir.join("archive");
        fs::create_dir(&unpacked)?;
        ensure!(
            Command::new("tar")
                .arg("-xzf")
                .arg(archive)
                .arg("-C")
                .arg(&unpacked)
                .status()?
                .success(),
            "extracting {name}"
        );
        let usr = unpacked.join("usr");
        check_payload(&usr, ARCH, false)?;
        Ok(Self {
            usr,
            extra: LICENSES,
        })
    }

    pub(super) fn core(&self) -> PathBuf {
        self.usr.join("bin/mcbtodo")
    }

    fn files(&self) -> impl Iterator<Item = &'static str> {
        COMMON.into_iter().chain(self.extra)
    }

    pub(super) fn install(&self, usr: &Path) -> Result<()> {
        // Check the complete set before copying anything, including dangling symlinks.
        for name in self.files() {
            ensure!(
                matches!(usr.join(name).symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound),
                "occupied destination {name}"
            );
        }
        for name in self.files() {
            let path = usr.join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            let src = self.usr.join(name);
            if src.is_symlink() {
                symlink(fs::read_link(src)?, path)?;
            } else {
                fs::copy(src, path)?;
            }
        }
        Ok(())
    }

    pub(super) fn uninstall(&self, usr: &Path) -> Result<()> {
        for name in self.files() {
            let src = self.usr.join(name);
            let path = usr.join(name);
            let matches = if src.is_symlink() {
                fs::read_link(src)? == fs::read_link(path)?
            } else {
                path.symlink_metadata()?.is_file()
                    && Command::new("cmp")
                        .arg("-s")
                        .arg(src)
                        .arg(path)
                        .status()?
                        .success()
            };
            ensure!(matches, "refusing to remove changed {name}");
        }
        for name in self.files() {
            fs::remove_file(usr.join(name))?;
        }
        Ok(())
    }
}

pub(super) fn conflicts(new: &Payload, usr: &Path) -> Result<()> {
    fs::create_dir_all(usr.join("bin"))?;
    let alias = usr.join("bin/mcb");
    for dangling in [false, true] {
        if dangling {
            symlink("foreign", &alias)?;
        } else {
            fs::write(&alias, "foreign")?;
        }
        ensure!(new.install(usr).is_err() && !usr.join("bin/mcbtodo").exists());
        if dangling {
            ensure!(fs::read_link(&alias)? == Path::new("foreign"));
        } else {
            ensure!(fs::read_to_string(&alias)? == "foreign");
        }
        fs::remove_file(&alias)?;
    }
    println!("regular and dangling mcb collisions blocked before install");
    Ok(())
}
