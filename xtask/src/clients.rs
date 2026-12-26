//! Check standalone clients without unifying features with the main workspace.
use crate::engineering::{cargo, run};
use anyhow::Result;
use std::path::Path;

pub(crate) fn check(root: &Path) -> Result<()> {
    // Native verification also exercises migration without the legacy JNI.
    run(cargo(&root.join("apps/android/native")).args(["xtask", "verify"]))?;
    for workspace in ["examples/sdk-daily", "apps/android-owner"] {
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
