//! Exercise the actual previous macOS or Windows writer when CI requests it.
//! Normal local builds and offline package checks never fetch executables.
use super::history::Options;
use crate::{
    engineering::{cargo, digest, run},
    portable_dist::tar,
};
use anyhow::{Result, bail, ensure};
use std::{
    env::{
        self,
        consts::{ARCH, EXE_SUFFIX, OS},
    },
    path::Path,
    process::Command,
};

const RELEASE: &str = "v0.10.1";

fn checksum() -> Result<&'static str> {
    Ok(match (OS, ARCH) {
        ("macos", "aarch64") => "d5a378de4f78789caf70e5dcede83dc51c37a41f4ea7b68e2a228f27286979f8",
        ("macos", "x86_64") => "f0939e38abfbeafd5cd7dc2e345b3ed7f8cd7fbd9cf2e9f3f5048f7277dbec95",
        ("windows", "aarch64") => {
            "658549aba8d8d78e0f4e91a16b1e514dac9e190a7954e8139fa3a9fb3737b159"
        }
        ("windows", "x86_64") => "f68ca7d78f701d83052a0f8b4acdcc99584beccbf24c0f5b2df66e7df1b84c05",
        _ => bail!("no trusted archive for {OS}-{ARCH}"),
    })
}

pub(crate) fn if_requested(root: &Path, bin: &Path) -> Result<()> {
    let Some(release) = env::var_os("MCBTODO_PREVIOUS_CORE") else {
        return Ok(());
    };
    ensure!(
        release == RELEASE,
        "expected MCBTODO_PREVIOUS_CORE={RELEASE}"
    );
    let expected = checksum()?;
    let stem = format!("mcbtodo-cli-{OS}-{ARCH}");
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    let name = format!("{stem}.{extension}");
    let dir = tempfile::tempdir()?;
    let archive = dir.path().join(&name);
    let url =
        format!("https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/{RELEASE}/{name}");
    run(Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--retry",
            "3",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(&archive)
        .arg(url))?;
    ensure!(digest(&archive)? == expected, "{name} checksum mismatch");
    let executable = format!("mcbtodo{EXE_SUFFIX}");
    run(tar()?
        .current_dir(dir.path())
        .args(["-xf", &name, &format!("{stem}/{executable}")]))?;
    let old = dir.path().join(stem).join(&executable);
    ensure!(
        old.symlink_metadata()?.is_file(),
        "expected a regular executable"
    );
    Options {
        baseline: vec![old.clone()],
        candidate: bin.join(executable),
        segments: false,
    }
    .run(root)?;
    // Keep the verified archive alive while the SDK prepares and inspects a
    // second copy, using the same installed candidate as the CLI rehearsal.
    run(cargo(root)
        .args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-client",
            "--all-features",
            "--lib",
            "desk::workspace::migration::tests",
            "--",
            "--include-ignored",
        ])
        .env("MCB_TEST_OLD_CORE", old)
        .env("MCB_RUNTIME_DIR", bin.canonicalize()?)
        .env_remove("MCB_VAULT")
        .env_remove("MCB_SESSION"))
}
