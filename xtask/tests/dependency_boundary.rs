use std::{collections::BTreeSet, env, fs, path::Path, process::Command};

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
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--all-features",
        ])
        .output()
        .expect("running cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let all: Vec<Value> = serde_json::from_value(metadata["packages"].take()).unwrap();
    let members = metadata["workspace_members"].as_array().unwrap();
    for name in GRAPH_PACKAGES {
        let entries: Vec<_> = all.iter().filter(|p| p["name"] == name).collect();
        assert!(
            matches!(entries.as_slice(), [package] if package["source"] == REGISTRY),
            "expected one crates.io source for {name}"
        );
    }
    all.into_iter()
        .filter(|p| members.contains(&p["id"]))
        .collect()
}

fn is_meros(name: &str) -> bool {
    matches!(name, "meros" | "libmeros") || name.starts_with("meros-")
}

fn validate_metadata(packages: &[Value]) -> Result<()> {
    for required in [
        ADAPTER,
        "mcbtodo",
        "mcbtodo-daemon",
        "mcbtodo-worker",
        "mcbtodo-vault",
        "mcbtodo-storage-sqlite",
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
    for package in packages {
        let owner = package["name"].as_str().context("missing package name")?;
        let mut normal = Vec::new();
        for dep in package["dependencies"]
            .as_array()
            .context("missing dependencies")?
        {
            let name = dep["name"].as_str().context("missing dependency name")?;
            if dep["kind"].is_null() {
                ensure!(
                    !matches!(
                        (owner, name),
                        (
                            "mcbtodo-vault" | "mcbtodo-application" | "mcbtodo-domain",
                            "rusqlite"
                        ) | ("mcbtodo-domain", "mcbtodo-vault" | "mcbtodo-storage-sqlite")
                            | (
                                "mcbtodo-storage-sqlite",
                                "mcbtodo-vault" | "mcbtodo-application"
                            )
                            | ("mcbtodo-application", "mcbtodo-storage-sqlite")
                    ),
                    "invalid workspace storage dependency {owner} -> {name}"
                );
            }
            if name == "meros-dag" {
                ensure!(
                    owner == "mcbtodo-domain"
                        && dep["kind"].is_null()
                        && dep["source"] == REGISTRY
                        && dep["path"].is_null()
                        && dep["req"] == "^0.2.0"
                        && dep["optional"] == false,
                    "only the domain may use the standalone DAG utility"
                );
            } else if is_meros(name) {
                ensure!(
                    owner == ADAPTER && name == "meros" && dep["kind"].is_null(),
                    "{owner} must not directly depend on {name} outside the adapter's facade dependency"
                );
                ensure!(
                    dep["source"] == REGISTRY
                        && dep["path"].is_null()
                        && dep["req"] == "^0.5.0"
                        && dep["optional"] == false
                        && dep["features"].as_array().is_some_and(|features| features
                            .iter()
                            .any(|feature| feature == "runtime")),
                    "{ADAPTER} must use the published Meros facade with runtime",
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
                ensure!(
                    dep["source"] == REGISTRY && dep["path"].is_null(),
                    "{ADAPTER} must use crates.io for {name}"
                );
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
                normal == ["hex", "meros", "serde", "serde_json", "sha2", "uuid"],
                "unexpected adapter dependencies {normal:?}"
            );
        }
    }
    Ok(())
}

// A second registry or git copy can introduce an incompatible second set of
// ObjectId/Store types. Standalone clients only need the same DAG utility.
const GRAPH_PACKAGES: [&str; 3] = ["meros", "libmeros", "meros-dag"];

fn validate_lock(packages: &[TomlValue], expected: &[&str]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for package in packages {
        let name = package["name"].as_str().context("missing package name")?;
        if is_meros(name) {
            ensure!(
                package.get("source").and_then(TomlValue::as_str) == Some(REGISTRY)
                    && package
                        .get("checksum")
                        .and_then(TomlValue::as_str)
                        .is_some_and(|s| s.len() == 64
                            && s.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
                    && seen.insert(name),
                "expected one checksummed crates.io release for {name}"
            );
        }
    }
    ensure!(
        seen == expected.iter().copied().collect(),
        "unexpected Meros package set {seen:?}, expected {expected:?}"
    );
    Ok(())
}

fn dag(packages: &[TomlValue]) -> Result<&TomlValue> {
    packages
        .iter()
        .find(|p| p["name"].as_str() == Some("meros-dag"))
        .context("missing DAG utility")
}

fn validate_client_lock(packages: &[TomlValue], expected: &TomlValue) -> Result<()> {
    validate_lock(packages, &["meros-dag"])?;
    ensure!(
        dag(packages)? == expected,
        "DAG release differs from the main workspace"
    );
    Ok(())
}

#[test]
fn meros_adapter_dependency_boundary_baseline_passes() -> Result<()> {
    validate_metadata(&packages())?;
    let primary: TomlValue = toml::from_str(&fs::read_to_string(root().join("Cargo.lock"))?)?;
    let packages = primary["package"].as_array().context("missing packages")?;
    validate_lock(packages, &GRAPH_PACKAGES)?;
    let expected = dag(packages)?;
    for path in [
        "examples/sdk-daily/Cargo.lock",
        "apps/android/native/Cargo.lock",
        "apps/android-owner/Cargo.lock",
    ] {
        let lock: TomlValue = toml::from_str(&fs::read_to_string(root().join(path))?)?;
        validate_client_lock(
            lock["package"].as_array().context("missing packages")?,
            expected,
        )
        .with_context(|| format!("checking {path}"))?;
    }
    Ok(())
}

#[test]
fn standalone_clients_must_share_the_same_published_dag() -> Result<()> {
    let lock: TomlValue = toml::from_str(&fs::read_to_string(root().join("Cargo.lock"))?)?;
    let expected = dag(lock["package"].as_array().context("missing packages")?)?;
    validate_client_lock(std::slice::from_ref(expected), expected)?;
    for field in ["version", "checksum"] {
        let mut changed = expected.clone();
        changed
            .as_table_mut()
            .unwrap()
            .insert(field.into(), "different".into());
        assert!(validate_client_lock(&[changed], expected).is_err());
    }
    Ok(())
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
    rejects("mcbtodo-vault", |deps| {
        deps.push(json!({"name":"rusqlite"}))
    });
    rejects("mcbtodo-application", |deps| {
        deps.push(json!({"name":"mcbtodo-storage-sqlite"}))
    });
    rejects("mcbtodo-domain", |deps| deps.push(json!({"name":"meros"})));
    rejects("mcbtodo-application", |deps| {
        deps.push(json!({"name":"libmeros"}))
    });
    rejects("mcbtodo-domain", |deps| {
        deps.iter_mut().find(|d| d["name"] == "meros-dag").unwrap()["path"] = json!(root());
    });
    rejects("mcbtodo-vault", |deps| {
        deps.push(json!({"name":"meros-dag"}))
    });
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["source"] = Value::Null;
        dep["path"] = Value::Null;
    });
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["path"] = json!(root());
    });
    rejects(ADAPTER, |deps| {
        let dep = deps.iter_mut().find(|d| d["name"] == "meros").unwrap();
        dep["req"] = json!("^0.4.0");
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
fn lock_guard_rejects_path_git_and_duplicate_meros_packages() -> Result<()> {
    let lock: TomlValue = toml::from_str(&fs::read_to_string(root().join("Cargo.lock"))?)?;
    let baseline = lock["package"].as_array().context("missing packages")?;
    validate_lock(baseline, &GRAPH_PACKAGES)?;
    let mut without_store = baseline.clone();
    without_store.retain(|p| p["name"].as_str() != Some("libmeros"));
    assert!(validate_lock(&without_store, &GRAPH_PACKAGES).is_err());
    for field in ["source", "checksum"] {
        let mut packages = baseline.clone();
        let dag = packages
            .iter_mut()
            .find(|p| p["name"].as_str() == Some("meros-dag"))
            .unwrap();
        dag.as_table_mut().unwrap().remove(field);
        assert!(validate_lock(&packages, &GRAPH_PACKAGES).is_err());
    }
    for name in ["meros", "libmeros"] {
        let mut packages = baseline.clone();
        let idx = packages
            .iter()
            .position(|p| p["name"].as_str() == Some(name))
            .unwrap();
        packages.push(packages[idx].clone());
        assert!(validate_lock(&packages, &GRAPH_PACKAGES).is_err());
        packages.pop();
        packages[idx].as_table_mut().unwrap().insert(
            "source".into(),
            format!("git+https://github.com/MCB-SMART-BOY/{name}").into(),
        );
        assert!(validate_lock(&packages, &GRAPH_PACKAGES).is_err());
    }
    Ok(())
}

#[test]
fn one_product_executable() {
    let mut programs = Vec::new();
    for package in packages() {
        if package["name"] == "mcbtodo-xtask" {
            continue;
        }
        for target in package["targets"].as_array().unwrap() {
            if target["kind"] == json!(["bin"]) {
                programs.push((package["name"].clone(), target["name"].clone()));
            }
        }
    }
    assert_eq!(programs, [(json!("mcbtodo"), json!("mcbtodo"))]);
}

#[test]
fn client_frontends_use_the_sdk_for_transport() -> Result<()> {
    let packages = packages();
    for name in ["mcbtodo", "mcbtodo-tui"] {
        let package = packages
            .iter()
            .find(|p| p["name"] == name)
            .context("frontend package missing")?;
        let normal = package["dependencies"]
            .as_array()
            .context("dependencies")?
            .iter()
            .filter(|dep| dep["kind"].is_null())
            .filter_map(|dep| dep["name"].as_str())
            .collect::<BTreeSet<_>>();
        assert!(normal.contains("mcbtodo-client"));
        assert!(
            !normal.contains("mcbtodo-protocol"),
            "{name} bypasses SDK transport"
        );
        if name == "mcbtodo-tui" {
            for dep in [
                "mcbtodo-application",
                "mcbtodo-vault",
                "mcbtodo-storage-sqlite",
            ] {
                assert!(!normal.contains(dep), "{name} bypasses SDK via {dep}");
            }
        }
    }
    Ok(())
}

#[test]
fn core_is_independent_of_the_desktop() -> Result<()> {
    let lock: TomlValue = toml::from_str(&fs::read_to_string(root().join("Cargo.lock"))?)?;
    for package in lock["package"].as_array().context("lockfile packages")? {
        let name = package["name"].as_str().context("package name")?;
        assert!(
            name != "mcbtodo-desktop" && !name.starts_with("gpui"),
            "unexpected desktop dependency {name}"
        );
    }
    Ok(())
}

#[test]
fn markdown_cli_cannot_reach_around_the_local_adapter() -> Result<()> {
    // The SQLite owner, backup and diagnostic entry points still need host
    // privileges. Check the actual Markdown consumers rather than forbidding
    // the CLI package's host dependencies wholesale.
    let cli = root().join("apps/mcbtodo/src");
    for file in [
        "vault_cli.rs",
        "logical_sync_cli.rs",
        "projection_cli.rs",
        "migration_cli.rs",
        "scheduling_cli.rs",
        "focus_report.rs",
        "workflow.rs",
        "mcp/tools.rs",
    ] {
        let source = fs::read_to_string(cli.join(file))?;
        for direct in ["mcbtodo_vault", "mcbtodo_application"] {
            assert!(
                !source.contains(direct),
                "{file} bypasses the SDK via {direct}"
            );
        }
    }
    for file in ["lib.rs", "doctor.rs"] {
        let source = fs::read_to_string(cli.join(file))?;
        for direct in ["VaultCommands", "VaultQueries", "VaultStore"] {
            assert!(!source.contains(direct), "{file} uses {direct} directly");
        }
    }
    Ok(())
}

#[test]
fn no_sdk_feature_can_link_a_workspace_store_or_offline_owner() -> Result<()> {
    let packages = packages();
    let client = packages
        .iter()
        .find(|p| p["name"] == "mcbtodo-client")
        .context("SDK missing")?;
    let adapters = [
        "mcbtodo-agent-codex",
        "mcbtodo-agent-omp",
        "mcbtodo-agent-opencode",
        "mcbtodo-agent-pi",
    ];
    let mut native = BTreeSet::new();
    for dep in client["dependencies"].as_array().context("dependencies")? {
        let name = dep["name"].as_str().context("dependency name")?;
        if name.starts_with("mcbtodo") {
            if adapters.contains(&name) {
                assert!(native.insert(name));
                assert_eq!(dep["optional"], true);
                assert_eq!(dep["target"], r#"cfg(target_os = "linux")"#);
                let gate = format!("dep:{name}");
                let owners: Vec<_> = client["features"]
                    .as_object()
                    .context("SDK features")?
                    .iter()
                    .filter(|(_, list)| {
                        list.as_array()
                            .is_some_and(|v| v.iter().any(|f| f == &gate))
                    })
                    .map(|(feature, _)| feature.as_str())
                    .collect();
                assert_eq!(owners, ["native-agent"]);
            }
            assert!(
                adapters.contains(&name)
                    || matches!(
                        name,
                        "mcbtodo-domain"
                            | "mcbtodo-platform"
                            | "mcbtodo-protocol"
                            | "mcbtodo-workflow"
                    ),
                "unexpected SDK dependency {name}"
            );
            let library = packages
                .iter()
                .find(|p| p["name"] == name)
                .context("SDK library missing")?;
            let version = library["version"].as_str().context("library version")?;
            assert_eq!(dep["req"], format!("={version}"));
        }
    }
    assert_eq!(native, adapters.into_iter().collect());
    // Also inspect the edges behind the SDK. A new adapter must not link
    // a store, a local execution owner or another program's transport.
    for package in &packages {
        let owner = package["name"].as_str().context("library name")?;
        if !(native.contains(owner)
            || matches!(
                owner,
                "mcbtodo-domain"
                    | "mcbtodo-ports"
                    | "mcbtodo-platform"
                    | "mcbtodo-protocol"
                    | "mcbtodo-workflow"
            ))
        {
            continue;
        }
        for edge in package["dependencies"].as_array().context("dependencies")? {
            let name = edge["name"].as_str().context("dependency name")?;
            if name.starts_with("mcbtodo") && edge["kind"] != "dev" {
                assert!(
                    matches!(
                        name,
                        "mcbtodo-domain"
                            | "mcbtodo-ports"
                            | "mcbtodo-platform"
                            | "mcbtodo-protocol"
                            | "mcbtodo-workflow"
                    ),
                    "{owner} pulls in {name}"
                );
            }
        }
    }
    assert!(client["features"].get("markdown-local").is_none());
    Ok(())
}
