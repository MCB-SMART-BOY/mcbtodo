#[cfg(target_os = "linux")]
use std::{env::consts::ARCH, os::unix::fs::PermissionsExt, path::PathBuf};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub fn verify_crate_packages(root: &Path) -> Result<()> {
    let metadata = crate::engineering::metadata(root)?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata has no packages array")?;
    let workspace_license = fs::read(root.join("LICENSE")).context("reading workspace LICENSE")?;
    let mut verified = 0usize;

    for package in packages {
        let name = package["name"]
            .as_str()
            .context("workspace package has no name")?;
        if package["publish"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }

        ensure!(
            name.starts_with("mcbtodo-") || name == "mcbtodo",
            "publishable package {name} does not follow the mcbtodo naming convention"
        );
        ensure!(
            package["license"].as_str() == Some("Apache-2.0"),
            "publishable package {name} must declare Apache-2.0"
        );
        let manifest_path = package["manifest_path"]
            .as_str()
            .context("workspace package has no manifest path")?;
        let package_license = Path::new(manifest_path)
            .parent()
            .context("package manifest has no parent directory")?
            .join("LICENSE");
        ensure!(
            fs::read(&package_license).with_context(|| format!("reading license for {name}"))?
                == workspace_license,
            "publishable package {name} LICENSE differs from the workspace license"
        );
        let output = cargo_output(
            root,
            &[
                "package",
                "--list",
                "--package",
                name,
                "--locked",
                "--no-verify",
                "--allow-dirty",
            ],
        )
        .with_context(|| format!("listing packaged files for {name}"))?;
        let files = String::from_utf8(output.stdout)
            .with_context(|| format!("Cargo emitted non-UTF-8 package listing for {name}"))?;
        ensure!(
            files.lines().any(|line| line == "LICENSE"),
            "publishable package {name} does not include LICENSE in its archive"
        );
        println!("verified {name}: Apache-2.0 metadata and LICENSE archive entry");
        verified += 1;
    }

    ensure!(verified > 0, "workspace contains no publishable packages");
    Ok(())
}

fn cargo_output(root: &Path, args: &[&str]) -> Result<Output> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(args)
        .output()
        .with_context(|| format!("starting cargo {}", args[0]))?;
    ensure!(
        output.status.success(),
        "cargo {} failed: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output)
}

#[cfg(target_os = "linux")]
pub fn build(root: &Path, bin_dir: &Path, out_dir: &Path) -> Result<PathBuf> {
    ensure!(
        matches!(ARCH, "aarch64" | "x86_64"),
        "packaging requires a native Linux aarch64 or x86_64 build"
    );
    let staging = tempfile::tempdir().context("creating package staging directory")?;
    for dir in [
        "usr",
        "usr/bin",
        "usr/lib",
        "usr/lib/systemd",
        "usr/lib/systemd/user",
        "usr/share",
        "usr/share/licenses",
        "usr/share/licenses/mcbtodo",
    ] {
        let path = staging.path().join(dir);
        fs::create_dir(&path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    for (source, destination, mode) in [
        (bin_dir.join("mcb"), "usr/bin/mcb", 0o755),
        (bin_dir.join("mcbtodo"), "usr/bin/mcbtodo", 0o755),
        (
            bin_dir.join("mcbtodo-daemon"),
            "usr/bin/mcbtodo-daemon",
            0o755,
        ),
        (
            bin_dir.join("mcbtodo-worker"),
            "usr/bin/mcbtodo-worker",
            0o755,
        ),
        (
            root.join("apps/mcbtodo-daemon/assets/mcbtodo-daemon.service"),
            "usr/lib/systemd/user/mcbtodo-daemon.service",
            0o644,
        ),
        (
            root.join("LICENSE"),
            "usr/share/licenses/mcbtodo/LICENSE",
            0o644,
        ),
        (
            root.join("docs/third-party-notices.md"),
            "usr/share/licenses/mcbtodo/third-party-notices.md",
            0o644,
        ),
    ] {
        let destination = staging.path().join(destination);
        fs::copy(&source, &destination).with_context(|| format!("staging {}", source.display()))?;
        fs::set_permissions(destination, fs::Permissions::from_mode(mode))?;
    }

    fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let archive = out_dir.join(format!("mcbtodo-linux-{ARCH}.tar.gz"));
    let pending = tempfile::NamedTempFile::new_in(out_dir)?;
    let status = Command::new("tar")
        .args(["--owner=0", "--group=0", "--numeric-owner"])
        .arg("-czf")
        .arg(pending.path())
        .arg("-C")
        .arg(staging.path())
        .arg("usr")
        .status()
        .context("starting tar")?;
    ensure!(status.success(), "tar exited with {status}");
    pending
        .persist(&archive)
        .with_context(|| format!("publishing {}", archive.display()))?;
    Ok(archive)
}

/// Cargo resolves versioned dev dependencies when preparing each crate's
/// lockfile. Only path-only dev dependencies disappear from the archive.
fn order(metadata: &Value) -> Result<Vec<String>> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut graph = BTreeMap::new();
    for pkg in metadata["packages"]
        .as_array()
        .context("missing Cargo packages")?
    {
        if pkg["publish"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let name = pkg["name"].as_str().context("missing package name")?;
        let deps = pkg["dependencies"]
            .as_array()
            .context("missing dependencies")?
            .iter()
            .filter(|d| d["path"].is_string() && (d["kind"] != "dev" || d["req"] != "*"))
            .map(|d| d["name"].as_str().context("unnamed dependency"))
            .collect::<Result<BTreeSet<_>>>()?;
        graph.insert(name, deps);
    }
    let mut sorted = Vec::new();
    while !graph.is_empty() {
        let name = *graph
            .iter()
            .find(|(_, ds)| ds.is_empty())
            .with_context(|| {
                format!("dependency cycle or unpublished local dependency: {graph:?}")
            })?
            .0;
        graph.remove(name);
        for deps in graph.values_mut() {
            deps.remove(name);
        }
        sorted.push(name.to_owned());
    }
    ensure!(!sorted.is_empty(), "no publishable packages");
    Ok(sorted)
}

pub(crate) fn publish_plan(root: &Path, from: Option<&str>) -> Result<()> {
    let names = order(&crate::engineering::metadata(root)?)?;
    let start = match from {
        Some(first) => names
            .iter()
            .position(|name| name == first)
            .context("unknown publishable package")?,
        None => 0,
    };
    for name in &names[start..] {
        println!("{name}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn write_checksum(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .unwrap()
        .to_str()
        .context("non-UTF-8 archive name")?;
    let expected = crate::engineering::digest(path)?;
    let checksum = path.with_file_name(format!("{name}.sha256"));
    fs::write(&checksum, format!("{expected}  {name}\n"))?;
    crate::engineering::run(
        Command::new("sha256sum")
            .current_dir(path.parent().unwrap())
            .arg("--check")
            .arg(checksum),
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn release_check(root: &Path, out: &Path, sandbox: bool) -> Result<()> {
    use crate::engineering::{build as compile, fingerprints, report, run};
    let fixtures = crate::engineering::sources(root)?;
    report(root);
    let bin = compile(root, true)?;
    let hashes = fingerprints(&bin)?;
    let archive = build(root, &bin, out)?;
    write_checksum(&archive)?;
    let staging = tempfile::tempdir()?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(staging.path()))?;
    for (from, to) in [
        (
            "apps/mcbtodo-daemon/assets/mcbtodo-daemon.service",
            "usr/lib/systemd/user/mcbtodo-daemon.service",
        ),
        ("LICENSE", "usr/share/licenses/mcbtodo/LICENSE"),
        (
            "docs/third-party-notices.md",
            "usr/share/licenses/mcbtodo/third-party-notices.md",
        ),
    ] {
        ensure!(
            fs::read(root.join(from))? == fs::read(staging.path().join(to))?,
            "archive mismatch for {from}"
        );
    }
    let installed = staging.path().join("usr/bin");
    ensure!(
        hashes == fingerprints(&installed)?,
        "packaged executable mismatch"
    );
    crate::journeys::daily(&installed)?;
    crate::journeys::shell::run(&installed)?;
    crate::smoke::run(root, &installed, sandbox)?;
    ensure!(
        fixtures == crate::engineering::sources(root)?,
        "release check changed source fixtures"
    );
    println!("Verified {}", archive.display());
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn source_archive(root: &Path, out: &Path) -> Result<()> {
    use crate::engineering::run;
    use std::process::Stdio;
    check_launchers(root)?;
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("refs/tags/v{version}");
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let output = Command::new("git").current_dir(root).args(args).output()?;
        ensure!(output.status.success(), "git {args:?} failed");
        Ok(output.stdout)
    };
    ensure!(
        git(&["rev-parse", "HEAD"])?
            == git(&["rev-parse", "--verify", &format!("{tag}^{{commit}}")])?,
        "HEAD must be exactly v{version}"
    );
    ensure!(
        git(&["status", "--porcelain", "--untracked-files=all"])?.is_empty(),
        "release checkout must be clean"
    );
    fs::create_dir_all(out)?;
    let tar = tempfile::NamedTempFile::new_in(out)?;
    run(Command::new("git")
        .current_dir(root)
        .arg("archive")
        .arg(format!("--prefix=mcbtodo-{version}/"))
        .args([
            "--format=tar",
            "HEAD",
            "Cargo.toml",
            "Cargo.lock",
            "LICENSE",
            "README.md",
            "docs/third-party-notices.md",
            ".cargo",
            "apps",
            "crates",
            "xtask",
            "desktop",
            "distro/desktop/mcbtodo.desktop",
        ])
        .stdout(Stdio::from(tar.reopen()?)))?;
    let pending = tempfile::NamedTempFile::new_in(out)?;
    run(Command::new("gzip")
        .arg("-nc")
        .arg(tar.path())
        .stdout(Stdio::from(pending.reopen()?)))?;
    // Check the release input before persisting the archive or its checksum.
    let listed = Command::new("tar")
        .args(["-tzf"])
        .arg(pending.path())
        .output()
        .context("list source archive")?;
    ensure!(
        listed.status.success(),
        "tar could not list the source archive"
    );
    let entries = std::str::from_utf8(&listed.stdout)?;
    for path in [
        "Cargo.lock",
        "desktop/Cargo.toml",
        "desktop/Cargo.lock",
        "desktop/src/setup.rs",
        "distro/desktop/mcbtodo.desktop",
    ] {
        let expected = format!("mcbtodo-{version}/{path}");
        ensure!(
            entries.lines().any(|entry| entry == expected),
            "source archive is missing {path}"
        );
    }
    let archive = out.join(format!("mcbtodo-{version}-source.tar.gz"));
    pending.persist(&archive)?;
    write_checksum(&archive)
}

#[cfg(target_os = "linux")]
fn check_launchers(root: &Path) -> Result<()> {
    let desktop = fs::read_to_string(root.join("distro/desktop/mcbtodo.desktop"))?;
    let unit = fs::read_to_string(root.join("apps/mcbtodo-daemon/assets/mcbtodo-daemon.service"))?;
    let (entry, choose) = desktop
        .split_once("[Desktop Action Choose]")
        .context("missing workspace picker action")?;
    // A bare name can resolve to an older Cargo installation in the desktop session.
    for (source, key, target) in [
        (entry, "Exec", "/usr/bin/mcbtodo-gui --setup"),
        (entry, "TryExec", "/usr/bin/mcbtodo-gui"),
        (entry, "Actions", "Choose;"),
        (choose, "Exec", "/usr/bin/mcbtodo-gui --choose"),
        (unit.as_str(), "ExecStart", "/usr/bin/mcbtodo-daemon"),
    ] {
        let values = source.lines().filter_map(|line| {
            let (field, value) = line.split_once('=')?;
            (field.trim() == key).then_some(value.trim())
        });
        ensure!(values.eq([target]), "expected exactly one {key}={target}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_aur_source(info: &str) -> Result<()> {
    let fields = info
        .lines()
        .filter_map(|line| line.trim().split_once(" = "));
    let version = fields
        .clone()
        .find(|(key, _)| *key == "pkgver")
        .context("missing AUR pkgver")?
        .1;
    let file = format!("mcbtodo-{version}-source.tar.gz");
    let source = format!(
        "{file}::{}/releases/download/v{version}/{file}",
        env!("CARGO_PKG_REPOSITORY")
    );
    let sources: Vec<_> = fields
        .clone()
        .filter_map(|(key, value)| (key == "source").then_some(value))
        .collect();
    ensure!(sources == [source], "expected the matching release source");
    // The renderer needs a recognizable UI family even with CJK fonts installed.
    for font in ["noto-fonts", "noto-fonts-cjk"] {
        ensure!(
            fields
                .clone()
                .any(|(key, value)| key == "depends" && value == font),
            "desktop package requires {font}"
        );
    }
    let mut sums = fields.filter_map(|(key, value)| (key == "sha256sums").then_some(value));
    ensure!(
        sums.next()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && sums.next().is_none(),
        "expected one SHA-256 checksum for the release source"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn aur(root: &Path, build: bool) -> Result<()> {
    use crate::engineering::run;
    check_launchers(root)?;
    let dir = root.join("distro/aur");
    run(Command::new("bash")
        .current_dir(&dir)
        .args(["-n", "PKGBUILD"]))?;
    let actual = Command::new("makepkg")
        .current_dir(&dir)
        .arg("--printsrcinfo")
        .output()?;
    ensure!(
        actual.status.success() && actual.stdout == fs::read(dir.join(".SRCINFO"))?,
        "makepkg failed or .SRCINFO differs"
    );
    check_aur_source(std::str::from_utf8(&actual.stdout)?)?;
    if build {
        run(Command::new("makepkg")
            .current_dir(&dir)
            .arg("--verifysource"))?;
        run(Command::new("makepkg").current_dir(dir).args([
            "--cleanbuild",
            "--nodeps",
            "--noconfirm",
        ]))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(target_os = "linux")]
    #[test]
    fn packaged_launchers_use_the_installed_executables() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        check_launchers(root)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn aur_requires_the_exact_versioned_source_and_a_real_checksum() -> Result<()> {
        let recipe = format!(
            "pkgver = 1.0.0\n\tdepends = noto-fonts\n\tdepends = noto-fonts-cjk\n\tsource = mcbtodo-1.0.0-source.tar.gz::{}\
             /releases/download/v1.0.0/mcbtodo-1.0.0-source.tar.gz\n\tsha256sums = ",
            env!("CARGO_PKG_REPOSITORY")
        );
        let valid = format!("{recipe}{}", "a".repeat(64));
        check_aur_source(&valid)?;
        assert!(check_aur_source(&valid.replace("depends = noto-fonts\n", "")).is_err());
        assert!(check_aur_source(&valid.replace("download/v", "download/other-")).is_err());
        assert!(check_aur_source(&format!("{recipe}SKIP")).is_err());
        Ok(())
    }

    #[test]
    fn publish_order_preserves_versioned_dev_edges_and_rejects_cycles() -> Result<()> {
        let mut graph = json!({"packages":[
            {"name":"a","dependencies":[{"name":"z","path":"z"}]},
            {"name":"z","dependencies":[{"name":"a","path":"a","kind":"dev","req":"*"}]},
            {"name":"xtask","publish":[],"dependencies":[]}
        ]});
        assert_eq!(order(&graph)?, ["z", "a"]);
        graph["packages"][1]["dependencies"][0]["req"] = json!("^0.3.0");
        assert!(order(&graph).is_err());
        graph["packages"][1]["dependencies"][0]["kind"] = json!("build");
        assert!(order(&graph).is_err());
        graph["packages"][1]["publish"] = json!([]);
        assert!(order(&graph).is_err());
        Ok(())
    }
}
