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
const LEGACY: &[&str] = &[
    "bin/mcbtodo",
    "bin/mcb",
    "bin/mcbtodo-daemon",
    "bin/mcbtodo-worker",
    UNIT,
];
const CURRENT: &[&str] = &[
    "bin/mcbtodo",
    UNIT,
    "share/licenses/mcbtodo/LICENSE",
    "share/licenses/mcbtodo/third-party-notices.md",
];

pub(super) struct Payload {
    usr: PathBuf,
    files: &'static [&'static str],
}

impl Payload {
    pub(super) fn legacy(dir: &Path, bin: &Path, unit: &Path) -> Result<Self> {
        // Reconstruct the pre-merge executable and unit layout from a trusted build.
        let usr = dir.join("legacy/usr");
        fs::create_dir_all(usr.join("bin"))?;
        fs::create_dir_all(usr.join("lib/systemd/user"))?;
        for file in LEGACY {
            if let Some(name) = file.strip_prefix("bin/") {
                fs::copy(bin.join(name), usr.join(file))?;
            }
        }
        ensure!(
            fs::read_to_string(unit)?
                .lines()
                .any(|line| line == "ExecStart=/usr/bin/mcbtodo-daemon"),
            "expected a split service unit"
        );
        fs::copy(unit, usr.join(UNIT))?;
        Ok(Self { usr, files: LEGACY })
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
            files: CURRENT,
        })
    }

    pub(super) fn core(&self) -> PathBuf {
        self.usr.join("bin/mcbtodo")
    }

    pub(super) fn install(&self, usr: &Path) -> Result<()> {
        // Check the complete set before copying anything, including dangling symlinks.
        for name in self.files {
            ensure!(
                self.usr.join(name).symlink_metadata()?.is_file(),
                "expected regular file {name}"
            );
            ensure!(
                matches!(usr.join(name).symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound),
                "occupied destination {name}"
            );
        }
        for name in self.files {
            let path = usr.join(name);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            fs::copy(self.usr.join(name), path)?;
        }
        Ok(())
    }

    pub(super) fn uninstall(&self, usr: &Path) -> Result<()> {
        for name in self.files {
            let path = usr.join(name);
            ensure!(
                path.symlink_metadata()?.is_file()
                    && Command::new("cmp")
                        .arg("-s")
                        .arg(self.usr.join(name))
                        .arg(path)
                        .status()?
                        .success(),
                "refusing to remove changed {name}"
            );
        }
        for name in self.files {
            fs::remove_file(usr.join(name))?;
        }
        Ok(())
    }
}

pub(super) fn conflicts(new: &Payload) -> Result<()> {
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
