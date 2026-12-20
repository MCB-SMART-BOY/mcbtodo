//! A single native desktop payload for the AUR binary recipe, Debian and RPM.
use crate::engineering::{PROGRAMS, run};
use crate::package::{check_payload, check_version, stage_native, write_checksum};
use anyhow::{Context, Result, ensure};
use std::{
    env::consts::ARCH,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const URL: &str = env!("CARGO_PKG_REPOSITORY");
const GUI: &str = "mcbtodo-gui";
const ENTRY: &str = "usr/share/applications/mcbtodo.desktop";
pub(crate) const VERSION_FILE: &str = "share/doc/mcbtodo/version";
const SUMMARY: &str = "Local-first work planner with desktop and terminal clients";

fn stdout(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("launching {cmd:?}"))?;
    ensure!(
        out.status.success(),
        "{cmd:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn stage_desktop(root: &Path, bin: &Path, tree: &Path) -> Result<()> {
    fs::create_dir(tree)?;
    stage_native(root, bin, tree)?;
    fs::create_dir(tree.join("usr/share/applications"))?;
    fs::set_permissions(
        tree.join("usr/share/applications"),
        fs::Permissions::from_mode(0o755),
    )?;
    fs::copy(
        root.join("distro/desktop/mcbtodo.desktop"),
        tree.join(ENTRY),
    )?;
    fs::set_permissions(tree.join(ENTRY), fs::Permissions::from_mode(0o644))?;
    run(Command::new("desktop-file-validate").arg(tree.join(ENTRY)))?;
    let gui = tree.join("usr/bin").join(GUI);
    fs::copy(bin.join(GUI), &gui)?;
    fs::set_permissions(&gui, fs::Permissions::from_mode(0o755))?;
    check_payload(&tree.join("usr"), ARCH, true)?;
    check_version(&gui, "mcbtodo-desktop")?;
    // Desktop archive names do not include a version. AUR pinning must be able
    // to identify another architecture's release without running its binaries.
    let stamp = tree.join("usr").join(VERSION_FILE);
    fs::create_dir_all(stamp.parent().unwrap())?;
    fs::write(&stamp, format!("{VERSION}\n"))?;
    fs::set_permissions(stamp, fs::Permissions::from_mode(0o644))?;
    Ok(())
}

fn compare(tree: &Path, extracted: &Path) -> Result<()> {
    check_payload(&extracted.join("usr"), ARCH, true)?;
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
            .args(PROGRAMS.into_iter().chain([GUI]).map(|p| bin.join(p))),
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
Source0: mcbtodo-desktop-linux-{ARCH}.tar.gz
Requires: libfontconfig.so.1()(64bit), libwayland-client.so.0()(64bit), libX11.so.6()(64bit), libvulkan.so.1()(64bit)
Requires: font(notosans), font(notosanscjksc)

%description
Desktop client, unified mcbtodo runtime and user service.

%install
mkdir -p "%{{buildroot}}"
tar -xzf "%{{SOURCE0}}" -C "%{{buildroot}}" --strip-components=1

%files
%defattr(-,root,root,-)
/usr/bin/mcb
/usr/bin/mcbtodo
/usr/bin/mcbtodo-gui
/usr/lib/systemd/user/mcbtodo-daemon.service
/{ENTRY}
/usr/{VERSION_FILE}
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

pub(crate) fn build(root: &Path, bin_dir: &Path, out_dir: &Path) -> Result<()> {
    let arch = match ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        _ => anyhow::bail!("unsupported native desktop architecture: {ARCH}"),
    };
    fs::create_dir_all(out_dir)?;
    let out = out_dir.canonicalize()?;
    let stage_dir = tempfile::tempdir_in(&out)?;
    let scratch = stage_dir.path();
    let stem = format!("mcbtodo-desktop-linux-{ARCH}");
    let tree = scratch.join(&stem);
    stage_desktop(root, bin_dir, &tree)?;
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
    for artifact in [archive, deb, rpm] {
        let to = out.join(artifact.file_name().unwrap());
        fs::rename(artifact, &to)?;
        write_checksum(&to)?;
    }
    Ok(())
}
