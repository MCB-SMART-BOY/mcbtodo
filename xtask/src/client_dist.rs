//! Publish a locked SDK example with the same normalized sources Cargo packages.
//! The roundtrip runs from the extracted archive against the release executable.
use crate::{
    engineering::{cargo, run},
    journeys::sdk,
    package::write_checksum,
    release::check_vcs,
};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

use crate::package::expected_version;
use mcbtodo_client::SDK_VERSION;

const SDK: [&str; 6] = [
    "mcbtodo-client",
    "mcbtodo-domain",
    "mcbtodo-platform",
    "mcbtodo-ports",
    "mcbtodo-protocol",
    "mcbtodo-workflow",
];

fn manifest(text: &str) -> Result<String> {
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
        let version = expected_version(name);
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

fn stage(root: &Path, dest: &Path) -> Result<()> {
    let example = root.join("examples/sdk-daily");
    for file in ["src/main.rs", "tests/roundtrip.rs", "Cargo.lock"] {
        let file_dest = dest.join(file);
        fs::create_dir_all(file_dest.parent().context("SDK root")?)?;
        fs::copy(example.join(file), file_dest)?;
    }
    let text = fs::read_to_string(example.join("Cargo.toml"))?;
    fs::write(dest.join("Cargo.toml"), manifest(&text)?)?;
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
        let version = expected_version(name);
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
fn check_lock(text: &str) -> Result<()> {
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
                        == Some(expected_version(name))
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
    stage(root, &dir.join(&name))?;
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
    check_lock(&fs::read_to_string(source.join("Cargo.lock"))?)?;
    for name in SDK {
        let version = expected_version(name);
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
        let doc: toml::Table = toml::from_str(&manifest(CONSUMER)?)?;
        let client = &doc["dependencies"]["mcbtodo-client"];
        assert_eq!(
            client["version"].as_str(),
            Some(format!("={SDK_VERSION}").as_str())
        );
        assert!(client.get("path").is_none());
        for name in SDK {
            let version = expected_version(name);
            assert_eq!(
                doc["patch"]["crates-io"][name]["path"].as_str(),
                Some(format!("sdk/{name}-{version}").as_str())
            );
        }
        assert!(manifest(&CONSUMER.replace("../../crates/client", "/tmp/client")).is_err());
        for dependency in [
            "path = '/tmp/client'",
            "git = 'https://example.org/private'",
        ] {
            let extra = format!(
                "{CONSUMER}\n[target.'cfg(unix)'.dependencies]\nother = {{ {dependency} }}"
            );
            assert!(manifest(&extra).is_err());
        }
        Ok(())
    }

    #[test]
    fn reject_registry_substitution_or_extra_runtime_crates() -> Result<()> {
        check_lock(LOCK)?;
        let registry = LOCK.replace(
            "name = \"mcbtodo-client\"",
            "name = \"mcbtodo-client\"\nsource = 'registry'",
        );
        assert!(check_lock(&registry).is_err());
        assert!(check_lock(&LOCK.replace("mcbtodo-client", "mcbtodo-daemon")).is_err());
        assert!(check_lock(&LOCK.replace(SDK_VERSION, "0.0.0")).is_err());
        Ok(())
    }
}
