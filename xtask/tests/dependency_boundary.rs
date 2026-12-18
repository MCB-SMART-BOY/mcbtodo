use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use toml::Value as TomlValue;

const ADAPTER: &str = "mcbtodo-meros-adapter";
const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn packages() -> Vec<Value> {
    let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root())
        .args(["metadata", "--locked", "--format-version", "1", "--no-deps"])
        .output()
        .expect("running cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    serde_json::from_value(metadata["packages"].take()).unwrap()
}

fn is_meros(name: &str) -> bool {
    name == "meros" || name.starts_with("meros-")
}

fn validate_metadata(packages: &[Value]) -> Result<()> {
    for required in [
        ADAPTER,
        "mcbtodo",
        "mcbtodo-daemon",
        "mcbtodo-worker",
        "mcbtodo-vault",
        "mcbtodo-domain",
        "mcbtodo-application",
        "mcbtodo-execution",
        "mcbtodo-ports",
    ] {
        ensure!(
            packages.iter().any(|p| p["name"] == required),
            "workspace package {required} is missing"
        );
    }
    let facade = root().join("../meros/crates/meros").canonicalize()?;
    for package in packages {
        let owner = package["name"].as_str().context("missing package name")?;
        let mut normal = Vec::new();
        for dep in package["dependencies"]
            .as_array()
            .context("missing dependencies")?
        {
            let name = dep["name"].as_str().context("missing dependency name")?;
            if is_meros(name) {
                ensure!(
                    owner == ADAPTER && name == "meros" && dep["kind"].is_null(),
                    "{owner} must not directly depend on {name} outside the adapter's facade dependency"
                );
                let path = dep["path"].as_str().map(PathBuf::from);
                ensure!(
                    dep["source"].is_null()
                        && dep["optional"] == false
                        && dep["features"].as_array().is_some_and(|features| features
                            .iter()
                            .any(|feature| feature == "runtime"))
                        && path.and_then(|p| p.canonicalize().ok()).as_ref() == Some(&facade),
                    "{ADAPTER} must use the sibling Meros facade with runtime"
                );
            }
            if name == ADAPTER {
                ensure!(
                    matches!(owner, "mcbtodo" | "mcbtodo-daemon" | "mcbtodo-application"),
                    "{owner} must not depend on {ADAPTER}"
                );
                ensure!(
                    dep["optional"] == true
                        && package["features"]["meros-graph"]
                            .as_array()
                            .is_some_and(|features| features
                                .iter()
                                .any(|f| f == "dep:mcbtodo-meros-adapter")),
                    "{owner} must opt in through meros-graph"
                );
            }
            if owner == ADAPTER && dep["kind"].is_null() {
                normal.push(name);
                if name != "meros" {
                    ensure!(
                        dep["source"] == REGISTRY && dep["path"].is_null(),
                        "{ADAPTER} must use crates.io for {name}"
                    );
                }
            }
        }
        if owner == ADAPTER {
            ensure!(
                package["license"] == "Apache-2.0",
                "unexpected adapter license"
            );
            let manifest = package["manifest_path"]
                .as_str()
                .context("missing manifest")?;
            ensure!(
                Path::new(manifest) == root().join("crates/meros-adapter/Cargo.toml"),
                "unexpected adapter path"
            );
            normal.sort_unstable();
            ensure!(
                normal == ["meros", "serde", "serde_json", "sha2"],
                "unexpected adapter dependencies {normal:?}"
            );
        }
    }
    Ok(())
}

// A registry or git copy can introduce an incompatible second set of
// ObjectId/Store types. Keep the module count and versions free to evolve.
fn validate_lock(packages: &[TomlValue]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for package in packages {
        let name = package["name"].as_str().context("missing package name")?;
        if is_meros(name) {
            ensure!(
                package.get("source").is_none() && seen.insert(name),
                "expected a single local copy of {name}"
            );
        }
    }
    ensure!(seen.contains("meros"), "missing Meros facade");
    Ok(())
}

#[test]
fn meros_adapter_dependency_boundary_baseline_passes() -> Result<()> {
    validate_metadata(&packages())?;
    let lock: TomlValue = toml::from_str(&fs::read_to_string(root().join("Cargo.lock"))?)?;
    validate_lock(lock["package"].as_array().context("missing packages")?)
}

#[test]
fn dependency_guard_rejects_bypasses() {
    let baseline = packages();
    let rejects = |owner: &str, edit: fn(&mut Vec<Value>)| {
        let mut packages = baseline.clone();
        let package = packages.iter_mut().find(|p| p["name"] == owner).unwrap();
        edit(package["dependencies"].as_array_mut().unwrap());
        assert!(
            validate_metadata(&packages).is_err(),
            "accepted bypass in {owner}"
        );
    };
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["source"] = json!(REGISTRY);
        dep["path"] = Value::Null;
    });
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["path"] = json!(root());
    });
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["features"] = json!([]);
    });
    rejects(ADAPTER, |deps| deps.push(json!({"name":"mcbtodo-domain"})));
    rejects(ADAPTER, |deps| {
        deps.push(json!({"name":"meros-core", "kind":"dev"}))
    });
    rejects("mcbtodo-vault", |deps| deps.push(json!({"name":ADAPTER})));
    rejects("mcbtodo-tui", |deps| {
        deps.push(json!({"name":ADAPTER, "optional":true}))
    });
    rejects("mcbtodo-application", |deps| {
        deps.iter_mut().find(|d| d["name"] == ADAPTER).unwrap()["optional"] = json!(false);
    });
    rejects("mcbtodo-application", |deps| {
        deps.push(json!({"name":"meros"}))
    });
    rejects("mcbtodo-application", |deps| {
        deps.push(json!({"name":"meros-core"}))
    });
}

#[test]
fn lock_guard_rejects_registry_git_and_duplicate_meros_packages() {
    let facade: TomlValue = toml::toml! { name = "meros" }.into();
    for extra in [
        toml::toml! { name = "meros-core"
        source = "registry+https://github.com/rust-lang/crates.io-index" },
        toml::toml! { name = "meros-core"
        source = "git+https://github.com/MCB-SMART-BOY/meros" },
        toml::toml! { name = "meros" },
    ] {
        assert!(validate_lock(&[facade.clone(), extra.into()]).is_err());
    }
}
