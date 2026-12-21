//! Publish a locked SDK example with the same normalized sources Cargo packages.
//! The roundtrip runs from the extracted archive against the release executable.
use crate::{
    engineering::{cargo, run},
    journeys::sdk,
    package::write_checksum,
    release::check_vcs,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

use mcbtodo_client::SDK_VERSION;

const SDK: [&str; 6] = [
    "mcbtodo-client",
    "mcbtodo-domain",
    "mcbtodo-platform",
    "mcbtodo-ports",
    "mcbtodo-protocol",
    "mcbtodo-workflow",
];

// A core-only release leaves the SDK and its support crates untouched.
// Resolve their exact build inputs from the workspace, never the executable.
type Versions = BTreeMap<&'static str, String>;

fn sdk_versions() -> Result<Versions> {
    let root: toml::Table = toml::from_str(include_str!("../../Cargo.toml"))?;
    let deps = &root["workspace"]["dependencies"];
    let versions = SDK
        .into_iter()
        .map(|name| {
            let version = deps[name]["version"]
                .as_str()
                .and_then(|v| v.strip_prefix('='))
                .with_context(|| format!("expected exact registry requirement for {name}"))?;
            Ok((name, version.to_owned()))
        })
        .collect::<Result<Versions>>()?;
    ensure!(
        versions["mcbtodo-client"] == SDK_VERSION,
        "linked SDK does not match its manifest"
    );
    Ok(versions)
}

fn manifest(text: &str, versions: &Versions) -> Result<String> {
    let mut doc: toml::Value = toml::from_str(text)?;
    let deps = doc
        .get_mut("dependencies")
        .and_then(toml::Value::as_table_mut)
        .context("missing SDK consumer dependencies")?;
    ensure!(deps.len() == 1, "expected only mcbtodo-client");
    let client = deps
        .get_mut("mcbtodo-client")
        .and_then(toml::Value::as_table_mut)
        .context("missing mcbtodo-client dependency")?;
    ensure!(
        client.remove("path") == Some("../../crates/client".into()),
        "unexpected SDK path"
    );
    client.insert("version".into(), format!("={SDK_VERSION}").into());
    check_portable(&doc)?;
    let mut exported = toml::to_string(&doc)?;
    exported.push_str("\n[patch.crates-io]\n");
    for name in SDK {
        let version = &versions[name];
        use std::fmt::Write;
        writeln!(exported, "{name} = {{ path = \"sdk/{name}-{version}\" }}")?;
    }
    Ok(exported)
}

// No other path or Git dependency may leak into the standalone example.
fn check_portable(value: &toml::Value) -> Result<()> {
    if let Some(table) = value.as_table() {
        for (key, value) in table {
            ensure!(
                !matches!(key.as_str(), "git" | "path" | "patch" | "replace"),
                "unexpected source override in SDK example: {key}"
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

fn extract(archive: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    run(Command::new("tar")
        .arg("-xzmf")
        .arg(archive)
        .arg("-C")
        .arg(to))
}

fn stage(root: &Path, dest: &Path, versions: &Versions) -> Result<()> {
    let example = root.join("examples/sdk-daily");
    for file in ["src/main.rs", "tests/roundtrip.rs", "Cargo.lock"] {
        let file_dest = dest.join(file);
        fs::create_dir_all(file_dest.parent().context("SDK root")?)?;
        fs::copy(example.join(file), file_dest)?;
    }
    let text = fs::read_to_string(example.join("Cargo.toml"))?;
    fs::write(dest.join("Cargo.toml"), manifest(&text, versions)?)?;
    fs::copy(root.join("crates/client/README.md"), dest.join("README.md"))?;
    fs::copy(root.join("LICENSE"), dest.join("LICENSE"))?;
    fs::copy(
        root.join("docs/third-party-notices.md"),
        dest.join("THIRD-PARTY-NOTICES.md"),
    )?;

    let target = tempfile::tempdir()?;
    let mut package = cargo(root);
    package
        .args([
            "package",
            "--locked",
            "--no-verify",
            "--exclude-lockfile",
            "--target-dir",
        ])
        .arg(target.path());
    for name in SDK {
        package.args(["-p", name]);
    }
    run(&mut package)?;
    for name in SDK {
        let version = &versions[name];
        let archive = target
            .path()
            .join("package")
            .join(format!("{name}-{version}.crate"));
        extract(&archive, &dest.join("sdk"))?;
    }
    Ok(())
}

// --locked must exercise the bundled candidates, even when this exact version
// is already available in the registry.
fn check_lock(text: &str, versions: &Versions) -> Result<()> {
    let lock: toml::Table = toml::from_str(text)?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .context("missing SDK lockfile packages")?;
    let mut local = BTreeSet::new();
    for package in packages {
        let name = package
            .get("name")
            .and_then(toml::Value::as_str)
            .context("missing package name")?;
        if name.starts_with("mcbtodo") {
            ensure!(
                package.get("source").is_none()
                    && package.get("version").and_then(toml::Value::as_str)
                        == versions.get(name).map(String::as_str)
                    && versions.contains_key(name)
                    && local.insert(name),
                "unexpected SDK source or version for {name}"
            );
        }
    }
    ensure!(
        local == BTreeSet::from(SDK),
        "unexpected SDK crates: {local:?}"
    );
    Ok(())
}

pub(crate) fn build(root: &Path, bin: &Path, out: &Path, head: &str) -> Result<()> {
    fs::create_dir_all(out)?;
    let scratch = tempfile::tempdir_in(out)?;
    let dir = scratch.path().canonicalize()?;
    let name = format!("mcbtodo-client-{SDK_VERSION}");
    let versions = sdk_versions()?;
    stage(root, &dir.join(&name), &versions)?;
    let archive = format!("{name}.tar.gz");
    run(Command::new("tar")
        .args([
            "--sort=name",
            "--mtime=@0",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "-czf",
        ])
        .arg(dir.join(&archive))
        .arg("-C")
        .arg(&dir)
        .arg(&name))?;
    let unpacked = dir.join("consumer");
    extract(&dir.join(&archive), &unpacked)?;
    let source = unpacked.join(name);
    check_lock(&fs::read_to_string(source.join("Cargo.lock"))?, &versions)?;
    for name in SDK {
        let version = &versions[name];
        let path = Path::new("crates").join(name.trim_start_matches("mcbtodo-"));
        let candidate = source.join("sdk").join(format!("{name}-{version}"));
        check_vcs(
            &fs::read(candidate.join(".cargo_vcs_info.json"))?,
            head,
            &path,
        )?;
    }
    sdk::exercise(root, bin, &source)?;
    fs::rename(dir.join(&archive), out.join(&archive))?;
    write_checksum(&out.join(archive))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSUMER: &str = include_str!("../../examples/sdk-daily/Cargo.toml");
    const LOCK: &str = include_str!("../../examples/sdk-daily/Cargo.lock");

    #[test]
    fn consumer_pins_only_the_bundled_sdk() -> Result<()> {
        let versions = sdk_versions()?;
        let doc: toml::Table = toml::from_str(&manifest(CONSUMER, &versions)?)?;
        let client = &doc["dependencies"]["mcbtodo-client"];
        assert_eq!(
            client["version"].as_str(),
            Some(format!("={SDK_VERSION}").as_str())
        );
        assert!(client.get("path").is_none());
        for name in SDK {
            let version = &versions[name];
            assert_eq!(
                doc["patch"]["crates-io"][name]["path"].as_str(),
                Some(format!("sdk/{name}-{version}").as_str())
            );
        }
        assert!(
            manifest(
                &CONSUMER.replace("../../crates/client", "/tmp/client"),
                &versions
            )
            .is_err()
        );
        for dependency in [
            "path = '/tmp/client'",
            "git = 'https://example.org/private'",
        ] {
            let extra = format!(
                "{CONSUMER}\n[target.'cfg(unix)'.dependencies]\nother = {{ {dependency} }}"
            );
            assert!(manifest(&extra, &versions).is_err());
        }
        Ok(())
    }

    #[test]
    fn independent_library_versions_do_not_follow_the_executable() -> Result<()> {
        let mut versions = sdk_versions()?;
        versions.insert("mcbtodo-platform", "2.3.4".into());
        let doc: toml::Table = toml::from_str(&manifest(CONSUMER, &versions)?)?;
        assert_eq!(
            doc["patch"]["crates-io"]["mcbtodo-platform"]["path"].as_str(),
            Some("sdk/mcbtodo-platform-2.3.4")
        );
        assert!(check_lock(LOCK, &versions).is_err());
        Ok(())
    }

    #[test]
    fn reject_registry_substitution_or_extra_runtime_crates() -> Result<()> {
        let versions = sdk_versions()?;
        check_lock(LOCK, &versions)?;
        let registry = LOCK.replace(
            "name = \"mcbtodo-client\"",
            "name = \"mcbtodo-client\"\nsource = 'registry'",
        );
        assert!(check_lock(&registry, &versions).is_err());
        assert!(check_lock(&LOCK.replace("mcbtodo-client", "mcbtodo-daemon"), &versions).is_err());
        assert!(check_lock(&LOCK.replace(SDK_VERSION, "0.0.0"), &versions).is_err());
        Ok(())
    }
}
