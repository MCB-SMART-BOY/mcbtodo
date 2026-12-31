//! Core-only system packages and an optional archive of two verified releases.
use crate::engineering::{PROGRAMS, digest, run};
use crate::package::{check_elf, check_entry, check_unit, check_version, write_checksum};
use anyhow::{Context, Result, ensure};
use mcbtodo_client::{WORKSPACE_CONTRACT, WORKSPACE_IPC};
use serde_json::{Value, json};
use std::{
    env::consts::ARCH,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const URL: &str = env!("CARGO_PKG_REPOSITORY");
const CORE: &str = "mcbtodo";
const DESKTOP: &str = "mcbtodo-desktop";
const ENTRY: &str = "usr/share/applications/mcbtodo.desktop";
const VERSION_FILE: &str = "usr/share/doc/mcbtodo/version";
const SUMMARY: &str = "Local-first work planner with CLI, TUI and user service";
const CORE_FILES: &[&str] = &[
    "usr/bin/mcbtodo",
    "usr/lib/systemd/user/mcbtodo-daemon.service",
    "usr/share/licenses/mcbtodo/LICENSE",
    "usr/share/licenses/mcbtodo/third-party-notices.md",
];
const DESKTOP_FILES: &[&str] = &[
    "usr/bin/mcbtodo-desktop",
    ENTRY,
    "usr/share/icons/hicolor/scalable/apps/mcbtodo.svg",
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

fn release_version(tag: &str) -> Result<&str> {
    let version = tag.strip_prefix('v').context("missing release v tag")?;
    let mut parts = version.split('.');
    for _ in 0..3 {
        let n = parts.next().context("incomplete release version")?;
        ensure!(
            n.parse::<u64>()?.to_string() == n,
            "invalid release version"
        );
    }
    ensure!(parts.next().is_none(), "unexpected release tag");
    Ok(version)
}

pub(crate) fn ipc_package() -> String {
    format!("mcbtodo-workspace-ipc-{WORKSPACE_IPC}-{WORKSPACE_CONTRACT}")
}

fn desktop_contract(version: &str, sdk: &str) -> Value {
    json!({
        "version": version,
        "sdk": sdk, "workspace_ipc": WORKSPACE_IPC, "workspace_contract":WORKSPACE_CONTRACT,
    })
}

// Resolve the *input* tag, independently of the revision of the packaging tools.
pub(crate) fn core_commit(root: &Path, tag: &str) -> Result<String> {
    release_version(tag)?;
    stdout(Command::new("git").current_dir(root).args([
        "rev-parse",
        "--verify",
        &format!("refs/tags/{tag}^{{commit}}"),
    ]))
}

fn tagged_versions(root: &Path, head: &str) -> Result<(String, String)> {
    let lock = stdout(
        Command::new("git")
            .current_dir(root)
            .args(["show", &format!("{head}:Cargo.lock")]),
    )?;
    let lock: toml::Value = toml::from_str(&lock)?;
    Ok((
        locked_version(&lock, CORE, None)?.to_owned(),
        locked_version(&lock, "mcbtodo-client", None)?.to_owned(),
    ))
}

fn desktop_sdk(dir: &Path, version: &str, record: &Value) -> Result<String> {
    let source = format!("{DESKTOP}-{version}-source.tar.gz");
    ensure!(
        asset(dir, &source)? == record["asset_sha256"][&source],
        "wrong desktop source archive"
    );
    let lock = stdout(
        Command::new("bsdtar")
            .arg("-xOf")
            .arg(dir.join(source))
            .arg(format!("{DESKTOP}-{version}/Cargo.lock")),
    )?;
    let lock: toml::Value = toml::from_str(&lock)?;
    desktop_lock_sdk(&lock, version)
}

fn desktop_lock_sdk(lock: &toml::Value, version: &str) -> Result<String> {
    let registry = Some("registry+https://github.com/rust-lang/crates.io-index");
    ensure!(
        locked_version(lock, DESKTOP, None)? == version,
        "desktop lock does not match the selected desktop release"
    );
    // Check the source of the wire crate, never compare its package version
    // with the release selected for the other side of the connection.
    locked_version(lock, "mcbtodo-protocol", registry)?;
    let sdk = locked_version(lock, "mcbtodo-client", registry)?;
    ensure!(
        version.rsplit_once('.').map(|p| p.0) == sdk.rsplit_once('.').map(|p| p.0),
        "Desktop and SDK must share major and minor versions"
    );
    Ok(sdk.to_owned())
}

fn locked_version<'a>(lock: &'a toml::Value, name: &str, source: Option<&str>) -> Result<&'a str> {
    let mut packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .context("missing tagged packages")?
        .iter()
        .filter(|pkg| pkg.get("name").and_then(toml::Value::as_str) == Some(name));
    let package = packages
        .next()
        .with_context(|| format!("missing {name} in lock"))?;
    ensure!(
        packages.next().is_none()
            && package.get("source").map(toml::Value::as_str) == source.map(Some),
        "ambiguous or unexpected {name} source in lock"
    );
    let version = package
        .get("version")
        .and_then(toml::Value::as_str)
        .with_context(|| format!("missing {name} version in lock"))?;
    release_version(&format!("v{version}"))?;
    Ok(version)
}

fn verify_record(record: &Value, name: &str, arch: &str, tag: &str, commit: &str) -> Result<()> {
    ensure!(
        record["repository"] == format!("MCB-SMART-BOY/{name}")
            && commit.len() == 40
            && commit.bytes().all(|b| b.is_ascii_hexdigit())
            && record["commit"] == commit
            && record["tag"] == tag
            && record["platform"] == format!("linux-{arch}")
            && record["profile"] == "release"
            && record["binary_sha256"]
                .as_object()
                .is_some_and(|b| b.len() == 1)
            && record["binary_sha256"][name].is_string()
            && record["asset_sha256"][format!("{name}-linux-{arch}.tar.gz")].is_string(),
        "wrong {name} provenance for {tag} at {commit} on linux-{arch}"
    );
    Ok(())
}

fn verify_core(record: &Value, arch: &str, head: &str, version: &str, sdk: &str) -> Result<()> {
    verify_record(record, CORE, arch, &format!("v{version}"), head)?;
    ensure!(
        record["versions"][CORE] == version
            && record["versions"]["mcbtodo-client"] == sdk
            && record["core_features"] == json!(["default", "meros-graph"])
            && record["workspace_contract"] == WORKSPACE_CONTRACT
            && record["workspace_ipc"] == WORKSPACE_IPC
            && record["worker_ipc"] == mcbtodo_protocol::worker::WORKER_PROTOCOL_VERSION,
        "wrong core build or IPC for {head}"
    );
    Ok(())
}

fn verify_desktop(record: &Value, arch: &str, tag: &str, commit: &str, sdk: &str) -> Result<()> {
    release_version(tag)?;
    verify_record(record, DESKTOP, arch, tag, commit)?;
    ensure!(
        record.get("core").is_none()
            && record["sdk"] == sdk
            && record["workspace_contract"] == WORKSPACE_CONTRACT
            && record["workspace_ipc"] == WORKSPACE_IPC,
        "expected SDK {sdk} and workspace IPC {WORKSPACE_IPC} without a core version pin"
    );
    Ok(())
}

// Each release is extracted into its own temporary root before any files are combined.
fn stage(
    dir: &Path,
    record: &Value,
    arch: &str,
    name: &str,
    files: &[&str],
    tree: &Path,
) -> Result<()> {
    let file = format!("{name}-linux-{arch}.tar.gz");
    ensure!(
        asset(dir, &file)? == record["asset_sha256"][&file],
        "wrong archive for {name}"
    );
    let temp = tempfile::tempdir()?;
    extract(&dir.join(file), temp.path())?;
    check_files(temp.path(), files)?;
    let bin = temp.path().join("usr/bin").join(name);
    check_elf(&bin, arch)?;
    ensure!(
        digest(&bin)? == record["binary_sha256"][name],
        "wrong {name} binary for {arch}"
    );
    for path in files {
        let dest = tree.join(path);
        fs::create_dir_all(dest.parent().unwrap())?;
        ensure!(!dest.try_exists()?, "overlapping package path {path}");
        fs::copy(temp.path().join(path), dest)?;
    }
    Ok(())
}

fn stage_core(root: &Path, dir: &Path, arch: &str, head: &str, tree: &Path) -> Result<Value> {
    let core = manifest(dir, &format!("provenance-linux-{arch}.json"))?;
    let (version, sdk) = tagged_versions(root, head)?;
    verify_core(&core, arch, head, &version, &sdk)?;
    ensure!(
        core_commit(root, &format!("v{version}"))? == head,
        "core release tag does not match its lock"
    );
    stage(dir, &core, arch, CORE, CORE_FILES, tree)?;
    check_runtime(tree, arch, &version)?;
    Ok(core)
}

fn check_runtime(tree: &Path, arch: &str, version: &str) -> Result<()> {
    if arch == ARCH {
        let bin = tree.join("usr/bin/mcbtodo");
        check_version(&bin, CORE, version)?;
        crate::release::check_core_contract(&bin, version)?;
    }
    check_unit(&fs::read_to_string(
        tree.join("usr/lib/systemd/user/mcbtodo-daemon.service"),
    )?)?;
    let stamp = tree.join(VERSION_FILE);
    fs::create_dir_all(stamp.parent().unwrap())?;
    fs::write(&stamp, format!("{version}\n"))?;
    fs::set_permissions(stamp, fs::Permissions::from_mode(0o644))?;
    Ok(())
}

// Arch pinning can inspect both releases, but never run a foreign binary.
pub(crate) fn core_asset(root: &Path, dir: &Path, arch: &str, head: &str) -> Result<String> {
    let temp = tempfile::tempdir()?;
    let record = stage_core(root, dir, arch, head, temp.path())?;
    Ok(
        record["asset_sha256"][format!("{CORE}-linux-{arch}.tar.gz")]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

fn check_desktop(tree: &Path, version: &str, sdk: &str) -> Result<()> {
    check_entry_file(&fs::read_to_string(tree.join(ENTRY))?)?;
    let requires: Value = serde_json::from_slice(&fs::read(
        tree.join("usr/share/doc/mcbtodo-desktop/requires.json"),
    )?)?;
    ensure!(
        requires == json!({"workspace_contract":WORKSPACE_CONTRACT,"workspace_ipc":WORKSPACE_IPC}),
        "wrong desktop runtime requirements"
    );
    run(Command::new("desktop-file-validate").arg(tree.join(ENTRY)))?;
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
    ensure!(
        desktop("--version")? == format!("{DESKTOP} {version}")
            && serde_json::from_str::<Value>(&desktop("--build-info")?)?
                == desktop_contract(version, sdk),
        "desktop binary does not match its version, SDK or IPC contract"
    );
    Ok(())
}

fn check_entry_file(desktop: &str) -> Result<()> {
    let (entry, choose) = desktop
        .split_once("[Desktop Action Choose]")
        .context("missing workspace picker action")?;
    for (source, key, target) in [
        (entry, "Exec", "/usr/bin/mcbtodo-desktop --setup"),
        (entry, "TryExec", "/usr/bin/mcbtodo-desktop"),
        (entry, "Icon", "mcbtodo"),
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
    ensure!(
        extracted.join("usr/bin/mcbtodo").symlink_metadata()?.mode() & 0o7777 == 0o755,
        "incorrect mode on mcbtodo"
    );
    run(Command::new("diff")
        .args(["-qr", "--no-dereference"])
        .arg(tree.join("usr"))
        .arg(extracted.join("usr")))
}

fn deb(tree: &Path, scratch: &Path, arch: &str, version: &str) -> Result<PathBuf> {
    let ipc = ipc_package();
    let dir = scratch.join("debian");
    fs::create_dir(&dir)?;
    let package = dir.join("mcbtodo");
    fs::create_dir(&package)?;
    run(Command::new("cp")
        .arg("-a")
        .arg(tree.join("usr"))
        .arg(&package))?;
    compare(tree, &package)?;
    crate::journeys::daily(&package.join("usr/bin"))?;

    fs::write(
        dir.join("control"),
        "Source: mcbtodo\n\nPackage: mcbtodo\nArchitecture: any\n",
    )?;
    let bin = package.join("usr/bin");
    let deps = stdout(
        Command::new("dpkg-shlibdeps")
            .current_dir(scratch)
            .arg("-O")
            .args(PROGRAMS.into_iter().map(|p| bin.join(p))),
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
    fs::write(
        package.join("DEBIAN/control"),
        format!(
            "Package: mcbtodo
Version: {version}-1
Architecture: {arch}
Section: utils
Priority: optional
Maintainer: MCB-SMART-BOY <2720838051@qq.com>
Homepage: {URL}
Installed-Size: {kib}
Provides: {ipc}
Depends: {requires}
Description: {SUMMARY}
 Includes the mcbtodo runtime and user service definition.
"
        ),
    )?;
    let file = scratch.join(format!("mcbtodo_{version}-1_{arch}.deb"));
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "-Zzstd", "-z8", "--build"])
        .arg(&package)
        .arg(&file))?;
    let metadata = stdout(Command::new("dpkg-deb").arg("--field").arg(&file).args([
        "Package",
        "Version",
        "Architecture",
        "Provides",
    ]))?;
    ensure!(
        metadata
            == format!(
                "Package: mcbtodo\nVersion: {version}-1\nArchitecture: {arch}\nProvides: {ipc}"
            ),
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

fn rpm(tree: &Path, scratch: &Path, version: &str) -> Result<PathBuf> {
    let ipc = ipc_package();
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
Version: {version}
Release: 1
Summary: {SUMMARY}
License: Apache-2.0
Provides: {ipc}
URL: {URL}
Source0: mcbtodo-linux-{ARCH}.tar.gz

%description
Unified mcbtodo runtime and user service.

%install
mkdir -p "%{{buildroot}}"
tar -xzf "%{{SOURCE0}}" -C "%{{buildroot}}"

%files
%defattr(-,root,root,-)
/usr/bin/mcbtodo
/usr/lib/systemd/user/mcbtodo-daemon.service
/{VERSION_FILE}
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
        .join(format!("mcbtodo-{version}-1.{ARCH}.rpm"));
    let metadata = stdout(
        Command::new("rpm")
            .args(["-qp", "--qf", "%{NAME} %{VERSION}-%{RELEASE} %{ARCH}"])
            .arg(&file),
    )?;
    ensure!(
        metadata == format!("mcbtodo {version}-1 {ARCH}"),
        "unexpected RPM metadata: {metadata}"
    );
    let deps = stdout(Command::new("rpm").arg("-qpR").arg(&file))?;
    let provides = stdout(Command::new("rpm").args(["-qp", "--provides"]).arg(&file))?;
    ensure!(
        provides
            .lines()
            .filter(|name| name.starts_with("mcbtodo-workspace-ipc-"))
            .eq([ipc.as_str()]),
        "unexpected RPM workspace IPC capabilities: {provides}"
    );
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

#[derive(clap::Args)]
pub(crate) struct CorePackages {
    #[arg(long)]
    core_tag: String,
    #[arg(long)]
    core_dir: PathBuf,
    #[arg(long)]
    out_dir: PathBuf,
}

#[derive(clap::Args)]
pub(crate) struct Suite {
    #[command(flatten)]
    core: CorePackages,
    #[arg(long)]
    desktop_dir: PathBuf,
    #[arg(long)]
    desktop_tag: String,
    /// Full commit resolved from the tagged desktop repository.
    #[arg(long)]
    desktop_commit: String,
}

impl CorePackages {
    fn prepare(&self, root: &Path) -> Result<(tempfile::TempDir, Value)> {
        crate::targets::require_host()?;
        let out = root.join(&self.out_dir);
        ensure!(!out.try_exists()?, "choose a new output directory");
        let parent = out.parent().context("missing output parent")?;
        fs::create_dir_all(parent)?;
        let scratch = tempfile::tempdir_in(parent.canonicalize()?)?;
        let head = core_commit(root, &self.core_tag)?;
        crate::ship::linux_inputs(
            &root.join(&self.core_dir),
            false,
            &self.core_tag,
            &head,
            ARCH,
        )?;
        let tree = scratch.path().join("tree");
        let core = stage_core(root, &root.join(&self.core_dir), ARCH, &head, &tree)?;
        ensure!(
            core["tag"] == self.core_tag,
            "core tag and locked release disagree"
        );
        Ok((scratch, core))
    }

    fn finish(
        &self,
        root: &Path,
        scratch: &Path,
        mut record: Value,
        label: &str,
        files: &[PathBuf],
    ) -> Result<()> {
        let output = scratch.join("dist");
        fs::create_dir(&output)?;
        let mut assets = json!({});
        for file in files {
            let name = file
                .file_name()
                .unwrap()
                .to_str()
                .context("non-UTF8 asset")?;
            let to = output.join(name);
            fs::rename(file, &to)?;
            write_checksum(&to)?;
            assets[name] = digest(&to)?.into();
        }
        record["asset_sha256"] = assets;
        let path = output.join(format!("provenance-{label}-linux-{ARCH}.json"));
        fs::write(&path, serde_json::to_vec_pretty(&record)?)?;
        write_checksum(&path)?;
        ensure!(
            record["inputs"][CORE]["commit"] == core_commit(root, &self.core_tag)?,
            "core tag changed during packaging"
        );
        let out = root.join(&self.out_dir);
        ensure!(
            !out.try_exists()?,
            "output directory appeared during packaging"
        );
        fs::rename(output, out)?;
        Ok(())
    }

    pub(crate) fn build(&self, root: &Path) -> Result<()> {
        let (stage, core) = self.prepare(root)?;
        let scratch = stage.path();
        let version = release_version(&self.core_tag)?;
        let packages = system_packages(scratch, version)?;
        self.finish(
            root,
            scratch,
            json!({"inputs":{CORE:core},"binary_sha256":core["binary_sha256"]}),
            "core-packages",
            &packages,
        )
    }

    // Keep rehearsals out of finish(): they may never acquire release provenance.
    pub(crate) fn upgrade_fixture(&self, root: &Path) -> Result<()> {
        let (stage, core) = self.prepare(root)?;
        let scratch = stage.path();
        let source = scratch.join("source");
        fs::create_dir(&source)?;
        let tar = scratch.join("fixture.tar");
        run(Command::new("git")
            .current_dir(root)
            .args(["archive", "--format=tar", "-o"])
            .arg(&tar)
            .arg(core["commit"].as_str().context("missing core commit")?))?;
        extract(&tar, &source)?;
        let version = release_version(&self.core_tag)?;
        let next = patch_workspace(&source, version)?;
        let build = scratch.join("target");
        run(crate::engineering::cargo(&source)
            .args([
                "build",
                "--locked",
                "-p",
                CORE,
                "--bin",
                CORE,
                "--target-dir",
            ])
            .arg(&build))?;
        let tree = scratch.join("tree");
        fs::copy(build.join("debug/mcbtodo"), tree.join("usr/bin/mcbtodo"))?;
        check_runtime(&tree, ARCH, &next)?;
        let output = scratch.join("fixture");
        fs::create_dir(&output)?;
        for file in system_packages(scratch, &next)? {
            fs::rename(&file, output.join(file.file_name().unwrap()))?;
        }
        let out = root.join(&self.out_dir);
        ensure!(!out.try_exists()?, "fixture output already exists");
        fs::rename(output, out)?;
        println!("Test-only core {version} -> {next}, workspace IPC {WORKSPACE_IPC}");
        Ok(())
    }
}

fn system_packages(scratch: &Path, version: &str) -> Result<[PathBuf; 2]> {
    let tree = scratch.join("tree");
    let arch = if ARCH == "aarch64" { "arm64" } else { "amd64" };
    let deb = deb(&tree, scratch, arch, version)?;
    archive(scratch, "tree", "usr", &format!("mcbtodo-linux-{ARCH}"))?;
    let rpm = rpm(&tree, scratch, version)?;
    Ok([deb, rpm])
}

// Only members inheriting the runtime's workspace version change. Keep the
// SDK, the wire crates and all registry checksums at the original resolution.
fn patch_workspace(root: &Path, version: &str) -> Result<String> {
    let (series, patch) = version.rsplit_once('.').context("missing patch")?;
    let patch = patch
        .parse::<u64>()?
        .checked_add(1)
        .context("patch overflow")?;
    let next = format!("{series}.{patch}");
    let path = root.join("Cargo.toml");
    let mut manifest: toml::Table = toml::from_str(&fs::read_to_string(&path)?)?;
    let current = &mut manifest["workspace"]["package"]["version"];
    ensure!(
        current.as_str() == Some(version),
        "unexpected workspace version"
    );
    *current = next.clone().into();
    fs::write(&path, toml::to_string(&manifest)?)?;
    let lock_path = root.join("Cargo.lock");
    let mut lock: toml::Table = toml::from_str(&fs::read_to_string(&lock_path)?)?;
    let metadata = crate::engineering::metadata(root)?;
    let members = metadata["packages"]
        .as_array()
        .context("missing workspace packages")?;
    for package in lock["package"]
        .as_array_mut()
        .context("missing lock packages")?
    {
        if package.get("source").is_some() || package["version"].as_str() != Some(version) {
            continue;
        }
        let name = package["name"].as_str().context("missing package name")?;
        if members
            .iter()
            .any(|p| p["name"] == name && p["version"] == next)
        {
            ensure!(
                name != "mcbtodo-client",
                "SDK must not follow the core version"
            );
            // Cargo resolves exact constraints even for path dependencies. Only
            // advance pins for members that inherited the new workspace version.
            if let Some(dep) = manifest["workspace"]["dependencies"].get_mut(name)
                && dep.get("path").is_some()
                && dep.get("version").and_then(toml::Value::as_str) == Some(&format!("={version}"))
            {
                dep["version"] = format!("={next}").into();
            }
            package["version"] = next.clone().into();
        }
    }
    fs::write(path, toml::to_string(&manifest)?)?;
    fs::write(lock_path, toml::to_string(&lock)?)?;
    Ok(next)
}

fn archive(scratch: &Path, dir: &str, member: &str, stem: &str) -> Result<PathBuf> {
    let file = scratch.join(format!("{stem}.tar.gz"));
    run(Command::new("tar")
        .args([
            "--sort=name",
            "--mtime=@0",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "-czf",
        ])
        .arg(&file)
        .arg("-C")
        .arg(scratch.join(dir))
        .arg(member))?;
    Ok(file)
}

fn suite_label(core: &str, version: &str) -> String {
    format!("suite-core-{core}-desktop-{version}")
}

impl Suite {
    pub(crate) fn build(&self, root: &Path) -> Result<()> {
        let (temp, core) = self.core.prepare(root)?;
        let scratch = temp.path();
        let tree = scratch.join("tree");
        let dir = root.join(&self.desktop_dir);
        crate::ship::linux_inputs(&dir, true, &self.desktop_tag, &self.desktop_commit, ARCH)?;
        let desktop = manifest(&dir, &format!("provenance-desktop-linux-{ARCH}.json"))?;
        let version = release_version(&self.desktop_tag)?;
        let runtime = release_version(&self.core.core_tag)?;
        let sdk = desktop_sdk(&dir, version, &desktop)?;
        verify_desktop(
            &desktop,
            ARCH,
            &self.desktop_tag,
            &self.desktop_commit,
            &sdk,
        )?;
        stage(&dir, &desktop, ARCH, DESKTOP, DESKTOP_FILES, &tree)?;
        check_desktop(&tree, version, &sdk)?;
        let label = suite_label(runtime, version);
        let stem = format!("mcbtodo-{label}-linux-{ARCH}");
        fs::rename(&tree, scratch.join(&stem))?;
        let file = archive(scratch, ".", &stem, &stem)?;
        let record = json!({"inputs":{CORE:core,DESKTOP:desktop},
            "binary_sha256":{CORE:core["binary_sha256"][CORE],DESKTOP:desktop["binary_sha256"][DESKTOP]}});
        self.core.finish(root, scratch, record, &label, &[file])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_keeps_exact_runtime_pins_resolvable_and_preserves_wire_versions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(
            root.join("Cargo.toml"),
            r#"[workspace]
members = ["app", "runtime", "wire", "client"]
resolver = "3"
[workspace.package]
version = "0.9.0"
[workspace.dependencies]
runtime = { path = "runtime", version = "=0.9.0" }
wire = { path = "wire", version = "=0.9.0" }
mcbtodo-client = { path = "client", version = "=0.10.0" }
"#,
        )?;
        for (folder, name, version) in [
            ("app", "app", "version.workspace = true"),
            ("runtime", "runtime", "version.workspace = true"),
            ("wire", "wire", "version = \"0.9.0\""),
            ("client", "mcbtodo-client", "version = \"0.10.0\""),
        ] {
            let dir = root.join(folder);
            fs::create_dir_all(dir.join("src"))?;
            fs::write(dir.join("src/lib.rs"), "")?;
            let deps = if folder == "app" {
                "[dependencies]\nruntime.workspace=true\nwire.workspace=true\nmcbtodo-client.workspace=true"
            } else {
                ""
            };
            fs::write(
                dir.join("Cargo.toml"),
                format!("[package]\nname='{name}'\nedition='2024'\n{version}\n{deps}\n"),
            )?;
        }
        run(crate::engineering::cargo(root).args(["generate-lockfile", "--offline"]))?;
        assert_eq!(patch_workspace(root, "0.9.0")?, "0.9.1");
        run(crate::engineering::cargo(root).args([
            "tree",
            "--locked",
            "--offline",
            "--workspace",
        ]))?;
        let manifest: toml::Table = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
        let deps = &manifest["workspace"]["dependencies"];
        for (name, expected) in [
            ("runtime", "=0.9.1"),
            ("wire", "=0.9.0"),
            ("mcbtodo-client", "=0.10.0"),
        ] {
            assert_eq!(deps[name]["version"].as_str(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn lock_requires_one_sdk_of_the_expected_origin() -> Result<()> {
        let local = r#"[[package]]
name = "mcbtodo-client"
version = "1.2.3"
"#;
        let published = format!("{local}source = \"registry+test\"\n");
        let check = |text: &str, source| -> Result<String> {
            let lock = toml::from_str(text)?;
            Ok(locked_version(&lock, "mcbtodo-client", source)?.to_owned())
        };
        assert_eq!(check(local, None)?, "1.2.3");
        assert_eq!(check(&published, Some("registry+test"))?, "1.2.3");
        assert!(check(&published, None).is_err());
        assert!(check(local, Some("registry+test")).is_err());
        assert!(check(&format!("{local}{published}"), None).is_err());
        Ok(())
    }

    #[test]
    fn releases_only_accept_canonical_numeric_tags() -> Result<()> {
        assert_eq!(release_version("v12.0.3")?, "12.0.3");
        for tag in [
            "",
            "1.2.3",
            "v1.2",
            "v1.2.3.4",
            "v01.2.3",
            "v1.2.3-rc",
            "v1.2.3/path",
            "v1.2.+3",
        ] {
            assert!(release_version(tag).is_err(), "{tag}");
        }
        Ok(())
    }

    #[test]
    fn desktop_lock_pins_its_own_registry_inputs_not_the_selected_core() -> Result<()> {
        let lock = r#"[[package]]
name = "mcbtodo-desktop"
version = "1.5.3"
[[package]]
name = "mcbtodo-client"
version = "1.5.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "mcbtodo-protocol"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let check = |text: &str| desktop_lock_sdk(&toml::from_str(text)?, "1.5.3");
        assert_eq!(check(lock)?, "1.5.9");
        assert_eq!(check(&lock.replace("2.0.1", "3.4.5"))?, "1.5.9");
        for bad in [
            lock.replace("1.5.3", "1.5.4"),
            lock.replace("1.5.9", "1.6.0"),
            lock.replace("1.5.9", "2.5.0"),
            lock.replace("registry+", "git+"),
            lock.replace("mcbtodo-protocol", "mcbtodo-else"),
        ] {
            assert!(check(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn independent_sdk_and_release_versions_are_bound_to_their_own_inputs() -> Result<()> {
        let head = "a".repeat(40);
        let version = "2.3.4";
        let core = json!({
            "commit":head,"repository":"MCB-SMART-BOY/mcbtodo","tag":format!("v{version}"),
            "platform":"linux-aarch64","profile":"release","versions":{CORE:version,"mcbtodo-client":"0.7.2"},
            "core_features":["default","meros-graph"],"workspace_contract":WORKSPACE_CONTRACT,"workspace_ipc":WORKSPACE_IPC,"worker_ipc":mcbtodo_protocol::worker::WORKER_PROTOCOL_VERSION,
            "binary_sha256":{CORE:"a".repeat(64)},"asset_sha256":{"mcbtodo-linux-aarch64.tar.gz":"b".repeat(64)}
        });
        verify_core(&core, "aarch64", &head, version, "0.7.2")?;
        assert!(verify_core(&core, "aarch64", &head, "2.3.5", "0.7.2").is_err());
        assert!(verify_core(&core, "aarch64", &head, version, "0.0.0").is_err());
        let mut desktop = json!({
            "commit":head, "repository":"MCB-SMART-BOY/mcbtodo-desktop","tag":"v1.2.3","platform":"linux-aarch64","profile":"release",
            "sdk":"1.2.5","workspace_contract":WORKSPACE_CONTRACT,"workspace_ipc":WORKSPACE_IPC,
            "binary_sha256":{DESKTOP:"c".repeat(64)},"asset_sha256":{"mcbtodo-desktop-linux-aarch64.tar.gz":"d".repeat(64)}
        });
        let verify = |record: &Value| verify_desktop(record, "aarch64", "v1.2.3", &head, "1.2.5");
        verify(&desktop)?;
        let mut upgraded = core.clone();
        upgraded["tag"] = json!("v2.3.5");
        upgraded["versions"][CORE] = json!("2.3.5");
        verify_core(&upgraded, "aarch64", &head, "2.3.5", "0.7.2")?;
        upgraded["workspace_ipc"] = json!(WORKSPACE_IPC + 1);
        assert!(verify_core(&upgraded, "aarch64", &head, "2.3.5", "0.7.2").is_err());
        let mut old_core = core.clone();
        old_core["workspace_contract"] = json!("segments-v2.plan-set-v1");
        assert!(verify_core(&old_core, "aarch64", &head, version, "0.7.2").is_err());
        old_core
            .as_object_mut()
            .unwrap()
            .remove("workspace_contract");
        assert!(verify_core(&old_core, "aarch64", &head, version, "0.7.2").is_err());
        let mut old_desktop = desktop.clone();
        old_desktop
            .as_object_mut()
            .unwrap()
            .remove("workspace_contract");
        assert!(verify(&old_desktop).is_err());
        let mut pinned = desktop.clone();
        pinned["core"] = json!(version);
        assert!(verify(&pinned).is_err());
        let mut wrong_ipc = desktop.clone();
        wrong_ipc["workspace_ipc"] = json!(WORKSPACE_IPC + 1);
        assert!(verify(&wrong_ipc).is_err());
        for (key, bad) in [
            ("profile", "debug"),
            ("sdk", "0.0.0"),
            ("platform", "linux-x86_64"),
            ("repository", "MCB-SMART-BOY/mcbtodo"),
            ("commit", &"b".repeat(40)),
            ("tag", "v1.2.4"),
            ("workspace_ipc", "3"),
            ("workspace_contract", "segments-v2.plan-set-v1"),
        ] {
            let original = desktop[key].take();
            desktop[key] = json!(bad);
            assert!(verify(&desktop).is_err(), "{key}");
            desktop[key] = original;
        }
        assert!(release_version("v1.2.3/path").is_err());
        desktop["binary_sha256"][CORE] = json!("b".repeat(64));
        assert!(verify(&desktop).is_err());
        assert_ne!(suite_label(version, "1.2.3"), suite_label(version, "1.2.4"));
        assert_ne!(suite_label(version, "1.2.3"), suite_label("2.3.5", "1.2.3"));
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
