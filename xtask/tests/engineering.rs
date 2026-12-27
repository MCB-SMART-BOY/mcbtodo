//! Keep engineering drivers in Rust. Product language samples are named explicitly.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    process::{Command, Output},
};

const PRODUCT_INPUTS: &[&str] = &[
    "examples/workflow/scripts/check.nu",
    "tests/fixtures/workflow-case4/scripts/experiment.nu",
    "tests/fixtures/workflow-case4/scripts/read.nu",
    "tests/fixtures/workflow-case4/scripts/validate.nu",
    "tests/fixtures/workflow-node-acceptance/measure.sh",
];

fn is_driver(root: &Path, relative: &str) -> io::Result<bool> {
    if PRODUCT_INPUTS.contains(&relative) || relative == "distro/aur/PKGBUILD" {
        return Ok(false);
    }
    let path = root.join(relative);
    let metadata = match path.symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false), // unstaged removal
        value => value?,
    };
    if metadata.is_dir() {
        return Ok(false);
    }
    // Build platform callbacks from Rust in the current checkout. Historical
    // Android tags and locally ignored build outputs are outside this inventory.
    if matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("gradlew" | "gradle.properties")
    ) {
        return Ok(true);
    }
    if let Some(ext) = path.extension().and_then(|part| part.to_str()) {
        return Ok(matches!(
            ext.to_ascii_lowercase().as_str(),
            "py" | "pyw"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "ts"
                | "mts"
                | "cts"
                | "tsx"
                | "sh"
                | "bash"
                | "zsh"
                | "nu"
                | "fish"
                | "ps1"
                | "cmd"
                | "bat"
                | "rb"
                | "pl"
                | "lua"
                | "java"
                | "gradle"
                | "kts"
                | "kt"
                | "smali"
                | "class"
                | "dex"
                | "jar"
                | "aar"
                | "aab"
                | "apk"
        ));
    }
    // A suffixless interpreter script should not bypass the extension check.
    if metadata.is_file() && metadata.len() >= 2 {
        let mut prefix = [0; 2];
        fs::File::open(path)?.read_exact(&mut prefix)?;
        return Ok(prefix == *b"#!");
    }
    Ok(false)
}

#[test]
fn repository_drivers_use_rust() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    if !root.join(".git").try_exists()? {
        eprintln!(
            "source archive without .git: repository file inventory requires a full checkout"
        );
        return Ok(());
    }
    let inventory = Command::new("git")
        .current_dir(root)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .output()
        .context("use Git to check both tracked and new engineering drivers")?;
    ensure!(
        inventory.status.success(),
        "git ls-files: {}",
        String::from_utf8_lossy(&inventory.stderr)
    );
    let mut forbidden = vec![];
    for path in std::str::from_utf8(&inventory.stdout)?.split_terminator('\0') {
        if is_driver(root, path).with_context(|| format!("checking {path}"))? {
            forbidden.push(path);
        }
    }
    ensure!(
        forbidden.is_empty(),
        "use Rust and cargo xtask for engineering drivers and Android callbacks: {forbidden:?}"
    );
    Ok(())
}

#[test]
fn exceptions_do_not_allow_other_scripts_in_the_same_folder() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for path in PRODUCT_INPUTS {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, "fixture")?;
        assert!(!is_driver(root, path)?);
    }
    let extra = "examples/workflow/scripts/verify.nu";
    for path in [
        extra,
        "bench.MJS",
        "check.sh",
        "setup.py",
        "helper",
        "test.ts",
    ] {
        fs::write(root.join(path), "#!")?;
        assert!(is_driver(root, path)?);
        fs::remove_file(root.join(path))?;
        assert!(!is_driver(root, path)?);
    }
    Ok(())
}

#[test]
fn android_sources_exclude_jvm_builds_and_prebuilt_callbacks() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for path in [
        "MainActivity.java",
        "TestIme.JAVA",
        "settings.gradle",
        "gradlew",
        "gradle.properties",
        "build.gradle.kts",
        "classes.dex",
        "test.smali",
        "input.class",
        "wrapper.jar",
        "test.apk",
        "fixture.aar",
        "bundle.aab",
    ] {
        fs::write(root.join(path), [])?;
        assert!(is_driver(root, path)?, "{path}");
    }
    for path in ["AndroidManifest.xml", "lib.rs", "Cargo.lock", "strings.xml"] {
        fs::write(root.join(path), [])?;
        assert!(!is_driver(root, path)?, "{path}");
    }
    Ok(())
}

fn dispatch(args: &[&str]) -> Result<Output> {
    // An empty directory, no Cargo in PATH, no workspace metadata.
    let temp = tempfile::tempdir()?;
    let result = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(temp.path())
        .env_clear()
        .env("HOME", temp.path())
        .env("PATH", temp.path())
        .env("CARGO", temp.path().join("no-cargo"))
        .args(args)
        .output()?;
    assert_eq!(fs::read_dir(temp.path())?.count(), 0);
    Ok(result)
}

#[test]
fn discovery_and_unknown_names_are_handled_before_build_or_workspace_access() -> Result<()> {
    for (args, expected) in [
        (
            &["list"][..],
            &["quick", "verify", "ci", "smoke", "crate-check"][..],
        ),
        (&["smoke", "--list"], &["workspace", "daily", "mcp"]),
        #[cfg(target_os = "linux")]
        (
            &["bench", "--list"],
            &[
                "work-query",
                "runtime",
                "done-batch",
                "workspace",
                "workspace-commit",
                "workspace-recovery",
                "workspace-stages",
                "dependencies",
                "publication",
                "commit-models",
                "authority",
                "authority-recovery",
                "plan-recovery",
                "live-graph",
            ],
        ),
    ] {
        let output = dispatch(args)?;
        ensure!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout)?;
        for case in expected {
            ensure!(
                text.split_whitespace().any(|word| word == *case),
                "{args:?} missing {case}"
            );
        }
        let invalid = if args.len() == 1 {
            vec!["mistyped"]
        } else {
            vec![args[0], "mistyped"]
        };
        let result = dispatch(&invalid)?;
        assert_eq!(result.status.code(), Some(2), "{invalid:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("mistyped"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn replay_requires_an_explicit_baseline_before_building() -> Result<()> {
    let help = dispatch(&["replay", "--help"])?;
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout)?;
    assert!(help.contains("--baseline") && help.contains("--candidate"));
    for args in [&["replay"][..], &["replay", "--candidate", "candidate"]] {
        let out = dispatch(args)?;
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("--baseline"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_query_sizes_do_not_attempt_a_build() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for case in [
        "work-query",
        "workspace",
        "workspace-commit",
        "workspace-recovery",
    ] {
        let mut options = vec!["--samples"];
        if matches!(case, "work-query" | "workspace") {
            options.push("--units");
        }
        for option in options {
            let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
                .current_dir(root)
                .env("CARGO", root.join("no-cargo"))
                .args(["bench", case])
                .args([option, "0"])
                .output()?;
            assert!(!output.status.success());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("at least one sample"), "{stderr}");
            assert!(!stderr.contains("no-cargo"));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_xtask_rejects_private_supervisor_roles() -> Result<()> {
    let home = tempfile::tempdir()?;
    for role in ["--fixture-daemon", "--internal-worker"] {
        let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg(role)
            .env_clear()
            .env("HOME", home.path())
            .env("MCBTODO_PARENT_PID", std::process::id().to_string())
            .output()?;
        ensure!(
            !out.status.success() && home.path().read_dir()?.next().is_none(),
            "ordinary xtask entered {role}"
        );
    }
    Ok(())
}
#[test]
fn crate_checks_never_accept_uploads_or_verification_bypasses() -> Result<()> {
    let help = dispatch(&["crate-check", "--help"])?;
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)?.contains("--publish-dry-run"));
    for flag in ["--publish", "--allow-dirty", "--no-verify", "--bin-dir"] {
        assert_eq!(dispatch(&["crate-check", flag])?.status.code(), Some(2));
    }
    Ok(())
}

#[test]
fn release_commands_never_accept_explicit_binaries() -> Result<()> {
    for name in [
        "package",
        "client-dist",
        "linux-dist",
        "core-packages",
        "suite-dist",
        "release-check",
        "portable-dist",
    ] {
        let result = dispatch(&[name, "--bin-dir", "effect-crash/debug", "--out-dir", "dist"])?;
        assert_eq!(result.status.code(), Some(2), "{name}");
    }
    Ok(())
}
