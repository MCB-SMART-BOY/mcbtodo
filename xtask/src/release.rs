//! Only a clean, tagged build may persist publishable distributions.
//! Rehearsals exercise the same pipeline, then discard the staging directory.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
use serde_json::json;
use std::{path::Path, process::Command};

const VERSION: &str = env!("CARGO_PKG_VERSION");

// Provenance identifies the exact executable. Its package version is not an
// input to Desktop's runtime requirements.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn check_core_contract(exe: &Path, version: &str) -> Result<()> {
    let home = tempfile::tempdir()?;
    let output = Command::new(exe.canonicalize()?)
        .arg("--build-info")
        .env_clear()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .current_dir(home.path())
        .output()
        .with_context(|| format!("probing {}", exe.display()))?;
    ensure!(output.status.success(), "core contract probe failed");
    validate_contract(&serde_json::from_slice(&output.stdout)?, version)?;
    ensure!(
        std::fs::read_dir(home.path())?.next().is_none(),
        "core contract probe wrote to its temporary home"
    );
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
fn validate_contract(info: &Value, version: &str) -> Result<()> {
    ensure!(
        *info
            == json!({"program":"mcbtodo", "version": version, "workspace_contract":mcbtodo_client::WORKSPACE_CONTRACT,"workspace_ipc": mcbtodo_client::WORKSPACE_IPC}),
        "core build info disagrees with the selected version or workspace contract: {info}"
    );
    Ok(())
}

pub(crate) fn checkout(root: &Path, tagged: bool) -> Result<String> {
    let git = |args: &[&str]| -> Result<String> {
        let output = Command::new("git").current_dir(root).args(args).output()?;
        ensure!(output.status.success(), "git {args:?} failed");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    };
    let head = git(&["rev-parse", "--verify", "HEAD"])?;
    if tagged {
        let tag = format!("refs/tags/v{VERSION}^{{commit}}");
        ensure!(
            git(&["rev-parse", "--verify", &tag])? == head,
            "expected HEAD at v{VERSION}"
        );
    }
    ensure!(
        git(&["status", "--porcelain", "--untracked-files=all"])?.is_empty(),
        "release checkout must be clean. Inspect with git status --porcelain --untracked-files=all"
    );
    Ok(head)
}

pub(crate) fn check_vcs(bytes: &[u8], head: &str, path: &Path) -> Result<()> {
    let info: Value = serde_json::from_slice(bytes)?;
    let git = &info["git"];
    ensure!(
        git["sha1"] == head
            && git.get("dirty").is_none_or(|v| v == false)
            && info["path_in_vcs"].as_str().map(Path::new) == Some(path),
        "wrong or dirty Cargo source for {} (expected {head})",
        path.display()
    );
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod native {
    use super::*;
    use crate::engineering::{artifacts, cargo, digest};
    use std::{
        collections::BTreeMap,
        env::{
            self,
            consts::{ARCH, EXE_SUFFIX, OS},
        },
        fs,
        path::PathBuf,
    };

    const CORE_FEATURES: [&str; 2] = ["default", "meros-graph"];

    fn validate(msg: &Value) -> Result<()> {
        if msg["reason"] != "compiler-artifact" {
            return Ok(());
        }
        let name = msg["target"]["name"]
            .as_str()
            .context("missing target name")?;
        let features = msg["features"].as_array().context("missing features")?;
        ensure!(
            !features.iter().any(|v| v == "effect-crash-test"),
            "fault injection in {name}"
        );
        if name == "mcbtodo" || name.starts_with("mcbtodo_") {
            let profile = &msg["profile"];
            ensure!(
                profile["opt_level"] == "3"
                    && profile["debug_assertions"] == false
                    && profile["test"] == false,
                "unexpected release profile for {name}: {profile}"
            );
            if msg["executable"].is_string() {
                ensure!(
                    name == "mcbtodo"
                        && msg["features"] == json!(CORE_FEATURES)
                        && msg["fresh"] == false,
                    "wrong features or reused {name} binary"
                );
            }
        }
        Ok(())
    }

    // Keep host paths out of diagnostics embedded in the shipped executable.
    // Cargo's encoded form preserves spaces, including in Windows user profiles.
    fn remap(source: &Path, target: &Path) -> Result<String> {
        let mut flags = Vec::new();
        for (key, replacement) in [
            ("HOME", "/build/home"),
            ("USERPROFILE", "/build/home"),
            ("CARGO_HOME", "/build/cargo"),
            ("RUSTUP_HOME", "/build/rustup"),
        ] {
            if let Some(dir) = env::var_os(key).map(PathBuf::from)
                && dir.is_absolute()
            {
                flags.push((dir, replacement));
            }
        }
        flags.push((source.to_path_buf(), "/build/mcbtodo"));
        flags.push((target.to_path_buf(), "/build/target"));
        let mut encoded = Vec::new();
        for (dir, replacement) in flags {
            let path = dir.to_str().context("non-UTF8 release path")?;
            ensure!(!path.contains('\x1f'), "invalid release path");
            encoded.push(format!("--remap-path-prefix={path}={replacement}"));
        }
        Ok(encoded.join("\x1f"))
    }

    fn compile(source: &Path, target: &Path) -> Result<PathBuf> {
        let mut cmd = cargo(source);
        #[cfg(target_os = "macos")]
        crate::macos::configure(&mut cmd)?;
        cmd.args(["build", "--release", "-p", "mcbtodo", "--target-dir"])
            .arg(target);
        for (key, _) in env::vars_os() {
            let key = key.to_string_lossy();
            if key.starts_with("MCBTODO_NIX_")
                || key.starts_with("CARGO_PROFILE_RELEASE_")
                || key.ends_with("RUSTFLAGS")
                || matches!(
                    key.as_ref(),
                    "RUSTC_WRAPPER"
                        | "RUSTC_WORKSPACE_WRAPPER"
                        | "CARGO_BUILD_RUSTC_WRAPPER"
                        | "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"
                        | "CARGO_BUILD_TARGET"
                        | "CARGO_BUILD_BUILD_DIR"
                        | "CARGO_INCREMENTAL"
                )
            {
                cmd.env_remove(key.as_ref());
            }
        }
        cmd.env("CARGO_ENCODED_RUSTFLAGS", remap(source, target)?);
        let bin = artifacts(cmd, &["mcbtodo"], validate)?;
        ensure!(
            bin.canonicalize()? == target.join("release").canonicalize()?,
            "unexpected release output {}",
            bin.display()
        );
        let file = bin.join(format!("mcbtodo{EXE_SUFFIX}"));
        ensure!(
            file.symlink_metadata()?.is_file(),
            "expected regular release executable"
        );
        Ok(bin)
    }

    pub(crate) fn distribute(root: &Path, destination: Option<&Path>) -> Result<()> {
        let head = checkout(root, destination.is_some())?;
        let out = destination.map(|dir| root.join(dir));
        let stage = if let Some(dir) = &out {
            ensure!(!dir.try_exists()?, "choose a new output directory");
            let parent = dir.parent().context("missing output parent")?;
            let staging = if parent.starts_with(root) {
                root.join("target")
            } else {
                parent.to_owned()
            };
            fs::create_dir_all(&staging)?;
            tempfile::tempdir_in(staging)?
        } else {
            tempfile::tempdir()?
        };
        let output = stage.path().join("dist");
        let scratch = tempfile::tempdir()?;
        let target = scratch.path().join("artifacts");
        let bin = compile(root, &target)?;
        let core = format!("mcbtodo{EXE_SUFFIX}");
        let core_hash = digest(&bin.join(&core))?;
        #[cfg(target_os = "linux")]
        {
            crate::package::exercise(root, &bin, &output, true)?;
            crate::client_dist::build(root, &bin, &output, &head)?;
        }
        #[cfg(any(windows, target_os = "macos"))]
        crate::portable_dist::build(root, &bin, &output)?;
        ensure!(
            digest(&bin.join(&core))? == core_hash,
            "changed release binary {core}"
        );
        ensure!(
            checkout(root, out.is_some())? == head,
            "source changed during build"
        );
        let Some(out) = out else {
            println!("Verified {head} on {OS}-{ARCH}. Rehearsal files discarded.");
            return Ok(());
        };
        let mut assets = BTreeMap::new();
        for entry in fs::read_dir(&output)? {
            let file = entry?.path();
            let name = file
                .file_name()
                .unwrap()
                .to_str()
                .context("non-UTF8 asset")?;
            if !name.ends_with(".sha256") {
                let hash = digest(&file)?;
                ensure!(
                    fs::read_to_string(output.join(format!("{name}.sha256")))?
                        == format!("{hash}  {name}\n"),
                    "checksum mismatch for {name}"
                );
                assets.insert(name.to_owned(), hash);
            }
        }
        let record = json!({
            "repository": env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/"),
            "commit": head, "tag": format!("v{VERSION}"), "platform": format!("{OS}-{ARCH}"),
            "profile": "release", "core_features": CORE_FEATURES,
            "versions": {"mcbtodo": VERSION, "mcbtodo-client": mcbtodo_client::SDK_VERSION},
            "workspace_contract":mcbtodo_client::WORKSPACE_CONTRACT,"workspace_ipc": mcbtodo_client::WORKSPACE_IPC,
            "binary_sha256": {(core): core_hash}, "asset_sha256": assets
        });
        #[cfg(target_os = "linux")]
        let record = {
            let mut record = record;
            record["worker_ipc"] = json!(mcbtodo_protocol::worker::WORKER_PROTOCOL_VERSION);
            record
        };
        let name = format!("provenance-{OS}-{ARCH}.json");
        let path = output.join(&name);
        fs::write(&path, serde_json::to_vec_pretty(&record)?)?;
        fs::write(
            output.join(format!("{name}.sha256")),
            format!("{}  {name}\n", digest(&path)?),
        )?;
        fs::create_dir_all(out.parent().context("missing output parent")?)?;
        ensure!(!out.try_exists()?, "output directory appeared during build");
        fs::rename(output, out)?;
        Ok(())
    }

    #[test]
    fn remapped_paths_cannot_add_compiler_flags() -> Result<()> {
        let args = remap(Path::new("release folder"), Path::new("output"))?;
        assert!(
            args.split('\x1f')
                .any(|arg| arg == "--remap-path-prefix=release folder=/build/mcbtodo")
        );
        assert!(remap(Path::new("folder\x1f--cfg"), Path::new("output")).is_err());
        Ok(())
    }

    #[test]
    fn reject_debug_reused_minimal_and_fault_injected_builds() {
        let valid = json!({"reason":"compiler-artifact","target":{"name":"mcbtodo"},
            "profile":{"debug_assertions":false,"test":false,"opt_level":"3"},
            "executable":"mcbtodo","features":["default","meros-graph"],"fresh":false});
        assert!(validate(&valid).is_ok());
        for (key, value) in [
            (
                "profile",
                json!({"debug_assertions":true,"test":false,"opt_level":"3"}),
            ),
            ("features", json!([])),
            ("fresh", json!(true)),
        ] {
            let mut msg = valid.clone();
            msg[key] = value;
            assert!(validate(&msg).is_err());
        }
        let mut dependency = valid;
        dependency["target"]["name"] = json!("mcbtodo_application");
        dependency["features"] = json!(["effect-crash-test"]);
        dependency["executable"] = Value::Null;
        assert!(validate(&dependency).is_err());
    }
}
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) use native::distribute;

#[test]
fn verify_the_actual_contract_and_artifact_identity_separately() -> Result<()> {
    for version in ["0.8.0", "2.4.7"] {
        let mut info = json!({"program":"mcbtodo", "version":version, "workspace_contract":mcbtodo_client::WORKSPACE_CONTRACT, "workspace_ipc":mcbtodo_client::WORKSPACE_IPC});
        validate_contract(&info, version)?;
        assert!(validate_contract(&info, "1.0.0").is_err());
        let mut preview = info.clone();
        preview["workspace_contract"] = json!("segments-v2.plan-set-v1");
        assert!(validate_contract(&preview, version).is_err());
        preview
            .as_object_mut()
            .unwrap()
            .remove("workspace_contract");
        assert!(validate_contract(&preview, version).is_err());
        info["workspace_ipc"] = json!(mcbtodo_client::WORKSPACE_IPC + 1);
        assert!(validate_contract(&info, version).is_err());
        info.as_object_mut().unwrap().remove("workspace_ipc");
        assert!(validate_contract(&info, version).is_err());
    }
    Ok(())
}

#[test]
fn require_clean_cargo_source_at_expected_commit_and_path() {
    let path = Path::new("apps/mcbtodo");
    let mut info = json!({"git":{"sha1":"abc"},"path_in_vcs":"apps/mcbtodo"});
    let check = |info: &Value| check_vcs(info.to_string().as_bytes(), "abc", path);
    assert!(check(&info).is_ok());
    info["git"]["dirty"] = json!(true);
    assert!(check(&info).is_err());
    info["git"] = json!({"sha1":"stale"});
    assert!(check(&info).is_err());
    info["git"]["sha1"] = json!("abc");
    info["path_in_vcs"] = json!("crates/client");
    assert!(check(&info).is_err());
}

#[test]
fn releases_require_exact_tags_and_clean_tracked_and_untracked_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    let git = |args: &[&str]| -> Result<()> {
        let result = Command::new("git")
            .current_dir(repo)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()?;
        ensure!(result.status.success(), "git {args:?} failed");
        Ok(())
    };
    git(&["init"])?;
    git(&["commit", "--allow-empty", "-m", "base"])?;
    assert!(checkout(repo, false).is_ok());
    assert!(checkout(repo, true).is_err());
    git(&["tag", &format!("v{VERSION}")])?;
    let original = checkout(repo, true)?;
    std::fs::write(repo.join("input"), "edited")?;
    assert!(checkout(repo, true).is_err());
    git(&["add", "input"])?;
    assert!(checkout(repo, true).is_err());
    git(&["commit", "-m", "new"])?;
    assert!(checkout(repo, true).is_err());
    assert_ne!(original, checkout(repo, false)?);
    std::fs::write(repo.join("input"), "unstaged")?;
    assert!(checkout(repo, false).is_err());
    Ok(())
}
