//! The git tag is an input to the archive, so pin AUR recipes after building the tag.
use crate::engineering::run;
use crate::linux_dist::{Inputs, asset, check_entry_file, desktop_contract, desktop_version};
use anyhow::{Context, Result, ensure};
use mcbtodo_client::SDK_VERSION;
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
        if binary {
            ensure!(
                sources
                    == [format!(
                        "mcbtodo-suite-{v}-linux-{arch}.tar.gz::{release}/mcbtodo-suite-linux-{arch}.tar.gz"
                    )],
                "wrong {name} release source{key}"
            );
        } else {
            let [core, desktop] = sources.as_slice() else {
                anyhow::bail!(
                    "source package requires exactly the core and desktop release archives"
                );
            };
            let file = format!("mcbtodo-{v}-source.tar.gz");
            ensure!(
                *core == format!("{file}::{release}/{file}"),
                "wrong core source"
            );
            let version = desktop
                .strip_prefix("mcbtodo-desktop-")
                .and_then(|s| s.split_once("-source.tar.gz::"))
                .context("wrong desktop source name")?
                .0;
            desktop_version(&format!("v{version}"))?;
            let file = format!("mcbtodo-desktop-{version}-source.tar.gz");
            ensure!(
                *desktop
                    == format!(
                        "{file}::{}-desktop/releases/download/v{version}/{file}",
                        env!("CARGO_PKG_REPOSITORY")
                    ),
                "wrong desktop release source"
            );
        }
        ensure!(sums.len() == sources.len(), "missing {name} checksums");
        for sum in sums {
            ensure!(
                sum.len() == 64
                    && sum.bytes().all(|b| b.is_ascii_hexdigit())
                    && !hashes.contains(&sum),
                "expected a distinct SHA-256 for {name} source{key}"
            );
            hashes.push(sum);
        }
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

fn source_text(archive: &Path, stem: &str, path: &str) -> Result<String> {
    let output = Command::new("bsdtar")
        .arg("-xOf")
        .arg(archive)
        .arg(format!("{stem}/{path}"))
        .output()?;
    ensure!(output.status.success(), "missing {path} in source archive");
    Ok(String::from_utf8(output.stdout)?)
}

// The core uses its own workspace client, Desktop must lock the published SDK.
fn check_lock(text: &str, app: &str, version: &str) -> Result<()> {
    let lock = text.parse::<toml::Table>()?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .context("missing packages in Cargo.lock")?;
    for (name, expected) in [(app, version), ("mcbtodo-client", SDK_VERSION)] {
        let mut matches = packages
            .iter()
            .filter(|pkg| pkg.get("name").and_then(toml::Value::as_str) == Some(name));
        let pkg = matches.next().with_context(|| format!("missing {name}"))?;
        ensure!(
            matches.next().is_none()
                && pkg.get("version").and_then(toml::Value::as_str) == Some(expected),
            "expected exactly {name} {expected} in source lockfile"
        );
        if app == "mcbtodo-desktop" && name == "mcbtodo-client" {
            ensure!(
                pkg.get("source").and_then(toml::Value::as_str)
                    == Some("registry+https://github.com/rust-lang/crates.io-index")
                    && pkg
                        .get("checksum")
                        .and_then(toml::Value::as_str)
                        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                "desktop must lock mcbtodo-client from crates.io"
            );
        }
    }
    Ok(())
}

fn check_desktop_source(archive: &Path, version: &str) -> Result<()> {
    let stem = format!("mcbtodo-desktop-{version}");
    let read = |file| source_text(archive, &stem, file);
    check_lock(&read("Cargo.lock")?, "mcbtodo-desktop", version)?;
    check_entry_file(&read("distro/mcbtodo.desktop")?)?;
    check_desktop_manifest(&read("Cargo.toml")?, version)
}

fn check_desktop_manifest(text: &str, version: &str) -> Result<()> {
    let manifest: toml::Table = text.parse()?;
    let package = manifest.get("package").context("missing desktop package")?;
    ensure!(
        package.get("name").and_then(toml::Value::as_str) == Some("mcbtodo-desktop")
            && package.get("version").and_then(toml::Value::as_str) == Some(version)
            && package
                .get("metadata")
                .and_then(|m| m.get("mcbtodo"))
                .and_then(|m| m.get("workspace-ipc"))
                .is_none(),
        "wrong desktop source version or manual IPC override"
    );
    let client = manifest
        .get("dependencies")
        .and_then(|d| d.get("mcbtodo-client"))
        .and_then(toml::Value::as_table)
        .context("missing desktop SDK dependency")?;
    let mut features = client
        .get("features")
        .and_then(toml::Value::as_array)
        .context("missing SDK features")?
        .iter()
        .map(|v| v.as_str().context("invalid SDK feature"))
        .collect::<Result<Vec<_>>>()?;
    features.sort_unstable();
    ensure!(
        client.get("version").and_then(toml::Value::as_str)
            == Some(format!("={SDK_VERSION}").as_str())
            && client
                .get("default-features")
                .and_then(toml::Value::as_bool)
                == Some(false)
            && features == ["host", "interactive", "markdown", "native-agent"]
            && ["path", "git", "registry", "package"]
                .iter()
                .all(|&key| !client.contains_key(key))
            && !manifest.contains_key("patch")
            && !manifest.contains_key("replace"),
        "expected exact crates.io desktop features for mcbtodo-client ={SDK_VERSION}"
    );
    Ok(())
}

fn pin(root: &Path, source: &Path, binary: &Path, assets: &Path) -> Result<()> {
    let head = crate::release::checkout(root, true)?;
    let file = format!("mcbtodo-{VERSION}-source.tar.gz");
    let source_hash = asset(assets, &file)?;
    // Compare the uncompressed Git archive, independent of gzip version.
    let trusted = tempfile::tempdir()?;
    super::source_archive(root, trusted.path())?;
    let archive = assets.join(&file);
    let unpack = |path: &Path| -> Result<Vec<u8>> {
        let out = Command::new("gzip").arg("-dc").arg(path).output()?;
        ensure!(out.status.success(), "invalid source gzip");
        Ok(out.stdout)
    };
    ensure!(
        unpack(&archive)? == unpack(&trusted.path().join(file))?,
        "source archive differs from the release tag"
    );
    let stem = format!("mcbtodo-{VERSION}");
    super::check_unit(&source_text(
        &archive,
        &stem,
        "crates/platform/assets/mcbtodo-daemon.service",
    )?)?;
    check_lock(
        &source_text(&archive, &stem, "Cargo.lock")?,
        "mcbtodo",
        VERSION,
    )?;
    let x86 = Inputs::load(assets, assets, ARCHES[0], &head)?;
    let arm = Inputs::load(assets, assets, ARCHES[1], &head)?;
    let desktop = x86.version()?;
    let file = format!("mcbtodo-desktop-{desktop}-source.tar.gz");
    let desktop_hash = asset(assets, &file)?;
    ensure!(
        arm.version()? == desktop
            && x86.desktop_source(&desktop_hash)? == arm.desktop_source(&desktop_hash)?,
        "different desktop sources across platforms"
    );
    check_desktop_source(&assets.join(file), desktop)?;
    let x86 = x86.suite_asset(assets, ARCHES[0])?;
    let arm = arm.suite_asset(assets, ARCHES[1])?;
    let mut recipes = Vec::new();
    for dir in [source, binary] {
        let updated = fs::read_to_string(dir.join("PKGBUILD.in"))?
            .replace("@VERSION@", VERSION)
            .replace("@SOURCE_SHA256@", &source_hash)
            .replace("@DESKTOP_VERSION@", desktop)
            .replace("@DESKTOP_SOURCE_SHA256@", &desktop_hash)
            .replace("@DESKTOP_CONTRACT@", &desktop_contract(desktop).to_string())
            .replace("@X86_64_SHA256@", &x86)
            .replace("@AARCH64_SHA256@", &arm);
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("PKGBUILD"), &updated)?;
        let info = srcinfo(tmp.path(), dir == binary)?;
        if dir == source {
            ensure!(
                field(&info, "source")[1].starts_with(&format!("mcbtodo-desktop-{desktop}-source"))
                    && field(&info, "sha256sums") == [&source_hash, &desktop_hash],
                "source recipe must pin both releases"
            );
        }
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
    for key in ["pkgver", "depends", "license", "url"] {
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
            // Build as an AUR checkout: Cargo must not discover the parent
            // core workspace when resolving the independent Desktop package.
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
    fn independent_locks_must_agree_on_release_and_sdk() -> Result<()> {
        check_lock(include_str!("../../../Cargo.lock"), "mcbtodo", VERSION)?;
        let lock = format!(
            r#"
[[package]]
name = "mcbtodo-desktop"
version = "3.2.1"
[[package]]
name = "mcbtodo-client"
version = "{SDK_VERSION}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{}"
"#,
            "a".repeat(64)
        );
        let check = |lock: &str| check_lock(lock, "mcbtodo-desktop", "3.2.1");
        check(&lock)?;
        for bad in [
            lock.replace(SDK_VERSION, "0.0.0"),
            lock.replace("3.2.1", "0.0.0"),
            lock.replace("mcbtodo-client", "other"),
            lock.replace("registry+", "git+"),
            lock.replace("checksum", "missing"),
        ] {
            assert!(check(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn desktop_source_pins_the_sdk_without_local_markdown_or_a_second_ipc_version() -> Result<()> {
        let valid = format!(
            r#"[package]
name = "mcbtodo-desktop"
version = "1.2.3"
[dependencies.mcbtodo-client]
version = "={SDK_VERSION}"
default-features = false
features = ["host", "interactive", "native-agent", "markdown"]
"#
        );
        let check = |text: &str| check_desktop_manifest(text, "1.2.3");
        check(&valid)?;
        for bad in [
            valid.replace("markdown", "markdown-local"),
            valid.replace("false", "true"),
            valid.replace(SDK_VERSION, "0.0.0"),
            format!("{valid}[package.metadata.mcbtodo]\nworkspace-ipc = 999"),
            format!("{valid}[package.metadata.mcbtodo]\nworkspace-ipc = -3.5"),
        ] {
            assert!(check(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn source_requires_matching_release_and_desktop_fonts() -> Result<()> {
        let file = "mcbtodo-1.0.0-source.tar.gz";
        let valid = format!(
            "pkgbase = mcbtodo\npkgname = mcbtodo\npkgver = 1.0.0\narch = x86_64\narch = aarch64\n\
             depends = noto-fonts\ndepends = noto-fonts-cjk\nsource = {file}::{}/releases/download/v1.0.0/{file}\nsha256sums = {}",
            env!("CARGO_PKG_REPOSITORY"),
            "a".repeat(64)
        );
        assert!(validate(&valid, false).is_err(), "missing Desktop release");
        let desktop = "mcbtodo-desktop-3.2.1-source.tar.gz";
        let valid = format!(
            "{valid}\nsource = {desktop}::{}-desktop/releases/download/v3.2.1/{desktop}\nsha256sums = {}",
            env!("CARGO_PKG_REPOSITORY"),
            "b".repeat(64)
        );
        validate(&valid, false)?;
        for bad in [
            "-desktop/releases",
            "v3.2.1/",
            &"b".repeat(64),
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
                "source_{arch} = mcbtodo-suite-1.0.0-linux-{arch}.tar.gz::{}/releases/download/v1.0.0/mcbtodo-suite-linux-{arch}.tar.gz\nsha256sums_{arch} = {}\n",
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
