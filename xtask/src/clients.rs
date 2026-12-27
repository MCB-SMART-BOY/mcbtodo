//! Check standalone clients without unifying features with the main workspace.
use crate::engineering::{cargo, run};
use anyhow::{Result, ensure};
use std::path::Path;

const PLATFORM_DEX: &str = "mcbtodo-android-platform-dex";

pub(crate) fn check(root: &Path) -> Result<()> {
    let native = root.join("apps/android/native");
    let keyboard = root.join("xtask/src/android_device/ime-fixture");
    // Each standalone workspace owns its lock. A --no-deps probe can
    // succeed with a missing transitive checkout.
    for dir in [
        root,
        native.as_path(),
        keyboard.as_path(),
        &root.join("examples/sdk-daily"),
        &root.join("apps/android-owner"),
    ] {
        run(cargo(dir)
            .args([
                "metadata",
                "--locked",
                "--all-features",
                "--format-version",
                "1",
            ])
            .stdout(std::process::Stdio::null()))?;
    }
    // Keep test-only platform entry points out of the application build.
    for target in [
        None,
        Some("aarch64-linux-android"),
        Some("x86_64-linux-android"),
    ] {
        check_ime_feature(&native, target, false)?;
        check_ime_feature(&keyboard, target, true)?;
    }
    // The native workspace also runs the generator's all-features tests.
    run(cargo(&native).args(["xtask", "verify"]))?;
    for dir in [
        root.join("examples/sdk-daily"),
        root.join("apps/android-owner"),
        keyboard,
    ] {
        run(cargo(&dir).args(["fmt", "--all", "--", "--check"]))?;
        run(cargo(&dir).args([
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ]))?;
        run(cargo(&dir).args(["test", "--locked", "--workspace"]))?;
    }
    Ok(())
}

// Inspect resolved normal and build dependencies, including transitive feature
// activation. An unused feature declaration in a manifest alone is harmless.
fn check_ime_feature(dir: &Path, target: Option<&str>, expected: bool) -> Result<()> {
    let mut cmd = cargo(dir);
    cmd.args([
        "tree",
        "--workspace",
        "--locked",
        "--edges",
        "normal,build",
        "--invert",
        PLATFORM_DEX,
        "--depth",
        "0",
        "--prefix",
        "none",
        "--format",
        "{f}",
    ]);
    if let Some(target) = target {
        cmd.args(["--target", target]);
    }
    let tree = cmd.output()?;
    let target = target.unwrap_or("host");
    ensure!(
        tree.status.success(),
        "cannot resolve platform callbacks for {target} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&tree.stderr)
    );
    let features = std::str::from_utf8(&tree.stdout)?;
    ensure!(
        features.lines().count() == 1
            && features.trim().split(',').any(|name| name == "ime-fixture") == expected,
        "expected ime-fixture={expected} for {target} in {}, found {features:?}",
        dir.display()
    );
    Ok(())
}
