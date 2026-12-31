//! Check an archive without extracting it or trusting an archive-supplied path.
use super::*;
use std::collections::BTreeSet;

const SOURCE: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn dependencies(root: &str, lock: &str, prior: &Table) -> Result<()> {
    let lock: toml::Value = toml::from_str(lock)?;
    let mut local = 0;
    for pkg in lock["package"].as_array().context("no lockfile packages")? {
        let name = pkg["name"].as_str().context("package name")?;
        let version = pkg["version"].as_str().context("package version")?;
        let stem = format!("{name}-{version}");
        if stem == root {
            ensure!(pkg.get("source").is_none(), "wrong origin for {stem}");
            local += 1;
            continue;
        }
        let checksum = pkg
            .get("checksum")
            .and_then(|v| v.as_str())
            .context("not locked to a registry")?;
        ensure!(
            pkg.get("source").and_then(|v| v.as_str()) == Some(SOURCE) && checked_hex(checksum, 64),
            "unexpected dependency in {root}: {stem}"
        );
        if name == "mcbtodo" || name.starts_with("mcbtodo-") {
            ensure!(
                prior.get(&stem).is_some_and(|h| h == checksum),
                "{root} refers to an unverified release of {stem}"
            );
        }
    }
    ensure!(local == 1, "expected one local package in {root}");
    Ok(())
}

pub(super) fn verify(k: &Crate, product: &Product, archive: &Path, prior: &Table) -> Result<()> {
    let root = product.root.join(&k.path);
    let stem = k.stem();
    let read = |name: &str| {
        text(
            child("tar")
                .arg("-xOzf")
                .arg(archive)
                .arg(format!("{stem}/{name}")),
        )
    };
    let manifest: toml::Value = toml::from_str(&read("Cargo.toml")?)?;
    let pkg = &manifest["package"];
    ensure!(
        pkg["name"].as_str() == Some(&k.name)
            && pkg["version"].as_str() == Some(&k.version)
            && pkg["license"].as_str() == Some("Apache-2.0"),
        "wrong package identity or license: {stem}"
    );
    dependencies(&stem, &read("Cargo.lock")?, prior)?;
    // libarchive hashes members in a single streaming pass. Check the independent
    // listing as well, since an mtree writer may coalesce duplicate paths.
    let files = text(child("tar").arg("-tzf").arg(archive))?;
    let tree = text(
        child("bsdtar")
            .args(["-cf", "-", "--format=mtree", "--options=!all,type,sha256"])
            .arg(format!("@{}", archive.display())),
    )?;
    let mut entries = BTreeSet::new();
    for line in tree.lines().filter(|l| !l.starts_with('#')) {
        let (entry, hash) = line
            .strip_prefix("./")
            .and_then(|s| s.split_once(" type=file sha256digest="))
            .context("expected regular files")?;
        let name = entry
            .strip_prefix(&format!("{stem}/"))
            .context("unexpected archive root")?;
        ensure!(
            !name.is_empty()
                && name
                    .split('/')
                    .all(|s| !s.is_empty() && s != ".." && s != "." && !s.contains('\\'))
                && checked_hex(hash, 64)
                && entries.insert(name),
            "ambiguous archive path in {stem}"
        );
        let source = match name {
            "Cargo.toml" | "Cargo.lock" | ".cargo_vcs_info.json" => continue,
            "Cargo.toml.orig" => "Cargo.toml",
            p => p,
        };
        let original = root.join(source);
        ensure!(
            original.symlink_metadata()?.is_file()
                && original.canonicalize()?.starts_with(&root)
                && digest(&original)? == hash,
            "archive differs from {stem}/{source}"
        );
    }
    let license = if k.name == "mcbtodo-gpui-linux" {
        "LICENSE-APACHE"
    } else {
        "LICENSE"
    };
    ensure!(
        entries.len() == files.lines().count()
            && [
                "Cargo.toml",
                "Cargo.toml.orig",
                "Cargo.lock",
                ".cargo_vcs_info.json",
                license
            ]
            .iter()
            .all(|n| entries.contains(n)),
        "missing or duplicate files in {stem}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_locked_workspace_dependency_requires_the_verified_registry_bytes() -> Result<()> {
        let hash = "b".repeat(64);
        let prior = Table::from([("mcbtodo-domain-1.0.0".into(), hash.clone())]);
        let doc = format!(
            "[[package]]\nname='app'\nversion='2.0.0'\n[[package]]\nname='mcbtodo-domain'\nversion='1.0.0'\nsource='{SOURCE}'\nchecksum='{hash}'\n"
        );
        dependencies("app-2.0.0", &doc, &prior)?;
        assert!(dependencies("app-2.0.0", &doc, &Table::new()).is_err());
        assert!(dependencies("app-2.0.0", &doc.replace(&hash, &"a".repeat(64)), &prior).is_err());
        assert!(dependencies("app-2.0.0", &doc.replace(SOURCE, "registry+other"), &prior).is_err());
        Ok(())
    }
}
