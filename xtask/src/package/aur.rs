//! The git tag is an input to the archive, so pin AUR recipes after building the tag.
use crate::engineering::{digest, run};
use anyhow::{Result, ensure};
use std::{fs, path::Path, process::Command};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ARCHES: [&str; 2] = ["x86_64", "aarch64"];

fn field<'a>(info: &'a str, name: &str) -> Vec<&'a str> {
    info.lines()
        .filter_map(|line| line.trim().split_once(" = "))
        .filter_map(|(key, value)| (key == name).then_some(value))
        .collect()
}

fn validate(info: &str, binary: bool) -> Result<()> {
    let name = if binary { "mcbtodo-bin" } else { "mcbtodo" };
    let versions = field(info, "pkgver");
    ensure!(versions.len() == 1, "missing or ambiguous {name} version");
    let v = versions[0];
    let release = format!("{}/releases/download/v{v}", env!("CARGO_PKG_REPOSITORY"));
    ensure!(
        field(info, "pkgname") == [name]
            && field(info, "pkgbase") == [name]
            && field(info, "arch") == ARCHES,
        "unexpected AUR package or architectures for {name}"
    );
    // GPUI needs a recognizable interface font even when CJK fonts are present.
    for font in ["noto-fonts", "noto-fonts-cjk"] {
        ensure!(
            field(info, "depends").contains(&font),
            "{name} needs {font}"
        );
    }
    if binary {
        ensure!(
            field(info, "provides") == [format!("mcbtodo={v}")]
                && field(info, "conflicts") == ["mcbtodo"]
                && field(info, "makedepends").is_empty(),
            "binary package must provide and conflict with mcbtodo without build dependencies"
        );
    }
    let mut hashes = Vec::new();
    for arch in ["", "x86_64", "aarch64"] {
        let (key, expected) = if arch.is_empty() {
            let file = format!("mcbtodo-{v}-source.tar.gz");
            (String::new(), format!("{file}::{release}/{file}"))
        } else {
            (
                format!("_{arch}"),
                format!(
                    "mcbtodo-desktop-{v}-linux-{arch}.tar.gz::{release}/mcbtodo-desktop-linux-{arch}.tar.gz"
                ),
            )
        };
        let sources = field(info, &format!("source{key}"));
        let sums = field(info, &format!("sha256sums{key}"));
        if binary == arch.is_empty() {
            ensure!(
                sources.is_empty() && sums.is_empty(),
                "unexpected {name} source{key}"
            );
            continue;
        }
        ensure!(sources == [expected], "wrong {name} release source{key}");
        ensure!(
            sums.len() == 1
                && sums[0].len() == 64
                && sums[0].bytes().all(|b| b.is_ascii_hexdigit())
                && !hashes.contains(&sums[0]),
            "expected a distinct SHA-256 for {name} source{key}"
        );
        hashes.push(sums[0]);
    }
    Ok(())
}

fn srcinfo(dir: &Path, binary: bool) -> Result<String> {
    run(Command::new("bash")
        .current_dir(dir)
        .args(["-n", "PKGBUILD"]))?;
    let actual = Command::new("makepkg")
        .current_dir(dir)
        .arg("--printsrcinfo")
        .output()?;
    ensure!(
        actual.status.success(),
        "makepkg: {}",
        String::from_utf8_lossy(&actual.stderr)
    );
    let info = String::from_utf8(actual.stdout)?;
    validate(&info, binary)?;
    Ok(info)
}

fn asset(dir: &Path, file: &str) -> Result<String> {
    let sum = digest(&dir.join(file))?;
    let sidecar = fs::read_to_string(dir.join(format!("{file}.sha256")))?;
    ensure!(
        sidecar.trim_end() == format!("{sum}  {file}"),
        "checksum or name mismatch for {file}"
    );
    Ok(sum)
}

fn desktop_asset(dir: &Path, arch: &str) -> Result<String> {
    let stem = format!("mcbtodo-desktop-linux-{arch}");
    let file = format!("{stem}.tar.gz");
    let sum = asset(dir, &file)?;
    let temp = tempfile::tempdir()?;
    run(Command::new("bsdtar")
        .arg("-xf")
        .arg(dir.join(file))
        .arg("-C")
        .arg(temp.path()))?;
    let usr = temp.path().join(stem).join("usr");
    for program in [
        "mcb",
        "mcbtodo",
        "mcbtodo-daemon",
        "mcbtodo-worker",
        "mcbtodo-gui",
    ] {
        super::check_elf(&usr.join("bin").join(program), arch)?;
    }
    for path in [
        "lib/systemd/user/mcbtodo-daemon.service",
        "share/applications/mcbtodo.desktop",
        "share/licenses/mcbtodo/LICENSE",
        "share/licenses/mcbtodo/third-party-notices.md",
    ] {
        ensure!(usr.join(path).is_file(), "missing {path} for {arch}");
    }
    Ok(sum)
}

fn pin(source: &Path, binary: &Path, assets: &Path) -> Result<()> {
    let source_hash = asset(assets, &format!("mcbtodo-{VERSION}-source.tar.gz"))?;
    let x86 = desktop_asset(assets, ARCHES[0])?;
    let arm = desktop_asset(assets, ARCHES[1])?;
    let mut recipes = Vec::new();
    for dir in [source, binary] {
        let mut file = dir.join("PKGBUILD");
        if !file.try_exists()? && dir == binary {
            file = dir.join("PKGBUILD.in");
        }
        let recipe = fs::read_to_string(file)?;
        let mut updated = String::new();
        for line in recipe.lines() {
            let line = match line.split_once('=').map(|(k, _)| k) {
                Some("pkgver") => format!("pkgver={VERSION}"),
                Some("pkgrel") => "pkgrel=1".to_owned(),
                Some("sha256sums") => format!("sha256sums=('{source_hash}')"),
                Some("sha256sums_x86_64") => format!("sha256sums_x86_64=('{x86}')"),
                Some("sha256sums_aarch64") => format!("sha256sums_aarch64=('{arm}')"),
                _ => line.to_owned(),
            };
            updated.push_str(&line);
            updated.push('\n');
        }
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("PKGBUILD"), &updated)?;
        recipes.push((dir, updated, srcinfo(tmp.path(), dir == binary)?));
    }
    // Check both recipes and all three release assets before changing tracked files.
    for (dir, updated, info) in recipes {
        fs::write(dir.join("PKGBUILD"), updated)?;
        fs::write(dir.join(".SRCINFO"), info)?;
    }
    Ok(())
}

pub(crate) fn aur(root: &Path, build: bool, assets: Option<&Path>) -> Result<()> {
    super::check_launchers(root)?;
    let source = root.join("distro/aur");
    let binary = root.join("distro/aur-bin");
    if let Some(assets) = assets {
        pin(&source, &binary, assets)?;
    }
    let mut infos = Vec::new();
    for dir in [&source, &binary] {
        let info = srcinfo(dir, dir == &binary)?;
        ensure!(
            info == fs::read_to_string(dir.join(".SRCINFO"))?,
            "stale .SRCINFO in {}",
            dir.display()
        );
        infos.push(info);
    }
    for key in ["pkgver", "depends", "license", "url"] {
        ensure!(
            field(&infos[0], key) == field(&infos[1], key),
            "AUR packages disagree on {key}"
        );
    }
    if build {
        for dir in [binary, source] {
            run(Command::new("makepkg")
                .current_dir(&dir)
                .arg("--verifysource"))?;
            run(Command::new("makepkg")
                .current_dir(dir)
                .args(["--cleanbuild", "--noconfirm"]))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_requires_matching_release_and_desktop_fonts() -> Result<()> {
        let file = "mcbtodo-1.0.0-source.tar.gz";
        let valid = format!(
            "pkgbase = mcbtodo\npkgname = mcbtodo\npkgver = 1.0.0\narch = x86_64\narch = aarch64\n\
             depends = noto-fonts\ndepends = noto-fonts-cjk\nsource = {file}::{}/releases/download/v1.0.0/{file}\nsha256sums = {}",
            env!("CARGO_PKG_REPOSITORY"),
            "a".repeat(64)
        );
        validate(&valid, false)?;
        for bad in [
            "depends = noto-fonts\n",
            "download/v",
            "arch = aarch64",
            &"a".repeat(64),
        ] {
            assert!(validate(&valid.replace(bad, ""), false).is_err());
        }
        Ok(())
    }

    #[test]
    fn binaries_require_distinct_versioned_archives_and_mutual_exclusion() -> Result<()> {
        let mut valid = String::from(
            "pkgbase = mcbtodo-bin\npkgname = mcbtodo-bin\npkgver = 1.0.0\narch = x86_64\narch = aarch64\n\
            depends = noto-fonts\ndepends = noto-fonts-cjk\nprovides = mcbtodo=1.0.0\nconflicts = mcbtodo\n",
        );
        for (arch, byte) in ARCHES.into_iter().zip(["a", "b"]) {
            valid += &format!(
                "source_{arch} = mcbtodo-desktop-1.0.0-linux-{arch}.tar.gz::{}/releases/download/v1.0.0/mcbtodo-desktop-linux-{arch}.tar.gz\nsha256sums_{arch} = {}\n",
                env!("CARGO_PKG_REPOSITORY"),
                byte.repeat(64)
            );
        }
        validate(&valid, true)?;
        for bad in [
            "conflicts = mcbtodo",
            "provides = mcbtodo=1.0.0",
            "source_aarch64",
            "1.0.0-linux",
            "sha256sums_x86_64",
        ] {
            assert!(validate(&valid.replace(bad, ""), true).is_err());
        }
        for bad in ["SKIP", &"a".repeat(64)] {
            assert!(validate(&valid.replace(&"b".repeat(64), bad), true).is_err());
        }
        Ok(())
    }
}
