//! Build the three original, locked Rust bridges in private source trees.
use super::{artifact, cargo};
use anyhow::{Result, ensure};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

// Trust the release commits even if the local tag is accidentally replaced.
const RELEASES: [(&str, &str); 3] = [
    ("0.1.0", "fbfe5facd1cfa1ed2cdce5617edf6f55696a07cc"),
    ("0.2.0", "02dbff9fe2ea007c6a8cf5fff6768faff359c18e"),
    ("0.2.1", "3810d1593f625609002b3852d69183524fae28d7"),
];

// A successful exit with zero selected tests is not a successful drill.
fn run_drill(cmd: &mut Command, expected: &[&str]) -> Result<()> {
    let output = cmd
        .args(["--show-output", "--format=pretty", "--color=never"])
        .output()?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8(output.stdout)?;
    print!("{report}");
    ensure!(
        output.status.success(),
        "{cmd:?} returned {}",
        output.status
    );
    for test in expected {
        ensure!(
            report
                .lines()
                .any(|line| line.trim() == format!("test {test} ... ok")),
            "required test did not pass: {test}"
        );
    }
    Ok(())
}

fn source(version: &str, expected: &str, root: &Path) -> Result<()> {
    let tag = format!("refs/tags/android-v{version}^{{commit}}");
    let id = Command::new("git")
        .arg("--no-replace-objects")
        .args(["rev-parse", "--verify", &tag])
        .output()?;
    ensure!(
        id.status.success() && std::str::from_utf8(&id.stdout)?.trim() == expected,
        "missing or unexpected android-v{version} release tag; expected {expected}"
    );
    let output = Command::new("git")
        .arg("--no-replace-objects")
        .args(["-C", "../../..", "archive", "--format=tar", expected])
        .output()?;
    ensure!(
        output.status.success(),
        "could not extract android-v{version}"
    );
    tar::Archive::new(output.stdout.as_slice()).unpack(root)?;
    Ok(())
}

pub fn check(samples: Option<&Path>) -> Result<()> {
    if let Some(path) = samples {
        ensure!(
            matches!(fs::symlink_metadata(path),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
            "choose a new directory for synthetic samples"
        );
    }
    let scratch = tempdir()?;
    let dir = scratch.path();
    for (version, commit) in RELEASES {
        let root = dir.join(version);
        source(version, commit, &root)?;
        let native = root.join("apps/android/native");
        fs::create_dir_all(native.join("examples"))?;
        fs::copy(
            "tests/fixtures/legacy_021.rs",
            native.join("examples/fixture.rs"),
        )?;
        let exe = artifact(
            cargo()
                .args(["build", "--locked", "--manifest-path"])
                .arg(native.join("Cargo.toml"))
                .args(["--example", "fixture"]),
            "fixture",
            "example",
            None,
        )?;
        // Reusing a target directory must not make all versions run the last binary.
        fs::copy(exe, dir.join(format!("fixture-{version}")))?;
        println!("Verified and built android-v{version} ({commit})");
    }
    let mut tests = cargo();
    tests
        .args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-mobile",
            "--test",
            "handoff",
            "--test",
            "transfer",
        ])
        .env("MCB_ANDROID_FIXTURES", dir)
        .env("MCB_ANDROID_021_FIXTURE", dir.join("fixture-0.2.1"))
        .args(["--", "--ignored", "--skip", "no_space"]);
    let mut expected = vec![
        "all_released_bridges_preserve_both_lost_reply_and_missing_receipt",
        "mobile_021_upgrades_a_copy_and_keeps_decisions",
        "changed_legacy_workspace_requires_a_new_preview",
    ];
    if let Some(output) = samples {
        expected.push("create_device_samples");
        tests.env("MCB_ANDROID_DEVICE_SAMPLES", std::path::absolute(output)?);
    } else {
        tests.args(["--skip", "create_device_samples"]);
    }
    run_drill(&mut tests, &expected)?;
    if let Some(output) = samples {
        for (version, _) in RELEASES {
            for case in ["matched", "missing"] {
                let sample = output.join(format!("{version}-{case}"));
                ensure!(
                    sample.join("files/workspace").is_dir()
                        && sample.join("shared_prefs/decisions.xml").metadata()?.len() > 0,
                    "missing {version} {case} sample"
                );
            }
        }
    }
    let mut headless = cargo();
    headless
        .args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-mobile",
            "--no-default-features",
            "--test",
            "handoff",
            "--",
            "--ignored",
            "--exact",
            expected[0],
        ])
        .env("MCB_ANDROID_FIXTURES", dir);
    run_drill(&mut headless, &expected[..1])
}

pub fn low_space() -> Result<()> {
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
    let name = "no_space_during_review_leaves_the_original_retryable";
    run_drill(
        Command::new("bwrap")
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
                name,
            ]),
        &[name],
    )
}
