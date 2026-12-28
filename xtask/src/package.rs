#[cfg(target_os = "linux")]
use std::{env::consts::ARCH, os::unix::fs::PermissionsExt, path::PathBuf};
use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub(crate) fn crate_check(root: &Path, publish_dry_run: bool) -> Result<()> {
    use crate::engineering::{cargo, run};

    let head = crate::release::checkout(root, false)?;
    let packages = ["--workspace", "--locked", "--exclude", "mcbtodo-xtask"];
    run(cargo(root).arg("package").args(packages))?;
    ensure!(
        crate::release::checkout(root, false)? == head,
        "checkout changed during cargo package"
    );
    verify_archives(root, &head)?;
    if publish_dry_run {
        // The package step has already compiled the extracted archives.
        run(cargo(root)
            .args(["publish", "--dry-run", "--no-verify"])
            .args(packages))?;
    }
    Ok(())
}

pub(crate) fn verify_crate_packages(root: &Path) -> Result<()> {
    let head = crate::release::checkout(root, false)?;
    verify_archives(root, &head)
}

fn verify_archives(root: &Path, head: &str) -> Result<()> {
    let metadata = crate::engineering::metadata(root)?;
    let archives = Path::new(
        metadata["target_directory"]
            .as_str()
            .context("missing target directory")?,
    )
    .join("package");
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
        let version = package["version"]
            .as_str()
            .context("missing package version")?;
        let stem = format!("{name}-{version}");
        let archive = archives.join(format!("{stem}.crate"));
        let read = |file: &str| -> Result<Vec<u8>> {
            let output = Command::new("tar")
                .arg("-xOf")
                .arg(&archive)
                .arg(format!("{stem}/{file}"))
                .output()?;
            ensure!(
                output.status.success(),
                "cannot read {file} from {}. Run cargo package first",
                archive.display()
            );
            Ok(output.stdout)
        };
        ensure!(
            read("LICENSE")? == workspace_license,
            "wrong packaged LICENSE for {name}"
        );
        ensure!(
            read("Cargo.toml.orig")? == fs::read(manifest_path)?,
            "wrong manifest for {name}"
        );
        let normalized: toml::Table = toml::from_str(&String::from_utf8(read("Cargo.toml")?)?)?;
        ensure!(
            normalized["package"]["name"].as_str() == Some(name)
                && normalized["package"]["version"].as_str() == Some(version),
            "normalized package identity differs from Cargo metadata for {name}"
        );
        let path = Path::new(manifest_path)
            .parent()
            .unwrap()
            .strip_prefix(root)?;
        crate::release::check_vcs(&read(".cargo_vcs_info.json")?, head, path)?;
        println!("verified {name} {version} from {head} with Apache-2.0 LICENSE");
        verified += 1;
    }

    ensure!(verified > 0, "workspace contains no publishable packages");
    Ok(())
}

#[cfg(target_os = "linux")]
fn stage(root: &Path, bin_dir: &Path, staging: &Path) -> Result<()> {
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
        let path = staging.join(dir);
        fs::create_dir(&path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    for (source, destination, mode) in [
        (bin_dir.join("mcbtodo"), "usr/bin/mcbtodo", 0o755),
        (
            root.join("crates/platform/assets/mcbtodo-daemon.service"),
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
        let destination = staging.join(destination);
        fs::copy(&source, &destination).with_context(|| format!("staging {}", source.display()))?;
        fs::set_permissions(destination, fs::Permissions::from_mode(mode))?;
    }

    check_payload(&staging.join("usr"), ARCH)
}

#[cfg(target_os = "linux")]
pub(crate) fn check_payload(usr: &Path, arch: &str) -> Result<()> {
    let bin = usr.join("bin");
    let path = bin.join("mcbtodo");
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        "expected a regular executable at {}",
        path.display()
    );
    check_elf(&path, arch)?;
    ensure!(
        fs::read_dir(&bin)?.count() == 1,
        "unexpected programs in {}",
        bin.display()
    );
    check_unit(&fs::read_to_string(
        usr.join("lib/systemd/user/mcbtodo-daemon.service"),
    )?)
}

// Only probe trusted native inputs. check_payload also inspects foreign
// architectures when pinning releases and must never execute their contents.
#[cfg(target_os = "linux")]
pub(crate) fn stage_native(root: &Path, bin_dir: &Path, staging: &Path) -> Result<()> {
    stage(root, bin_dir, staging)?;
    let core = staging.join("usr/bin/mcbtodo").canonicalize()?;
    let home = tempfile::tempdir()?;
    // Split and unified builds can report the same version. Require the
    // public commands referenced by the packaged unit and installer.
    for role in ["serve", "service install"] {
        let output = Command::new(&core)
            .args(role.split_ascii_whitespace())
            .arg("--help")
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .output()
            .with_context(|| format!("checking mcbtodo {role} --help"))?;
        let usage = format!("Usage: mcbtodo {role} [OPTIONS]");
        ensure!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line == usage),
            "{} is not a unified runtime: expected `mcbtodo {role} --help` to print `{usage}`",
            bin_dir.join("mcbtodo").display()
        );
    }
    check_version(&core, "mcbtodo", env!("CARGO_PKG_VERSION"))?;
    crate::release::check_core_contract(&core, env!("CARGO_PKG_VERSION"))?;
    ensure!(
        fs::read_dir(home.path())?.next().is_none(),
        "help wrote to the temporary HOME"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn check_version(path: &Path, name: &str, version: &str) -> Result<()> {
    let home = tempfile::tempdir()?;
    let output = Command::new(path.canonicalize()?)
        .arg("--version")
        .env_clear()
        .env("HOME", home.path())
        .current_dir(home.path())
        .output()?;
    let expected = format!("{name} {version}");
    ensure!(
        output.status.success() && output.stdout.trim_ascii() == expected.as_bytes(),
        "{} expected {expected}, got {}",
        path.display(),
        String::from_utf8_lossy(&output.stdout).trim()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn build(root: &Path, bin_dir: &Path, out_dir: &Path) -> Result<PathBuf> {
    ensure!(
        matches!(ARCH, "aarch64" | "x86_64"),
        "packaging requires a native Linux aarch64 or x86_64 build"
    );
    let staging = tempfile::tempdir().context("creating package staging directory")?;
    stage_native(root, bin_dir, staging.path())?;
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
pub(crate) fn write_checksum(path: &Path) -> Result<()> {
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
    use crate::engineering::{build as compile, report};
    let fixtures = crate::engineering::sources(root)?;
    report(root);
    let bin = compile(root, true)?;
    exercise(root, &bin, out, sandbox)?;
    ensure!(
        fixtures == crate::engineering::sources(root)?,
        "release check changed source fixtures"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn exercise(root: &Path, bin: &Path, out: &Path, sandbox: bool) -> Result<()> {
    use crate::engineering::{fingerprints, run};
    let hashes = fingerprints(bin)?;
    let archive = build(root, bin, out)?;
    write_checksum(&archive)?;
    let staging = tempfile::tempdir()?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(staging.path()))?;
    for (from, to) in [
        (
            "crates/platform/assets/mcbtodo-daemon.service",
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
    check_payload(&staging.path().join("usr"), ARCH)?;
    ensure!(
        hashes == fingerprints(&installed)?,
        "packaged executable mismatch"
    );
    crate::recovery::check(&installed)?;
    if sandbox {
        crate::recovery::install::check(&staging.path().join("usr"))?;
    }
    crate::journeys::daily(&installed)?;
    crate::journeys::replay::current(root, &installed)?;
    crate::journeys::shell::run(&installed)?;
    crate::smoke::run(root, &installed, sandbox)?;
    println!("Verified {}", archive.display());
    Ok(())
}

#[cfg(target_os = "linux")]
const REQUIRED_SOURCE: &[&str] = &[
    "Cargo.lock",
    "rust-toolchain.toml",
    "CONTRIBUTING.md",
    "apps/mcbtodo/src/main.rs",
    "crates/client/src/lib.rs",
    "crates/platform/assets/mcbtodo-daemon.service",
    "examples/sdk-daily/Cargo.toml",
    "examples/sdk-daily/Cargo.lock",
    "examples/sdk-daily/tests/roundtrip.rs",
    "README.md",
    "assets/brand/logo-light.svg",
    "assets/brand/logo-dark.svg",
    "docs/README.md",
    "docs/first-project.md",
    "docs/images/film-before.png",
    "docs/images/film-done.png",
    "docs/compatibility.md",
    "docs/migration.md",
    "docs/workspace-segments.md",
    "docs/tui-daily.md",
    "docs/mcp-first-run.md",
    "docs/client-sdk.md",
    "docs/human-led-work.md",
    "docs/release-0.12.md",
    "docs/error-contract.md",
    "docs/third-party-notices.md",
    "deploy/systemd/README.md",
    "distro/README.md",
    "examples/README.md",
    "examples/sdk-daily/README.md",
];

#[cfg(target_os = "linux")]
fn check_source_entries(entries: &str) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    for path in REQUIRED_SOURCE {
        let expected = format!("mcbtodo-{version}/{path}");
        ensure!(
            entries.lines().any(|entry| entry == expected),
            "source archive is missing {path}"
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn source_tar(root: &Path, commit: &str, out: &Path) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    // AUR verifies the exact bytes of an older release from its Git tree.
    // Never select that release's files using the working copy's guide.
    let guide = Command::new("git")
        .current_dir(root)
        .args([
            "ls-tree",
            "--name-only",
            commit,
            "--",
            "docs/first-project.md",
        ])
        .output()?;
    ensure!(guide.status.success(), "cannot inspect source tree");
    let mut git = Command::new("git");
    git.current_dir(root)
        .arg("archive")
        .arg(format!("--prefix=mcbtodo-{version}/"))
        .args([
            "--format=tar",
            commit,
            "--",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "LICENSE",
            "README.md",
            "CONTRIBUTING.md",
            ".cargo",
            "apps",
            "crates",
            "xtask",
            "examples/sdk-daily",
            "distro/nix",
        ]);
    if guide.stdout.is_empty() {
        git.args([
            "docs/human-led-work.md",
            "docs/release-0.12.md",
            "docs/error-contract.md",
            "docs/third-party-notices.md",
        ]);
    } else {
        git.args([
            "SECURITY.md",
            ":(glob)docs/**/*.md",
            "docs/contracts/schema",
            "docs/contracts/vectors",
            "docs/images/sqlite-approval.png",
            "docs/images/film-before.png",
            "docs/images/film-done.png",
            "assets/brand/logo-light.svg",
            "assets/brand/logo-dark.svg",
            "deploy/systemd/README.md",
            "distro/README.md",
            "distro/aur/README.md",
            "examples/README.md",
            "examples/workflow",
        ]);
    }
    crate::engineering::run(git.stdout(std::process::Stdio::from(fs::File::create(out)?)))
}

#[cfg(target_os = "linux")]
pub(crate) fn source_archive(root: &Path, out: &Path) -> Result<()> {
    use crate::engineering::run;
    use std::process::Stdio;
    check_launchers(root)?;
    let version = env!("CARGO_PKG_VERSION");
    let commit = crate::release::checkout(root, true)?;
    fs::create_dir_all(out)?;
    let tar = tempfile::NamedTempFile::new_in(out)?;
    source_tar(root, &commit, tar.path())?;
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
    check_source_entries(std::str::from_utf8(&listed.stdout)?)?;
    let archive = out.join(format!("mcbtodo-{version}-source.tar.gz"));
    pending.persist(&archive)?;
    write_checksum(&archive)
}

#[cfg(target_os = "linux")]
pub(crate) fn check_entry(source: &str, key: &str, target: &str) -> Result<()> {
    let values = source.lines().filter_map(|line| {
        let (field, value) = line.split_once('=')?;
        (field.trim() == key).then_some(value.trim())
    });
    ensure!(values.eq([target]), "expected exactly one {key}={target}");
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn check_unit(unit: &str) -> Result<()> {
    check_entry(unit, "ExecStart", "/usr/bin/mcbtodo serve")
}

#[cfg(target_os = "linux")]
fn check_launchers(root: &Path) -> Result<()> {
    check_unit(&fs::read_to_string(
        root.join("crates/platform/assets/mcbtodo-daemon.service"),
    )?)
}

#[cfg(target_os = "linux")]
mod aur;
#[cfg(target_os = "linux")]
pub(crate) use aur::aur;

#[cfg(target_os = "linux")]
pub(crate) fn check_elf(path: &Path, arch: &str) -> Result<()> {
    use std::io::Read;
    let machine = match arch {
        "x86_64" => 62_u16, // EM_X86_64
        "aarch64" => 183,   // EM_AARCH64
        _ => anyhow::bail!("unsupported architecture: {arch}"),
    };
    let mut header = [0u8; 20];
    fs::File::open(path)?.read_exact(&mut header)?;
    ensure!(
        &header[..6] == b"\x7fELF\x02\x01" && header[18..] == machine.to_le_bytes(),
        "{} is not a little-endian ELF64 for {arch}",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(target_os = "linux")]
    #[test]
    fn source_includes_the_offline_guide() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        if !root.join(".git").exists() {
            for path in REQUIRED_SOURCE {
                ensure!(root.join(path).is_file(), "missing unpacked guide: {path}");
            }
            return Ok(());
        }
        let tar = tempfile::NamedTempFile::new()?;
        source_tar(root, "HEAD", tar.path())?;
        let output = Command::new("tar").arg("-tf").arg(tar.path()).output()?;
        ensure!(output.status.success(), "cannot list source tar");
        let entries = String::from_utf8(output.stdout)?;
        check_source_entries(&entries)?;
        let prefix = format!("mcbtodo-{}/", env!("CARGO_PKG_VERSION"));
        // Reconstruction of a legacy AUR input must never allow a new
        // source release to silently omit the guide.
        let incomplete = entries.replace(&format!("{prefix}docs/first-project.md\n"), "");
        assert!(check_source_entries(&incomplete).is_err());
        for path in ["tests/", "benchmarks/", "evidence/", ".agents/", ".github/"] {
            let omitted = format!("{prefix}{path}");
            ensure!(
                !entries.lines().any(|entry| entry.starts_with(&omitted)),
                "unexpected source input: {path}"
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn user_service_starts_the_installed_core() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        check_launchers(root)?;
        assert!(check_unit("ExecStart=mcbtodo serve").is_err());
        assert!(check_unit("ExecStart=/usr/bin/mcbtodo serve\nExecStart=other").is_err());
        Ok(())
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn package_exposes_only_the_core() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let build = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        symlink(std::env::current_exe()?, build.path().join("mcbtodo"))?;
        for stale in ["mcb", "mcbtodo-daemon", "mcbtodo-worker"] {
            fs::write(build.path().join(stale), b"obsolete")?;
        }
        // This native ELF is a test harness with generic --help. It passes
        // static inspection but cannot serve as the packaged runtime.
        let rejected = tempfile::tempdir()?;
        let err = stage_native(root, build.path(), rejected.path()).unwrap_err();
        assert!(err.to_string().contains("mcbtodo serve --help"), "{err:#}");
        stage(root, build.path(), staged.path())?;
        let usr = staged.path().join("usr");
        let bin = usr.join("bin");
        assert!(bin.join("mcb").symlink_metadata().is_err());
        assert!(!bin.join("mcbtodo-daemon").exists());
        assert!(!bin.join("mcbtodo-worker").exists());

        check_payload(&usr, ARCH)?;
        fs::copy(bin.join("mcbtodo"), bin.join("extra"))?;
        assert!(check_payload(&usr, ARCH).is_err());
        fs::remove_file(bin.join("extra"))?;
        symlink("mcbtodo", bin.join("mcb"))?;
        assert!(check_payload(&usr, ARCH).is_err());
        fs::remove_file(bin.join("mcb"))?;
        fs::hard_link(bin.join("mcbtodo"), bin.join("mcb"))?;
        assert!(check_payload(&usr, ARCH).is_err());
        Ok(())
    }

    #[test]
    fn publish_order_rejects_sibling_dependencies() -> Result<()> {
        let mut graph = json!({"packages":[{"name":"consumer","dependencies":[
            {"name":"meros","path":"../meros/crates/meros","req":"^0.5.0"},
            {"name":"meros-dag","path":"../meros/crates/mechanisms/meros-dag","req":"^0.2.0"}
        ]}]});
        assert!(order(&graph).is_err());
        for dep in graph["packages"][0]["dependencies"].as_array_mut().unwrap() {
            dep.as_object_mut().unwrap().remove("path");
        }
        assert_eq!(order(&graph)?, ["consumer"]);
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
