use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{Value, json};
use toml::Value as TomlValue;

const ADAPTER: &str = "mcbtodo-meros-adapter";
const CRATES_IO_REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
const ALLOWED_NORMAL_DEPENDENCIES: [&str; 4] = ["meros-core", "serde", "serde_json", "sha2"];
/// Only the product entry binary and application layer may opt into the
/// Meros adapter behind the optional `meros-graph` feature. Domain, Vault,
/// workflow, execution, storage, client and TUI crates stay independent.
const ALLOWED_ADAPTER_DEPENDENTS: [&str; 3] = ["mcbtodo", "mcbtodo-daemon", "mcbtodo-application"];
const PRODUCTION_PACKAGES: [&str; 8] = [
    "mcbtodo",
    "mcbtodo-daemon",
    "mcbtodo-worker",
    "mcbtodo-vault",
    "mcbtodo-domain",
    "mcbtodo-application",
    "mcbtodo-execution",
    "mcbtodo-ports",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is inside the workspace root")
        .to_path_buf()
}

fn cargo_metadata(root: &Path) -> Value {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(["metadata", "--locked", "--format-version", "1", "--no-deps"])
        .output()
        .expect("running cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parsing cargo metadata")
}

fn validate_metadata(metadata: &Value) -> Result<(), String> {
    let packages = metadata["packages"]
        .as_array()
        .ok_or_else(|| "cargo metadata has no packages array".to_owned())?;
    let mut adapter_found = false;

    for package in packages {
        let package_name = package["name"]
            .as_str()
            .ok_or_else(|| "package has no name".to_owned())?;
        let dependencies = package["dependencies"]
            .as_array()
            .ok_or_else(|| format!("package {package_name} has no dependencies array"))?;

        if package_name == ADAPTER {
            adapter_found = true;
            if package["license"].as_str() != Some("Apache-2.0") {
                return Err(format!("{ADAPTER} must declare Apache-2.0"));
            }
            let manifest = package["manifest_path"]
                .as_str()
                .ok_or_else(|| format!("{ADAPTER} has no manifest path"))?;
            if !Path::new(manifest)
                .ends_with(Path::new("crates").join("meros-adapter").join("Cargo.toml"))
            {
                return Err(format!(
                    "{ADAPTER} manifest is outside crates/meros-adapter: {manifest}"
                ));
            }

            let mut normal_names = Vec::new();
            for dependency in dependencies.iter().filter(|dep| dep["kind"].is_null()) {
                let name = dependency["name"]
                    .as_str()
                    .ok_or_else(|| "dependency has no name".to_owned())?;
                normal_names.push(name.to_owned());
                if name == "mcbtodo" || name.starts_with("mcbtodo-") {
                    return Err(format!(
                        "{ADAPTER} must not have normal mcbtodo dependency {name}"
                    ));
                }
                if !ALLOWED_NORMAL_DEPENDENCIES.contains(&name) {
                    return Err(format!(
                        "{ADAPTER} normal dependency {name} is not in the allowlist"
                    ));
                }
                if dependency["path"]
                    .as_str()
                    .is_some_and(|path| !path.is_empty())
                {
                    return Err(format!(
                        "{ADAPTER} normal dependency {name} must not use a path dependency"
                    ));
                }
                if dependency["source"].as_str() != Some(CRATES_IO_REGISTRY) {
                    return Err(format!(
                        "{ADAPTER} normal dependency {name} must come from crates.io registry"
                    ));
                }
                if name == "meros-core" {
                    if dependency["req"].as_str() != Some("=0.3.0") {
                        return Err(format!(
                            "{ADAPTER} meros-core must be exact-pinned to =0.3.0, got {:?}",
                            dependency["req"]
                        ));
                    }
                    if dependency["optional"].as_bool() == Some(true) {
                        return Err(format!("{ADAPTER} meros-core must not be optional"));
                    }
                }
            }
            for required in ALLOWED_NORMAL_DEPENDENCIES {
                if !normal_names.iter().any(|name| name == required) {
                    return Err(format!(
                        "{ADAPTER} is missing expected normal dependency {required}"
                    ));
                }
            }
            if normal_names.len() != ALLOWED_NORMAL_DEPENDENCIES.len() {
                return Err(format!(
                    "{ADAPTER} has unexpected normal dependencies: {normal_names:?}"
                ));
            }
        } else {
            for dependency in dependencies {
                let name = dependency["name"]
                    .as_str()
                    .ok_or_else(|| "dependency has no name".to_owned())?;
                if name.starts_with("meros-") {
                    return Err(format!(
                        "workspace package {package_name} must not directly depend on Meros crate {name}; only {ADAPTER} may"
                    ));
                }
                if name == ADAPTER {
                    if !ALLOWED_ADAPTER_DEPENDENTS.contains(&package_name) {
                        return Err(format!(
                            "workspace package {package_name} must not depend on {ADAPTER}"
                        ));
                    }
                    if dependency["optional"].as_bool() != Some(true) {
                        return Err(format!(
                            "workspace package {package_name} adapter dependency must be optional behind the meros-graph feature"
                        ));
                    }
                }
            }
        }
    }

    if !adapter_found {
        return Err(format!("workspace package {ADAPTER} is missing"));
    }
    for required in PRODUCTION_PACKAGES {
        if !packages.iter().any(|package| package["name"] == required) {
            return Err(format!("expected production package {required} is missing"));
        }
    }
    Ok(())
}

fn validate_lock(lock: &TomlValue) -> Result<(), String> {
    let packages = lock
        .get("package")
        .and_then(TomlValue::as_array)
        .ok_or_else(|| "Cargo.lock has no package array".to_owned())?;
    let mut meros_count = 0usize;
    let mut meros_core_found = false;

    for package in packages {
        let name = package
            .get("name")
            .and_then(TomlValue::as_str)
            .ok_or_else(|| "Cargo.lock package has no name".to_owned())?;
        if !name.starts_with("meros-") {
            continue;
        }
        meros_count += 1;
        let version = package
            .get("version")
            .and_then(TomlValue::as_str)
            .unwrap_or("<missing>");
        let source = package.get("source").and_then(TomlValue::as_str);
        if source != Some(CRATES_IO_REGISTRY) {
            return Err(format!(
                "Cargo.lock {name} {version} must come from crates.io registry, got {source:?}"
            ));
        }
        let checksum = package
            .get("checksum")
            .and_then(TomlValue::as_str)
            .ok_or_else(|| format!("Cargo.lock {name} {version} has no checksum"))?;
        if checksum.len() != 64
            || !checksum
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(format!(
                "Cargo.lock {name} {version} has invalid checksum {checksum}"
            ));
        }
        if name == "meros-core" {
            if version != "0.3.0" {
                return Err(format!(
                    "Cargo.lock meros-core version must be 0.3.0, got {version}"
                ));
            }
            meros_core_found = true;
        }
    }

    if !meros_core_found {
        return Err("Cargo.lock is missing meros-core".to_owned());
    }
    if meros_count < 16 {
        return Err(format!(
            "Cargo.lock should contain meros-core and its 15 transitive Meros crates, found {meros_count}"
        ));
    }
    Ok(())
}

fn workspace_lock() -> TomlValue {
    let text = fs::read_to_string(workspace_root().join("Cargo.lock")).expect("reading Cargo.lock");
    toml::from_str(&text).expect("parsing Cargo.lock")
}

#[test]
fn meros_adapter_dependency_boundary_baseline_passes() {
    let root = workspace_root();
    let metadata = cargo_metadata(&root);
    validate_metadata(&metadata).expect("baseline workspace metadata must satisfy the boundary");
    validate_lock(&workspace_lock()).expect("baseline Cargo.lock must satisfy the boundary");
}

#[test]
fn dependency_guard_rejects_unpinned_path_or_production_use() {
    let baseline = cargo_metadata(&workspace_root());
    let packages = baseline["packages"].as_array().unwrap();
    let adapter_index = packages
        .iter()
        .position(|package| package["name"] == ADAPTER)
        .unwrap();
    let meros_core_dep_index = packages[adapter_index]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .position(|dependency| dependency["name"] == "meros-core" && dependency["kind"].is_null())
        .unwrap();
    let vault_index = packages
        .iter()
        .position(|package| package["name"] == "mcbtodo-vault")
        .unwrap();

    let mut unpinned = baseline.clone();
    unpinned["packages"][adapter_index]["dependencies"][meros_core_dep_index]["req"] =
        json!("^0.3.0");
    assert!(
        validate_metadata(&unpinned)
            .unwrap_err()
            .contains("exact-pinned")
    );

    let mut path_dependency = baseline.clone();
    path_dependency["packages"][adapter_index]["dependencies"][meros_core_dep_index]["path"] =
        json!("../meros/crates/core");
    path_dependency["packages"][adapter_index]["dependencies"][meros_core_dep_index]["source"] =
        Value::Null;
    assert!(
        validate_metadata(&path_dependency)
            .unwrap_err()
            .contains("path dependency")
    );

    let mut non_registry = baseline.clone();
    non_registry["packages"][adapter_index]["dependencies"][meros_core_dep_index]["source"] =
        json!("git+https://github.com/MCB-SMART-BOY/meros");
    assert!(
        validate_metadata(&non_registry)
            .unwrap_err()
            .contains("crates.io registry")
    );

    let mut mcbtodo_normal = baseline.clone();
    mcbtodo_normal["packages"][adapter_index]["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": "mcbtodo-domain",
            "req": "^0.1.0",
            "kind": null,
            "source": null,
            "path": "crates/domain",
            "optional": false,
            "uses_default_features": true,
            "features": [],
            "target": null,
            "rename": null
        }));
    assert!(validate_metadata(&mcbtodo_normal).is_err());

    let mut production_dependency = baseline.clone();
    production_dependency["packages"][vault_index]["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": ADAPTER,
            "req": "^0.1.0",
            "kind": null,
            "source": null,
            "path": "crates/meros-adapter",
            "optional": false,
            "uses_default_features": true,
            "features": [],
            "target": null,
            "rename": null
        }));
    assert!(
        validate_metadata(&production_dependency)
            .unwrap_err()
            .contains("must not depend on")
    );

    let mut tui_dependency = baseline.clone();
    let tui_index = tui_dependency["packages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|package| package["name"] == "mcbtodo-tui")
        .unwrap();
    tui_dependency["packages"][tui_index]["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": ADAPTER,
            "req": "^0.1.0",
            "kind": null,
            "source": null,
            "path": "crates/meros-adapter",
            "optional": true,
            "uses_default_features": true,
            "features": [],
            "target": null,
            "rename": null
        }));
    assert!(
        validate_metadata(&tui_dependency)
            .unwrap_err()
            .contains("must not depend on")
    );

    let mut non_optional_application = baseline.clone();
    match non_optional_application["packages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|package| package["name"] == "mcbtodo-application")
        .unwrap()["dependencies"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|dependency| dependency["name"] == ADAPTER)
    {
        Some(dependency) => dependency["optional"] = json!(false),
        None => panic!("application must depend on the adapter behind its feature"),
    }
    assert!(
        validate_metadata(&non_optional_application)
            .unwrap_err()
            .contains("must be optional")
    );

    let mut direct_meros = baseline.clone();
    let application_index = direct_meros["packages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|package| package["name"] == "mcbtodo-application")
        .unwrap();
    direct_meros["packages"][application_index]["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": "meros-core",
            "req": "=0.3.0",
            "kind": null,
            "source": "registry+https://github.com/rust-lang/crates.io-index",
            "optional": false,
            "uses_default_features": true,
            "features": [],
            "target": null,
            "rename": null
        }));
    assert!(
        validate_metadata(&direct_meros)
            .unwrap_err()
            .contains("must not directly depend on Meros")
    );
}

#[test]
fn lock_guard_rejects_non_registry_or_missing_checksum_entries() {
    let baseline = workspace_lock();
    let packages = baseline
        .get("package")
        .and_then(TomlValue::as_array)
        .unwrap();
    let meros_core_index = packages
        .iter()
        .position(|package| package.get("name").and_then(TomlValue::as_str) == Some("meros-core"))
        .unwrap();

    let mut git_source = baseline.clone();
    if let TomlValue::Table(table) = &mut git_source
        .get_mut("package")
        .unwrap()
        .as_array_mut()
        .unwrap()[meros_core_index]
    {
        table.insert(
            "source".to_owned(),
            TomlValue::String("git+https://github.com/MCB-SMART-BOY/meros".to_owned()),
        );
    }
    assert!(
        validate_lock(&git_source)
            .unwrap_err()
            .contains("crates.io registry")
    );

    let mut missing_checksum = baseline.clone();
    if let TomlValue::Table(table) = &mut missing_checksum
        .get_mut("package")
        .unwrap()
        .as_array_mut()
        .unwrap()[meros_core_index]
    {
        table.remove("checksum");
    }
    assert!(
        validate_lock(&missing_checksum)
            .unwrap_err()
            .contains("no checksum")
    );

    let mut bad_checksum = baseline.clone();
    if let TomlValue::Table(table) = &mut bad_checksum
        .get_mut("package")
        .unwrap()
        .as_array_mut()
        .unwrap()[meros_core_index]
    {
        table.insert(
            "checksum".to_owned(),
            TomlValue::String("not-a-checksum".to_owned()),
        );
    }
    assert!(
        validate_lock(&bad_checksum)
            .unwrap_err()
            .contains("invalid checksum")
    );
}
