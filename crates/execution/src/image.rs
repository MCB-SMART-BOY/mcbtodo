use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

/// A running service may outlive a package upgrade. Never start an attempt
/// using a different image at the old path, even if its name is unchanged.
pub fn verified_current_exe() -> Result<PathBuf> {
    let path = std::env::current_exe().context("locating the running mcbtodo executable")?;
    verify_image(&path, Path::new("/proc/self/exe"))
        .context("cannot verify the running mcbtodo executable. Restart the service")?;
    Ok(path)
}

fn verify_image(path: &Path, image: &Path) -> Result<()> {
    let running = fs::metadata(image)?;
    let installed = fs::symlink_metadata(path)?;
    ensure!(
        installed.is_file() && installed.dev() == running.dev() && installed.ino() == running.ino(),
        "executable was replaced"
    );
    Ok(())
}

#[test]
fn replacement_at_the_same_path_is_not_the_running_image() -> Result<()> {
    verified_current_exe()?;
    let dir = tempfile::tempdir()?;
    let image = dir.path().join("running");
    let path = dir.path().join("mcbtodo");
    fs::write(&image, b"old")?;
    fs::hard_link(&image, &path)?;
    verify_image(&path, &image)?;
    let replacement = dir.path().join("replacement");
    fs::write(&replacement, b"new")?;
    fs::rename(replacement, &path)?;
    assert!(verify_image(&path, &image).is_err());
    fs::remove_file(&path)?;
    assert!(verify_image(&path, &image).is_err());
    Ok(())
}
