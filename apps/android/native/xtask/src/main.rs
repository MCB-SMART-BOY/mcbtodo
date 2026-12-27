//! Engineering tasks for the standalone Android workspace.
mod android;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const USAGE: &str = "Run from apps/android/native:
  cargo xtask verify
  cargo xtask low-space

Manual export-tool packaging only:
  cargo xtask apk SDK_ROOT OUTPUT_DIRECTORY
  cargo xtask check-apk BUILD_TOOLS APK";

fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} returned {status}");
    Ok(())
}

/// Read Cargo's artifact stream, including when CARGO_TARGET_DIR, custom
/// profiles or a cross target change the output layout.
fn artifact(cmd: &mut Command, name: &str, kind: &str, library: Option<&str>) -> Result<PathBuf> {
    let out = cmd
        .arg("--message-format=json-render-diagnostics")
        .output()
        .with_context(|| format!("running {cmd:?}"))?;
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    ensure!(out.status.success(), "{cmd:?} returned {}", out.status);
    let mut found = None;
    for line in out.stdout.split(|c| *c == b'\n').filter(|l| !l.is_empty()) {
        let item: Value = serde_json::from_slice(line)?;
        if item["reason"] != "compiler-artifact"
            || item["target"]["name"] != name
            || !item["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == kind))
        {
            continue;
        }
        let path = if let Some(filename) = library {
            item["filenames"]
                .as_array()
                .context("missing Cargo filenames")?
                .iter()
                .filter_map(Value::as_str)
                .find(|p| Path::new(p).ends_with(filename))
        } else {
            item["executable"].as_str()
        };
        let path = PathBuf::from(path.context("missing built artifact")?);
        ensure!(
            path.is_file() && found.replace(path).is_none(),
            "ambiguous or missing {name} output"
        );
    }
    found.with_context(|| format!("missing {name} ({kind})"))
}

fn low_space() -> Result<()> {
    let test = artifact(
        cargo().args([
            "test",
            "--locked",
            "--no-run",
            "-p",
            "mcbtodo-mobile",
            "--test",
            "handoff",
        ]),
        "handoff",
        "test",
        None,
    )?;
    // On both ARM64 and x86_64 only the disposable 8 MiB tmpfs is writable.
    // The test itself verifies the mount size before attempting to fill it.
    const TEST: &str = "no_space_during_review_leaves_the_original_retryable";
    let output = Command::new("bwrap")
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--symlink",
            "usr/bin",
            "/bin",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--ro-bind",
        ])
        .arg(test)
        .args([
            "/test",
            "--size",
            "8388608",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--setenv",
            "HOME",
            "/tmp",
            "--chdir",
            "/tmp",
            "/test",
            "--ignored",
            "--exact",
            TEST,
            "--format=pretty",
            "--color=never",
        ])
        .output()
        .context("running the isolated low-space test with bubblewrap")?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8(output.stdout)?;
    print!("{report}");
    ensure!(
        output.status.success(),
        "low-space test returned {}",
        output.status
    );
    // The Rust test harness exits successfully even if --exact matches no tests.
    let passed = format!("test {TEST} ... ok");
    ensure!(
        report.lines().any(|line| line.trim() == passed),
        "required test did not pass: {TEST}"
    );
    Ok(())
}

fn verify() -> Result<()> {
    // Keep daily checks independent of the separately packaged export tool.
    const PACKAGES: &[&str] = &[
        "-p",
        "mcbtodo-mobile",
        "-p",
        "mcbtodo-android-platform-dex",
        "-p",
        "mcbtodo-mobile-xtask",
    ];
    run(cargo().arg("fmt").args(PACKAGES).arg("--check"))?;
    run(cargo()
        .args(["clippy", "--locked", "--all-targets"])
        .args(PACKAGES)
        .args(["--", "-D", "warnings"]))?;
    run(cargo().args(["test", "--locked"]).args(PACKAGES))?;
    run(cargo().args([
        "test",
        "--locked",
        "-p",
        "mcbtodo-android-platform-dex",
        "--all-features",
    ]))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let command = args.first().map_or(Some("--help"), |s| s.to_str());
    match (command, args.get(1..).unwrap_or_default()) {
        (Some("verify"), []) => verify(),
        (Some("low-space"), []) => low_space(),
        (Some("apk"), [sdk, out]) => android::package(Path::new(sdk), Path::new(out)),
        (Some("check-apk"), [tools, apk]) => android::check(Path::new(tools), Path::new(apk)),
        (Some("--help" | "-h"), []) => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}
