//! The git tag is an input to the archive, so pin AUR recipes after building the tag.
use crate::engineering::run;
use crate::linux_dist::{asset, core_asset, core_commit, ipc_package};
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
    ensure!(
        field(info, "depends") == ["glibc", "gcc-libs", "systemd"]
            && field(info, "checkdepends") == ["jq"]
            && field(info, "url") == [env!("CARGO_PKG_REPOSITORY")]
            && field(info, "license") == ["Apache-2.0"],
        "unexpected {name} runtime dependencies or metadata"
    );
    if binary {
        ensure!(
            field(info, "provides") == [format!("mcbtodo={v}"), ipc_package()]
                && field(info, "conflicts") == ["mcbtodo"]
                && field(info, "makedepends").is_empty(),
            "binary package must provide the core and its IPC contract and conflict with mcbtodo"
        );
    } else {
        ensure!(
            field(info, "makedepends") == ["cargo"]
                && field(info, "provides") == [ipc_package()]
                && field(info, "conflicts").is_empty(),
            "unexpected source package dependencies or conflicts"
        );
    }
    let mut hashes = Vec::new();
    for arch in ["", "x86_64", "aarch64"] {
        let key = if arch.is_empty() {
            String::new()
        } else {
            format!("_{arch}")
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
        let expected = if binary {
            format!("mcbtodo-{v}-linux-{arch}.tar.gz::{release}/mcbtodo-linux-{arch}.tar.gz")
        } else {
            let file = format!("mcbtodo-{v}-source.tar.gz");
            format!("{file}::{release}/{file}")
        };
        ensure!(sources == [expected], "wrong {name} release source{key}");
        let [sum] = sums.as_slice() else {
            anyhow::bail!("expected one checksum for {name} source{key}");
        };
        ensure!(
            sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) && !hashes.contains(sum),
            "expected a distinct SHA-256 for {name} source{key}"
        );
        hashes.push(*sum);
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

fn pin(root: &Path, source: &Path, binary: &Path, assets: &Path) -> Result<()> {
    // Packaging changes can land after the core release. Reconstruct its
    // immutable source from the tag, even when HEAD contains a newer SDK.
    let head = core_commit(root, &format!("v{VERSION}"))?;
    for arch in ARCHES {
        crate::ship::linux_inputs(assets, false, &format!("v{VERSION}"), &head, arch)?;
    }
    let file = format!("mcbtodo-{VERSION}-source.tar.gz");
    let source_hash = asset(assets, &file)?;
    let tar = tempfile::NamedTempFile::new()?;
    super::source_tar(root, &head, tar.path())?;
    let unpacked = Command::new("gzip")
        .arg("-dc")
        .arg(assets.join(&file))
        .output()?;
    ensure!(
        unpacked.status.success() && unpacked.stdout == fs::read(tar.path())?,
        "source archive differs from the release tag"
    );
    let x86 = core_asset(root, assets, ARCHES[0], &head)?;
    let arm = core_asset(root, assets, ARCHES[1], &head)?;
    let mut recipes = Vec::new();
    for dir in [source, binary] {
        let updated = fs::read_to_string(dir.join("PKGBUILD.in"))?
            .replace("@VERSION@", VERSION)
            .replace("@IPC_PACKAGE@", &ipc_package())
            .replace("@CONTRACT@", mcbtodo_client::WORKSPACE_CONTRACT)
            .replace("@IPC@", &mcbtodo_client::WORKSPACE_IPC.to_string())
            .replace("@SOURCE_SHA256@", &source_hash)
            .replace("@X86_64_SHA256@", &x86)
            .replace("@AARCH64_SHA256@", &arm);
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("PKGBUILD"), &updated)?;
        let info = srcinfo(tmp.path(), dir == binary)?;
        ensure!(
            field(&info, "pkgver") == [VERSION],
            "wrong AUR release version"
        );
        let pinned = if dir == source {
            field(&info, "sha256sums") == [&source_hash]
        } else {
            field(&info, "sha256sums_x86_64") == [&x86]
                && field(&info, "sha256sums_aarch64") == [&arm]
        };
        ensure!(pinned, "AUR recipe checksums must match the release");
        recipes.push((dir, updated, info));
    }
    // Validate both recipes and all release inputs before modifying tracked files.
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
        pin(root, &source, &binary, assets)?;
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
    for key in [
        "pkgver",
        "pkgrel",
        "depends",
        "checkdepends",
        "license",
        "url",
    ] {
        ensure!(
            field(&infos[0], key) == field(&infos[1], key),
            "AUR packages disagree on {key}"
        );
    }
    if build {
        let destination = std::env::var_os("PKGDEST")
            .filter(|p| !p.is_empty())
            .map_or_else(|| root.join("target/aur"), |p| root.join(p));
        fs::create_dir_all(&destination)?;
        for dir in [binary, source] {
            // A real AUR checkout only contains these two files.
            let checkout = tempfile::tempdir()?;
            for file in ["PKGBUILD", ".SRCINFO"] {
                fs::copy(dir.join(file), checkout.path().join(file))?;
            }
            let makepkg = || {
                let mut cmd = Command::new("makepkg");
                cmd.current_dir(checkout.path())
                    .env("PKGDEST", &destination);
                cmd
            };
            run(makepkg().arg("--verifysource"))?;
            run(makepkg().args(["--cleanbuild", "--noconfirm"]))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_uses_only_the_tagged_core_archive() -> Result<()> {
        let file = "mcbtodo-1.0.0-source.tar.gz";
        let url = env!("CARGO_PKG_REPOSITORY");
        let valid = format!(
            "pkgbase = mcbtodo\npkgname = mcbtodo\npkgver = 1.0.0\narch = x86_64\narch = aarch64\n\
             url = {url}\nlicense = Apache-2.0\nmakedepends = cargo\n\
             depends = glibc\ndepends = gcc-libs\ndepends = systemd\n\
             checkdepends = jq\nprovides = {}\nsource = {file}::{url}/releases/download/v1.0.0/{file}\nsha256sums = {}",
            ipc_package(),
            "a".repeat(64)
        );
        validate(&valid, false)?;
        for bad in [
            format!("{valid}\nsource = other"),
            format!("{valid}\ndepends = noto-fonts"),
            valid.replace(&ipc_package(), "mcbtodo-workspace-ipc-0"),
            valid.replace("checkdepends = jq", ""),
            valid.replace("download/v", "download/"),
            valid.replace("arch = aarch64", ""),
            valid.replace(&"a".repeat(64), "SKIP"),
        ] {
            assert!(validate(&bad, false).is_err());
        }
        Ok(())
    }

    #[test]
    fn binaries_require_distinct_versioned_archives_and_mutual_exclusion() -> Result<()> {
        let url = env!("CARGO_PKG_REPOSITORY");
        let mut valid = format!(
            "pkgbase = mcbtodo-bin\npkgname = mcbtodo-bin\npkgver = 1.0.0\narch = x86_64\narch = aarch64\n\
            url = {url}\nlicense = Apache-2.0\ndepends = glibc\ndepends = gcc-libs\ndepends = systemd\ncheckdepends = jq\nprovides = mcbtodo=1.0.0\nprovides = {}\nconflicts = mcbtodo\n",
            ipc_package(),
        );
        for (arch, byte) in ARCHES.into_iter().zip(["a", "b"]) {
            valid += &format!(
                "source_{arch} = mcbtodo-1.0.0-linux-{arch}.tar.gz::{}/releases/download/v1.0.0/mcbtodo-linux-{arch}.tar.gz\nsha256sums_{arch} = {}\n",
                env!("CARGO_PKG_REPOSITORY"),
                byte.repeat(64)
            );
        }
        validate(&valid, true)?;
        for bad in [
            "conflicts = mcbtodo",
            "provides = mcbtodo=1.0.0",
            "mcbtodo-workspace-ipc-",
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
