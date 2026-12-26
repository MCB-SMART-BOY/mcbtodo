//! Check standalone clients without unifying features with the main workspace.
use crate::engineering::{cargo, run};
use anyhow::Result;
use std::path::Path;

pub(crate) fn check(root: &Path) -> Result<()> {
    for workspace in [
        "examples/sdk-daily",
        "apps/android/native",
        "apps/android-owner",
    ] {
        let dir = root.join(workspace);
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
