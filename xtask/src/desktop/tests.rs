use super::*;
use std::os::unix::fs::symlink;

const MANIFEST: &str = r#"[workspace]
[dependencies]
mcbtodo-client = { path = "../crates/client", default-features = false, features = ["host", "interactive"] }
"#;

fn fixture() -> Result<tempfile::TempDir> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("repo");
    let source = root.join("desktop");
    fs::create_dir_all(source.join("src/ui"))?;
    fs::create_dir_all(source.join(".github/workflows"))?;
    fs::write(source.join(".github/workflows/ci.yml"), "ci")?;
    fs::create_dir_all(root.join("docs"))?;
    fs::write(root.join("LICENSE"), "root license")?;
    fs::write(root.join("docs/third-party-notices.md"), "notices")?;
    for name in ["README.md", ".gitignore", "src/ui/main.rs", "ignored"] {
        fs::write(source.join(name), name)?;
    }
    Ok(tmp)
}

#[test]
fn copies_only_sources_and_licenses() -> Result<()> {
    let tmp = fixture()?;
    let root = tmp.path().join("repo");
    let output = tmp.path().join("checkout");
    stage(&root, Path::new("../checkout"), |_, _| Ok(()))?;
    for name in ["README.md", ".gitignore", "src/ui/main.rs"] {
        assert_eq!(fs::read_to_string(output.join(name))?, name);
    }
    assert_eq!(fs::read_to_string(output.join("LICENSE"))?, "root license");
    assert_eq!(
        fs::read_to_string(output.join(".github/workflows/ci.yml"))?,
        "ci"
    );
    assert_eq!(
        fs::read_to_string(output.join("THIRD-PARTY-NOTICES.md"))?,
        "notices"
    );
    assert!(!output.join("ignored").exists());
    Ok(())
}

#[test]
fn exact_sdk_preserves_features_and_only_patches_relative_candidates() -> Result<()> {
    for bundled in [true, false] {
        let text = relocate(MANIFEST, "1.2.3", bundled)?;
        assert!(!text.contains("../crates"));
        let manifest: toml::Table = toml::from_str(&text)?;
        let client = &manifest["dependencies"]["mcbtodo-client"];
        assert_eq!(client["version"].as_str(), Some("=1.2.3"));
        assert_eq!(client["default-features"].as_bool(), Some(false));
        assert!(client.get("path").is_none());
        assert_eq!(client["features"][1].as_str(), Some("interactive"));
        if bundled {
            for name in SDK {
                assert_eq!(
                    manifest["patch"]["crates-io"][name]["path"].as_str(),
                    Some(format!("sdk/{name}-1.2.3").as_str())
                );
            }
        } else {
            assert!(manifest.get("patch").is_none());
        }
    }
    assert!(
        relocate(
            &MANIFEST.replace("../crates/client", "/home/build/client"),
            "1.2.3",
            true
        )
        .is_err()
    );
    assert!(relocate(&format!("{MANIFEST}\n[target.'cfg(unix)'.dependencies]\nother = {{ path = '/home/build/private' }}"), "1.2.3", true).is_err());
    Ok(())
}

#[test]
fn lock_rejects_core_dependencies_and_same_version_registry_substitution() -> Result<()> {
    let lock = r#"
[[package]]
name = "mcbtodo-desktop"
version = "1.0.0"
dependencies = ["mcbtodo-client"]
[[package]]
name = "mcbtodo-client"
version = "0.6.0"
"#;
    check_lock(lock, "0.6.0", true)?;
    assert!(check_lock(lock, "0.6.0", false).is_err());
    let registry =
        format!("{lock}source = 'registry+https://github.com/rust-lang/crates.io-index'\n");
    check_lock(&registry, "0.6.0", false)?;
    assert!(check_lock(&registry, "0.6.0", true).is_err());
    assert!(check_lock(lock, "0.6.1", true).is_err());
    for name in [
        "mcbtodo-application",
        "mcbtodo-daemon",
        "mcbtodo-vault",
        "mcbtodo-worker",
        "mcbtodo-storage-sqlite",
        "mcbtodo",
    ] {
        let extra = format!(
            "{registry}[[package]]\nname = '{name}'\nversion = '0.6.0'\nsource = 'registry'\n"
        );
        assert!(check_lock(&extra, "0.6.0", false).is_err());
    }
    let direct = lock.replace(
        "[\"mcbtodo-client\"]",
        "[\"mcbtodo-client\", \"mcbtodo-domain\"]",
    );
    assert!(check_lock(&direct, "0.6.0", true).is_err());
    Ok(())
}

#[test]
fn invalid_client_does_not_leave_a_partial_checkout() -> Result<()> {
    let tmp = fixture()?;
    let root = tmp.path().join("repo");
    let output = tmp.path().join("checkout");
    assert!(checkout(&root, &output, Some(Path::new("missing")), None).is_err());
    assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
    Ok(())
}

#[test]
fn refuses_existing_and_recursive_destinations() -> Result<()> {
    let tmp = fixture()?;
    let root = tmp.path().join("repo");
    let existing = tmp.path().join("empty");
    fs::create_dir(&existing)?;
    assert!(stage(&root, &existing, |_, _| Ok(())).is_err());
    assert_eq!(fs::read_dir(existing)?.count(), 0);
    symlink(root.join("desktop/src"), tmp.path().join("alias"))?;
    for path in [
        "desktop/checkout",
        "desktop/src/ui/../checkout",
        "../alias/checkout",
    ] {
        assert!(stage(&root, Path::new(path), |_, _| Ok(())).is_err());
    }
    assert!(!root.join("desktop/src/checkout").exists());
    Ok(())
}

#[test]
fn source_links_abort_without_partial_files_or_staging_directories() -> Result<()> {
    let tmp = fixture()?;
    let root = tmp.path().join("repo");
    let output = tmp.path().join("checkout");
    for target in ["LICENSE", "desktop/src"] {
        let link = root.join("desktop/src/ui/link");
        symlink(root.join(target), &link)?;
        assert!(stage(&root, &output, |_, _| Ok(())).is_err());
        assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
        fs::remove_file(link)?;
    }
    Ok(())
}
