//! Optional Linux suite assembled from two independently released archives.
use crate::engineering::{PROGRAMS, digest, run};
use crate::package::{check_elf, check_entry, check_unit, check_version, write_checksum};
use anyhow::{Context, Result, ensure};
use mcbtodo_client::{CORE_VERSION, SDK_VERSION, WORKSPACE_IPC};
use serde_json::{Value, json};
use std::{
    env::consts::ARCH,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const URL: &str = env!("CARGO_PKG_REPOSITORY");
const CORE: &str = "mcbtodo";
const DESKTOP: &str = "mcbtodo-desktop";
const ENTRY: &str = "usr/share/applications/mcbtodo.desktop";
const VERSION_FILE: &str = "usr/share/doc/mcbtodo/version";
const SUMMARY: &str = "Local-first work planner with desktop and terminal clients";
const CORE_FILES: &[&str] = &[
    "usr/bin/mcbtodo",
    "usr/lib/systemd/user/mcbtodo-daemon.service",
    "usr/share/licenses/mcbtodo/LICENSE",
    "usr/share/licenses/mcbtodo/third-party-notices.md",
];
const DESKTOP_FILES: &[&str] = &[
    "usr/bin/mcbtodo-desktop",
    ENTRY,
    "usr/share/doc/mcbtodo-desktop/README.md",
    "usr/share/doc/mcbtodo-desktop/requires.json",
    "usr/share/licenses/mcbtodo-desktop/LICENSE",
    "usr/share/licenses/mcbtodo-desktop/third-party-notices.md",
];

fn stdout(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("launching {cmd:?}"))?;
    ensure!(
        out.status.success(),
        "{cmd:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

pub(crate) fn asset(dir: &Path, file: &str) -> Result<String> {
    let sum = digest(&dir.join(file))?;
    let sidecar = fs::read_to_string(dir.join(format!("{file}.sha256")))?;
    ensure!(
        sidecar.trim_end() == format!("{sum}  {file}"),
        "checksum or name mismatch for {file}"
    );
    Ok(sum)
}

fn manifest(dir: &Path, file: &str) -> Result<Value> {
    asset(dir, file)?;
    Ok(serde_json::from_slice(&fs::read(dir.join(file))?)?)
}

pub(crate) fn desktop_version(tag: &str) -> Result<&str> {
    let version = tag.strip_prefix('v').context("missing desktop v tag")?;
    let mut parts = version.split('.');
    for _ in 0..3 {
        let n = parts.next().context("incomplete desktop release version")?;
        ensure!(
            n.parse::<u64>()?.to_string() == n,
            "invalid desktop version"
        );
    }
    ensure!(parts.next().is_none(), "unexpected desktop release tag");
    Ok(version)
}

pub(crate) fn desktop_contract(version: &str) -> Value {
    json!({
        "version": version, "core": CORE_VERSION,
        "sdk": SDK_VERSION, "workspace_ipc": WORKSPACE_IPC,
    })
}

pub(crate) struct Inputs {
    core: Value,
    desktop: Value,
}

impl Inputs {
    pub(crate) fn load(core: &Path, desktop: &Path, arch: &str, head: &str) -> Result<Self> {
        let pair = Self {
            core: manifest(core, &format!("provenance-linux-{arch}.json"))?,
            desktop: manifest(desktop, &format!("provenance-desktop-linux-{arch}.json"))?,
        };
        pair.verify(arch, head)?;
        Ok(pair)
    }

    fn verify(&self, arch: &str, head: &str) -> Result<()> {
        for (name, record) in [(CORE, &self.core), (DESKTOP, &self.desktop)] {
            let commit = record["commit"]
                .as_str()
                .context("missing release commit")?;
            ensure!(
                record["repository"] == format!("MCB-SMART-BOY/{name}")
                    && commit.len() == 40
                    && commit.bytes().all(|b| b.is_ascii_hexdigit())
                    && record["platform"] == format!("linux-{arch}")
                    && record["profile"] == "release"
                    && record["binary_sha256"]
                        .as_object()
                        .is_some_and(|b| b.len() == 1)
                    && record["binary_sha256"][name].is_string()
                    && record["asset_sha256"][format!("{name}-linux-{arch}.tar.gz")].is_string(),
                "wrong {name} release provenance for linux-{arch}"
            );
        }
        ensure!(
            VERSION == CORE_VERSION
                && self.core["commit"] == head
                && self.core["tag"] == format!("v{VERSION}")
                && self.core["versions"][CORE] == VERSION
                && self.core["versions"]["mcbtodo-client"] == SDK_VERSION
                && self.core["core_features"] == json!(["default", "meros-graph"])
                && self.core["workspace_ipc"] == WORKSPACE_IPC
                && self.desktop["core"] == CORE_VERSION
                && self.desktop["sdk"] == SDK_VERSION
                && self.desktop["workspace_ipc"] == WORKSPACE_IPC,
            "suite requires core {CORE_VERSION} at {head} and mcbtodo-client {SDK_VERSION}"
        );
        self.version()?;
        Ok(())
    }

    pub(crate) fn version(&self) -> Result<&str> {
        desktop_version(
            self.desktop["tag"]
                .as_str()
                .context("missing desktop tag")?,
        )
    }

    pub(crate) fn desktop_source(&self, hash: &str) -> Result<&str> {
        let file = format!("mcbtodo-desktop-{}-source.tar.gz", self.version()?);
        ensure!(
            self.desktop["asset_sha256"][file] == hash,
            "unverified desktop source"
        );
        self.desktop["commit"]
            .as_str()
            .context("missing desktop commit")
    }

    fn record(&self, assets: Value) -> Value {
        json!({
            "repository": self.core["repository"], "commit": self.core["commit"],
            "tag": self.core["tag"], "platform": self.core["platform"], "profile": "release",
            "inputs": {CORE: self.core, DESKTOP: self.desktop},
            "binary_sha256": {
                CORE: self.core["binary_sha256"][CORE],
                DESKTOP: self.desktop["binary_sha256"][DESKTOP],
            },
            "asset_sha256": assets
        })
    }

    // AUR may inspect another architecture. Never run the extracted programs here.
    pub(crate) fn suite_asset(&self, dir: &Path, arch: &str) -> Result<String> {
        let stem = format!("mcbtodo-suite-linux-{arch}");
        let file = format!("{stem}.tar.gz");
        let sum = asset(dir, &file)?;
        let record = manifest(dir, &format!("provenance-suite-linux-{arch}.json"))?;
        ensure!(
            record["asset_sha256"][&file] == sum
                && record == self.record(record["asset_sha256"].clone()),
            "wrong suite provenance for {file}"
        );
        let scratch = tempfile::tempdir()?;
        extract(&dir.join(file), scratch.path())?;
        let tree = scratch.path().join(stem);
        ensure!(
            tree.symlink_metadata()?.is_dir() && fs::read_dir(scratch.path())?.count() == 1,
            "unexpected suite archive layout"
        );
        let mut files = [CORE_FILES, DESKTOP_FILES].concat();
        files.push(VERSION_FILE);
        check_files(&tree, &files)?;
        self.check_tree(&tree, arch)?;
        Ok(sum)
    }

    fn check_tree(&self, tree: &Path, arch: &str) -> Result<()> {
        for (name, record) in [(CORE, &self.core), (DESKTOP, &self.desktop)] {
            let file = tree.join("usr/bin").join(name);
            check_elf(&file, arch)?;
            ensure!(
                digest(&file)? == record["binary_sha256"][name],
                "wrong {name} binary for {arch}"
            );
        }
        check_unit(&fs::read_to_string(
            tree.join("usr/lib/systemd/user/mcbtodo-daemon.service"),
        )?)?;
        check_entry_file(&fs::read_to_string(tree.join(ENTRY))?)?;
        let requires: Value = serde_json::from_slice(&fs::read(
            tree.join("usr/share/doc/mcbtodo-desktop/requires.json"),
        )?)?;
        ensure!(
            requires["mcbtodo"] == format!("={VERSION}")
                && requires["workspace_ipc"] == WORKSPACE_IPC
                && fs::read_to_string(tree.join(VERSION_FILE))? == format!("{VERSION}\n"),
            "wrong core version or IPC in suite"
        );
        Ok(())
    }

    fn stage(&self, core: &Path, desktop: &Path, tree: &Path) -> Result<()> {
        for (name, dir, record, files) in [
            (CORE, core, &self.core, CORE_FILES),
            (DESKTOP, desktop, &self.desktop, DESKTOP_FILES),
        ] {
            let file = format!("{name}-linux-{ARCH}.tar.gz");
            ensure!(
                asset(dir, &file)? == record["asset_sha256"][&file],
                "wrong archive for {name}"
            );
            let temp = tempfile::tempdir()?;
            extract(&dir.join(file), temp.path())?;
            check_files(temp.path(), files)?;
            for path in files {
                let dest = tree.join(path);
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::copy(temp.path().join(path), dest)?;
            }
        }
        let stamp = tree.join(VERSION_FILE);
        fs::create_dir_all(stamp.parent().unwrap())?;
        fs::write(&stamp, format!("{VERSION}\n"))?;
        fs::set_permissions(stamp, fs::Permissions::from_mode(0o644))?;
        self.check_tree(tree, ARCH)?;
        run(Command::new("desktop-file-validate").arg(tree.join(ENTRY)))?;
        check_version(&tree.join("usr/bin/mcbtodo"), CORE)?;
        let home = tempfile::tempdir()?;
        let desktop = |flag| {
            stdout(
                Command::new(tree.join("usr/bin/mcbtodo-desktop"))
                    .arg(flag)
                    .env_clear()
                    .env("HOME", home.path())
                    .current_dir(home.path()),
            )
        };
        let version = self.version()?;
        ensure!(
            desktop("--version")? == format!("{DESKTOP} {version}")
                && serde_json::from_str::<Value>(&desktop("--build-info")?)?
                    == desktop_contract(version),
            "desktop binary does not match its version, SDK, core or IPC contract"
        );
        Ok(())
    }
}

pub(crate) fn check_entry_file(desktop: &str) -> Result<()> {
    let (entry, choose) = desktop
        .split_once("[Desktop Action Choose]")
        .context("missing workspace picker action")?;
    for (source, key, target) in [
        (entry, "Exec", "/usr/bin/mcbtodo-desktop --setup"),
        (entry, "TryExec", "/usr/bin/mcbtodo-desktop"),
        (entry, "Actions", "Choose;"),
        (choose, "Exec", "/usr/bin/mcbtodo-desktop --choose"),
    ] {
        check_entry(source, key, target)?;
    }
    Ok(())
}

fn extract(archive: &Path, dir: &Path) -> Result<()> {
    run(Command::new("bsdtar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(dir))
}

// Keep the two inputs disjoint. Neither component may add binaries, redirect
// paths via links or replace files owned by the other package.
fn check_files(root: &Path, files: &[&str]) -> Result<()> {
    let mut dirs = vec![root.to_path_buf()];
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let file = entry?.path();
            let name = file.strip_prefix(root)?;
            let meta = file.symlink_metadata()?;
            if meta.is_dir() {
                ensure!(
                    files.iter().any(|f| Path::new(f).starts_with(name)),
                    "unexpected directory {name:?}"
                );
                dirs.push(file);
            } else {
                ensure!(
                    meta.is_file()
                        && meta.nlink() == 1
                        && files.iter().any(|f| Path::new(f) == name)
                        && meta.mode() & 0o7777
                            == if name.starts_with("usr/bin") {
                                0o755
                            } else {
                                0o644
                            },
                    "unexpected file, mode or link at {name:?}"
                );
                count += 1;
            }
        }
    }
    ensure!(count == files.len(), "incomplete release payload");
    Ok(())
}

fn compare(tree: &Path, extracted: &Path) -> Result<()> {
    for name in [CORE, DESKTOP] {
        let file = extracted.join("usr/bin").join(name);
        ensure!(
            file.symlink_metadata()?.mode() & 0o7777 == 0o755,
            "incorrect mode on {name}"
        );
    }
    run(Command::new("diff")
        .args(["-qr", "--no-dereference"])
        .arg(tree.join("usr"))
        .arg(extracted.join("usr")))
}

fn deb(tree: &Path, archive: &Path, scratch: &Path, arch: &str) -> Result<PathBuf> {
    let dir = scratch.join("debian");
    fs::create_dir(&dir)?;
    let package = dir.join("mcbtodo");
    fs::create_dir(&package)?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("--strip-components=1")
        .arg("-C")
        .arg(&package))?;
    compare(tree, &package)?;
    crate::journeys::daily(&package.join("usr/bin"))?;

    // Read the actual shared object versions from the native build. Libraries
    // loaded at runtime and both GPUI font families are explicit dependencies.
    fs::write(
        dir.join("control"),
        "Source: mcbtodo\n\nPackage: mcbtodo\nArchitecture: any\n",
    )?;
    let bin = package.join("usr/bin");
    let deps = stdout(
        Command::new("dpkg-shlibdeps")
            .current_dir(scratch)
            .arg("-O")
            .args(PROGRAMS.into_iter().chain([DESKTOP]).map(|p| bin.join(p))),
    )?;
    let requires = deps
        .strip_prefix("shlibs:Depends=")
        .context("missing Debian dependencies")?;
    ensure!(
        requires.split(", ").any(|d| d.starts_with("libc6 (>= ")),
        "no glibc version requirement in Debian package"
    );
    let doc = package.join("usr/share/doc/mcbtodo");
    fs::create_dir_all(&doc)?;
    fs::copy(
        package.join("usr/share/licenses/mcbtodo/LICENSE"),
        doc.join("copyright"),
    )?;
    let size = stdout(Command::new("du").arg("-sk").arg(&package))?;
    let kib = size
        .split_whitespace()
        .next()
        .context("missing installed size")?;
    fs::create_dir(package.join("DEBIAN"))?;
    fs::write(package.join("DEBIAN/control"), format!("Package: mcbtodo
Version: {VERSION}-1
Architecture: {arch}
Section: utils
Priority: optional
Maintainer: MCB-SMART-BOY <2720838051@qq.com>
Homepage: {URL}
Installed-Size: {kib}
Depends: {requires}, libfontconfig1, libwayland-client0, libx11-6, libvulkan1, fonts-noto-core, fonts-noto-cjk
Recommends: mesa-vulkan-drivers | vulkan-icd
Description: {SUMMARY}
 Includes the mcbtodo runtime, desktop client and user service definition.
"))?;
    let file = scratch.join(format!("mcbtodo_{VERSION}-1_{arch}.deb"));
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "-Zzstd", "-z8", "--build"])
        .arg(&package)
        .arg(&file))?;
    let metadata = stdout(Command::new("dpkg-deb").arg("--field").arg(&file).args([
        "Package",
        "Version",
        "Architecture",
    ]))?;
    ensure!(
        metadata == format!("Package: mcbtodo\nVersion: {VERSION}-1\nArchitecture: {arch}"),
        "unexpected Debian package metadata: {metadata}"
    );
    let extracted = scratch.join("deb-check");
    run(Command::new("dpkg-deb")
        .arg("-x")
        .arg(&file)
        .arg(&extracted))?;
    compare(&package, &extracted)?;
    Ok(file)
}

fn rpm(tree: &Path, scratch: &Path) -> Result<PathBuf> {
    let spec = scratch.join("mcbtodo.spec");
    // Leave the compiled files byte-identical across formats. RPM still runs
    // ELF dependency generation independently of the packaging host's distro.
    fs::write(
        &spec,
        format!(
            r#"%global debug_package %{{nil}}
%global _build_id_links none
%global __os_install_post %{{nil}}
%global _binary_payload w8.zstdio
Name: mcbtodo
Version: {VERSION}
Release: 1
Summary: {SUMMARY}
License: Apache-2.0
URL: {URL}
Source0: mcbtodo-suite-linux-{ARCH}.tar.gz
Requires: libfontconfig.so.1()(64bit), libwayland-client.so.0()(64bit), libX11.so.6()(64bit), libvulkan.so.1()(64bit)
Requires: font(notosans), font(notosanscjksc)

%description
Desktop client, unified mcbtodo runtime and user service.

%install
mkdir -p "%{{buildroot}}"
tar -xzf "%{{SOURCE0}}" -C "%{{buildroot}}" --strip-components=1

%files
%defattr(-,root,root,-)
/usr/bin/mcbtodo
/usr/bin/mcbtodo-desktop
/usr/lib/systemd/user/mcbtodo-daemon.service
/{ENTRY}
/{VERSION_FILE}
/usr/share/doc/mcbtodo-desktop
%license /usr/share/licenses/mcbtodo-desktop
%license /usr/share/licenses/mcbtodo
"#
        ),
    )?;
    run(Command::new("rpmbuild")
        .arg("--define")
        .arg(format!("_topdir {}", scratch.display()))
        .arg("--define")
        .arg(format!("_sourcedir {}", scratch.display()))
        .arg("-bb")
        .arg(spec))?;
    let file = scratch
        .join("RPMS")
        .join(ARCH)
        .join(format!("mcbtodo-{VERSION}-1.{ARCH}.rpm"));
    let metadata = stdout(
        Command::new("rpm")
            .args(["-qp", "--qf", "%{NAME} %{VERSION}-%{RELEASE} %{ARCH}"])
            .arg(&file),
    )?;
    ensure!(
        metadata == format!("mcbtodo {VERSION}-1 {ARCH}"),
        "unexpected RPM metadata: {metadata}"
    );
    let deps = stdout(Command::new("rpm").arg("-qpR").arg(&file))?;
    ensure!(
        deps.contains("libc.so.6(GLIBC_"),
        "no glibc requirements in RPM"
    );
    let extracted = scratch.join("rpm-check");
    fs::create_dir(&extracted)?;
    let mut producer = Command::new("rpm2cpio")
        .arg(&file)
        .stdout(Stdio::piped())
        .spawn()?;
    let unpacked = run(Command::new("cpio")
        .current_dir(&extracted)
        .args(["-idm", "--no-absolute-filenames"])
        .stdin(producer.stdout.take().unwrap()));
    ensure!(producer.wait()?.success(), "rpm2cpio failed");
    unpacked?;
    compare(tree, &extracted)?;
    Ok(file)
}

pub(crate) fn build(
    root: &Path,
    core_dir: &Path,
    desktop_dir: &Path,
    out_dir: &Path,
) -> Result<()> {
    let arch = match ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        _ => anyhow::bail!("unsupported native desktop architecture: {ARCH}"),
    };
    let head = crate::release::checkout(root, true)?;
    let inputs = Inputs::load(core_dir, desktop_dir, ARCH, &head)?;
    let out = root.join(out_dir);
    ensure!(!out.try_exists()?, "choose a new suite output directory");
    let parent = out.parent().context("missing output parent")?;
    let staging = if parent.starts_with(root) {
        root.join("target")
    } else {
        parent.to_owned()
    };
    fs::create_dir_all(&staging)?;
    let stage_dir = tempfile::tempdir_in(staging.canonicalize()?)?;
    let scratch = stage_dir.path();
    let stem = format!("mcbtodo-suite-linux-{ARCH}");
    let tree = scratch.join(&stem);
    inputs.stage(core_dir, desktop_dir, &tree)?;
    let archive = scratch.join(format!("{stem}.tar.gz"));
    run(Command::new("tar")
        .args([
            "--sort=name",
            "--mtime=@0",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "-czf",
        ])
        .arg(&archive)
        .arg("-C")
        .arg(scratch)
        .arg(stem))?;
    let deb = deb(&tree, &archive, scratch, arch)?;
    let rpm = rpm(&tree, scratch)?;
    let output = scratch.join("dist");
    fs::create_dir(&output)?;
    let mut assets = json!({});
    for artifact in [archive, deb, rpm] {
        let name = artifact
            .file_name()
            .unwrap()
            .to_str()
            .context("non-UTF8 asset")?;
        let to = output.join(name);
        fs::rename(&artifact, &to)?;
        write_checksum(&to)?;
        assets[name] = digest(&to)?.into();
    }
    let record = output.join(format!("provenance-suite-linux-{ARCH}.json"));
    fs::write(&record, serde_json::to_vec_pretty(&inputs.record(assets))?)?;
    write_checksum(&record)?;
    ensure!(
        crate::release::checkout(root, true)? == head,
        "core changed during packaging"
    );
    fs::create_dir_all(parent)?;
    ensure!(
        !out.try_exists()?,
        "output directory appeared during packaging"
    );
    fs::rename(output, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suite_binds_the_two_releases_to_the_same_sdk_and_platform() -> Result<()> {
        let head = "a".repeat(40);
        let core = json!({
            "commit": head, "repository": "MCB-SMART-BOY/mcbtodo",
            "tag": format!("v{VERSION}"), "platform": "linux-aarch64", "profile": "release",
            "versions": {"mcbtodo": VERSION, "mcbtodo-client": SDK_VERSION},
            "core_features": ["default", "meros-graph"], "workspace_ipc": WORKSPACE_IPC,
            "binary_sha256": {"mcbtodo": "a".repeat(64)},
            "asset_sha256": {"mcbtodo-linux-aarch64.tar.gz": "b".repeat(64)}
        });
        let desktop = json!({
            "commit": "b".repeat(40), "repository": "MCB-SMART-BOY/mcbtodo-desktop",
            "tag": "v1.2.3", "platform": "linux-aarch64", "profile": "release",
            "sdk": SDK_VERSION, "core": CORE_VERSION, "workspace_ipc": WORKSPACE_IPC, "binary_sha256": {"mcbtodo-desktop": "c".repeat(64)},
            "asset_sha256": {
                "mcbtodo-desktop-linux-aarch64.tar.gz": "d".repeat(64),
                "mcbtodo-desktop-1.2.3-source.tar.gz": "e".repeat(64)
            },
        });
        let mut pair = Inputs { core, desktop };
        pair.verify("aarch64", &head)?;
        assert_eq!(pair.version()?, "1.2.3");
        assert_eq!(pair.desktop_source(&"e".repeat(64))?, "b".repeat(40));
        assert!(pair.desktop_source(&"d".repeat(64)).is_err());
        assert!(pair.verify("x86_64", &head).is_err());
        assert!(pair.verify("aarch64", &"c".repeat(40)).is_err());
        let record = pair.record(json!({}));
        assert_eq!(record["inputs"][DESKTOP], pair.desktop);
        assert_eq!(record["binary_sha256"][CORE], "a".repeat(64));
        for (key, bad) in [
            ("profile", "debug"),
            ("sdk", "0.0.0"),
            ("core", "0.0.0"),
            ("platform", "linux-x86_64"),
            ("repository", "MCB-SMART-BOY/mcbtodo"),
            ("commit", "dirty"),
            ("tag", "v1.2.3/path"),
        ] {
            let original = pair.desktop[key].take();
            pair.desktop[key] = json!(bad);
            assert!(pair.verify("aarch64", &head).is_err(), "{key}");
            pair.desktop[key] = original;
        }
        pair.core["versions"]["mcbtodo-client"] = json!("0.0.0");
        assert!(pair.verify("aarch64", &head).is_err());
        pair.core["versions"]["mcbtodo-client"] = json!(SDK_VERSION);
        for invalid in [json!(0), json!(-3.5), json!(999), Value::Null] {
            pair.desktop["workspace_ipc"] = invalid;
            assert!(pair.verify("aarch64", &head).is_err());
        }
        pair.desktop["workspace_ipc"] = json!(WORKSPACE_IPC);
        pair.verify("aarch64", &head)?;
        pair.desktop["binary_sha256"][CORE] = json!("b".repeat(64));
        assert!(pair.verify("aarch64", &head).is_err());
        Ok(())
    }

    #[test]
    fn an_archive_cannot_install_the_other_program_or_links() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let bin = dir.join("usr/bin");
        fs::create_dir_all(&bin)?;
        let file = bin.join(DESKTOP);
        fs::write(&file, b"fixture")?;
        let check = || check_files(dir, &["usr/bin/mcbtodo-desktop"]);
        assert!(check().is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
        check()?;
        fs::copy(&file, bin.join(CORE))?;
        assert!(check().is_err());
        fs::remove_file(bin.join(CORE))?;
        let original = tempfile::NamedTempFile::new()?;
        fs::remove_file(&file)?;
        std::os::unix::fs::symlink(original.path(), &file)?;
        assert!(check().is_err());
        Ok(())
    }
}
