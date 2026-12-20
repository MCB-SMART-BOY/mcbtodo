//! Assemble a relocatable GUI from either packaged SDK candidates or crates.io.
use crate::engineering::{cargo, metadata, run};
use anyhow::{Context, Result, ensure};
use rustix::fs::{CWD, Dir, Mode, OFlags, RenameFlags, ResolveFlags, openat2, renameat_with};
use serde::Deserialize;
use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::{Command, Stdio},
};

// The desk may consume these SDK implementation crates transitively. Keep the
// allowlist explicit so a new feature cannot quietly pull in the core.
const SDK: [&str; 6] = [
    "mcbtodo-client",
    "mcbtodo-domain",
    "mcbtodo-platform",
    "mcbtodo-ports",
    "mcbtodo-protocol",
    "mcbtodo-workflow",
];

pub(super) fn checkout(
    root: &Path,
    dest: &Path,
    client: Option<&Path>,
    registry_version: Option<&str>,
) -> Result<()> {
    stage(root, dest, |source, output| {
        let version = match registry_version {
            Some(version) => version.to_owned(),
            None => bundle(
                &root.join(client.unwrap_or(Path::new("crates/client"))),
                output,
            )?,
        };
        let manifest = io::read_to_string(regular(&source.join("Cargo.toml"))?)?;
        let bundled = registry_version.is_none();
        fs::write(
            output.join("Cargo.toml"),
            relocate(&manifest, &version, bundled)?,
        )?;
        resolve(source, output, &version, bundled)
    })
}

fn stage(
    root: &Path,
    dest: &Path,
    assemble: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    let source = root.canonicalize()?.join("desktop");
    let dest = root.join(dest);
    let parent = dest.parent().context("expected a new directory")?;
    let name = dest.file_name().context("expected a directory name")?;
    let parent = parent
        .canonicalize()
        .context("resolve destination parent")?;
    let dest = parent.join(name);
    ensure!(
        !dest.starts_with(&source),
        "choose a destination outside desktop/"
    );
    ensure!(!dest.try_exists()?, "{} already exists", dest.display());
    let staging = tempfile::Builder::new()
        .prefix(".desktop-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(&parent)?;
    let output = staging.path();
    for name in ["README.md", ".gitignore"] {
        copy_file(&source.join(name), &output.join(name))?;
    }
    let ci = ".github/workflows/ci.yml";
    fs::create_dir_all(output.join(".github/workflows"))?;
    copy_file(&source.join(ci), &output.join(ci))?;
    copy_file(&root.join("LICENSE"), &output.join("LICENSE"))?;
    copy_file(
        &root.join("docs/third-party-notices.md"),
        &output.join("THIRD-PARTY-NOTICES.md"),
    )?;
    copy_sources(&source.join("src"), &output.join("src"))?;
    assemble(&source, output)?;

    // A concurrent creator wins even when its directory is still empty.
    renameat_with(CWD, output, CWD, &dest, RenameFlags::NOREPLACE)
        .with_context(|| format!("publish desktop sources at {}", dest.display()))?;
    let _ = staging.keep();
    println!("{}", dest.display());
    Ok(())
}

// Refuse links in any source component, including the desktop directory itself.
fn open(path: &Path) -> Result<File> {
    let fd = openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .with_context(|| format!("open {} without following links", path.display()))?;
    Ok(fd.into())
}

fn regular(path: &Path) -> Result<File> {
    let file = open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "expected file {}",
        path.display()
    );
    Ok(file)
}

fn copy_file(source: &Path, output: &Path) -> Result<()> {
    io::copy(&mut regular(source)?, &mut File::create_new(output)?)?;
    Ok(())
}

fn copy_sources(source: &Path, output: &Path) -> Result<()> {
    let entries = Dir::new(open(source)?)?;
    fs::create_dir(output)?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if matches!(name, b"." | b"..") {
            continue;
        }
        let name = OsStr::from_bytes(name);
        let from = source.join(name);
        let to = output.join(name);
        if from.symlink_metadata()?.is_dir() {
            copy_sources(&from, &to)?;
        } else {
            copy_file(&from, &to)?;
        }
    }
    Ok(())
}

// Use Cargo's normalized manifests, not a copy of crates/ with inherited
// workspace fields or paths pointing back to the checkout. The only lockfile
// that governs this application is the one resolved below.
fn bundle(client: &Path, output: &Path) -> Result<String> {
    let manifest = client.join("Cargo.toml");
    regular(&manifest)?;
    let manifest = manifest.canonicalize()?;
    let workspace = metadata(client)?;
    let package = workspace["packages"]
        .as_array()
        .context("missing packages")?
        .iter()
        .find(|p| {
            p["name"] == "mcbtodo-client"
                && p["manifest_path"].as_str().map(Path::new) == Some(&manifest)
        })
        .context("expected the mcbtodo-client crate directory")?;
    let version = package["version"].as_str().context("missing SDK version")?;
    let scratch = tempfile::tempdir()?;
    let mut package = cargo(client);
    package
        .args([
            "package",
            "--locked",
            "--no-verify",
            "--allow-dirty",
            "--exclude-lockfile",
            "--target-dir",
        ])
        .arg(scratch.path());
    for name in SDK {
        package.args(["-p", name]);
    }
    run(&mut package)?;
    let sdk = output.join("sdk");
    fs::create_dir(&sdk)?;
    for name in SDK {
        let archive = scratch
            .path()
            .join("package")
            .join(format!("{name}-{version}.crate"));
        // Cargo normalizes candidate mtimes to 2006. An existing target
        // directory would then reuse an older SDK of the same version.
        run(Command::new("tar")
            .arg("-xzmf")
            .arg(archive)
            .arg("-C")
            .arg(&sdk))?;
    }
    Ok(version.to_owned())
}

fn relocate(text: &str, version: &str, bundled: bool) -> Result<String> {
    relocate_client(text, version, bundled, "../crates/client")
}

pub(super) fn relocate_client(
    text: &str,
    version: &str,
    bundled: bool,
    expected_path: &str,
) -> Result<String> {
    #[derive(Deserialize)]
    struct Manifest {
        dependencies: Dependencies,
    }
    #[derive(Deserialize)]
    struct Dependencies {
        #[serde(rename = "mcbtodo-client")]
        client: toml::Spanned<toml::Table>,
    }
    let manifest: Manifest = toml::from_str(text)?;
    let span = manifest.dependencies.client.span();
    let mut client = manifest.dependencies.client.into_inner();
    ensure!(
        client.remove("path") == Some(expected_path.into()),
        "unexpected client dependency"
    );
    client.insert("version".into(), format!("={version}").into());
    let mut exported = text.to_owned();
    exported.replace_range(span, &toml::Value::Table(client).to_string());
    // Reject any second path dependency, including target-specific aliases.
    check_portable(&toml::from_str(&exported)?)?;
    if bundled {
        exported.push_str("\n[patch.crates-io]\n");
        for name in SDK {
            use std::fmt::Write;
            writeln!(exported, "{name} = {{ path = \"sdk/{name}-{version}\" }}")?;
        }
    }
    Ok(exported)
}

fn check_portable(value: &toml::Value) -> Result<()> {
    if let Some(table) = value.as_table() {
        for (key, value) in table {
            ensure!(
                key != "git" && (key != "path" || value.as_str() == Some("src/main.rs")),
                "unexpected source override in desktop manifest"
            );
            check_portable(value)?;
        }
    } else if let Some(items) = value.as_array() {
        for item in items {
            check_portable(item)?;
        }
    }
    Ok(())
}

fn resolve(source: &Path, output: &Path, version: &str, bundled: bool) -> Result<()> {
    // Retain the reviewed third-party pins. Cargo must independently resolve
    // the GUI and every first-party dependency from the exported manifest.
    let original = io::read_to_string(regular(&source.join("Cargo.lock"))?)?;
    let mut seed: toml::Table = toml::from_str(&original)?;
    seed.get_mut("package")
        .and_then(toml::Value::as_array_mut)
        .context("missing desktop lockfile packages")?
        .retain(|p| p.get("source").is_some());
    let lock = output.join("Cargo.lock");
    fs::write(&lock, toml::to_string(&seed)?)?;
    run(cargo(output)
        .args(["tree", "-e", "normal"])
        .stdout(Stdio::null()))?;
    check_lock(&fs::read_to_string(lock)?, version, bundled)
}

fn check_lock(lock: &str, version: &str, bundled: bool) -> Result<()> {
    #[derive(Deserialize)]
    struct Lock {
        package: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        version: String,
        source: Option<String>,
        #[serde(default)]
        dependencies: Vec<String>,
    }
    let resolved: Lock = toml::from_str(lock)?;
    let mut gui = false;
    let mut sdk = false;
    for package in resolved.package {
        let name = package.name.as_str();
        if name == "mcbtodo-desktop" {
            let direct: Vec<_> = package
                .dependencies
                .iter()
                .filter(|dep| dep.starts_with("mcbtodo"))
                .collect();
            ensure!(
                direct.len() == 1 && direct[0] == "mcbtodo-client",
                "GUI must depend directly on the SDK alone"
            );
            gui = true;
        } else if SDK.contains(&name) {
            ensure!(
                package.version == version && package.source.is_none() == bundled,
                "unexpected SDK source or version for {name}"
            );
            sdk |= name == "mcbtodo-client";
        } else {
            ensure!(
                !name.starts_with("mcbtodo") && package.source.is_some(),
                "unexpected GUI dependency {name}"
            );
        }
    }
    ensure!(gui && sdk, "missing desktop or SDK in lockfile");
    Ok(())
}

#[cfg(test)]
mod tests;
