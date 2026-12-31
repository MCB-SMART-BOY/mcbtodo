use super::*;
use crate::ship::{CORE, publish::identity};
use std::{os::unix::fs::PermissionsExt, process::Stdio};

fn product(root: &Path) -> Result<Product> {
    git(root, &["init", "-q"])?;
    identity(root)?;
    fs::create_dir_all(root.join(".github/workflows"))?;
    fs::write(root.join(".github/workflows/ship.yml"), "original\n")?;
    git(root, &["add", ".github/workflows/ship.yml"])?;
    git(root, &["commit", "-qm", "approved"])?;
    Ok(Product {
        root: root.into(),
        dist: root.join("dist"),
        version: "1.2.3".into(),
        coordinator: None,
        sha: git(root, &["rev-parse", "HEAD"])?,
        repo: CORE,
    })
}

fn send(p: &Product, remote: &Path, names: &[String; 2]) -> Result<()> {
    let mut cmd = child("git");
    cmd.current_dir(&p.root)
        .args(["push", "--no-follow-tags", "--porcelain"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    push_pair(&mut cmd, remote.to_str().unwrap(), names)
}

fn read(remote: &Path, name: &str) -> Result<Option<Tag>> {
    if git(remote, &["tag", "--list", name])?.is_empty() {
        return Ok(None);
    }
    let object = git(remote, &["rev-parse", name])?;
    assert_eq!(git(remote, &["cat-file", "-t", &object])?, "tag");
    assert_eq!(
        git(remote, &["tag", "-l", "--format=%(subject)", name])?,
        format!("mcbtodo ship {name}")
    );
    Ok(Some(Tag {
        object,
        commit: git(remote, &["rev-parse", &format!("{name}^{{commit}}")])?,
    }))
}

#[test]
fn rejecting_either_tag_in_the_update_hook_aborts_the_whole_push() -> Result<()> {
    let src = tempfile::tempdir()?;
    let p = product(src.path())?;
    let names = [p.tag(), "android-v2.0.0".into()];
    prepare(&p, &names, true)?;
    for name in &names {
        let dir = tempfile::tempdir()?;
        let remote = dir.path();
        git(remote, &["init", "--bare", "-q"])?;
        let hooks = remote.join("hooks");
        fs::create_dir_all(&hooks)?;
        git(
            remote,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        )?;
        let hook = hooks.join("update");
        fs::write(
            &hook,
            format!("#!/bin/sh\n[ \"$1\" != refs/tags/{name} ]\n"),
        )?;
        fs::set_permissions(hook, fs::Permissions::from_mode(0o700))?;
        assert!(send(&p, remote, &names).is_err());
        assert!(git(remote, &["tag", "--list"])?.is_empty());
    }
    Ok(())
}

#[test]
fn a_hidden_ref_cannot_turn_a_partial_server_result_into_success() -> Result<()> {
    let src = tempfile::tempdir()?;
    let dst = tempfile::tempdir()?;
    let p = product(src.path())?;
    let remote = dst.path();
    let names = [p.tag(), "android-v2.0.0".into()];
    prepare(&p, &names, true)?;
    git(remote, &["init", "--bare", "-q"])?;
    git(
        remote,
        &["config", "receive.hideRefs", "refs/tags/android-v2.0.0"],
    )?;
    assert!(send(&p, remote, &names).is_err());
    let observed = [read(remote, &names[0])?, read(remote, &names[1])?];
    // Some receive-pack versions filter a hidden ref before the transaction.
    // Neither an empty nor a partial result is sufficient evidence.
    assert!(verify(&p, &names, &observed).is_err());
    if observed[0].is_some() {
        assert!(can_create(&p, &observed).is_err());
    }
    Ok(())
}

#[test]
fn a_repaired_workflow_reuses_both_original_objects_without_retagging() -> Result<()> {
    let src = tempfile::tempdir()?;
    let dst = tempfile::tempdir()?;
    let remote = dst.path();
    git(remote, &["init", "--bare", "-q"])?;
    let mut p = product(src.path())?;
    let names = [p.tag(), "android-v2.0.0".into()];
    assert!(can_create(&p, &[None, None])?);
    prepare(&p, &names, true)?;
    git(&p.root, &["tag", "-a", "unrelated", "-m", "irrelevant"])?;
    send(&p, remote, &names)?;
    assert_eq!(git(remote, &["tag", "--list"])?.lines().count(), 2);
    let mut pair = [read(remote, &names[0])?, read(remote, &names[1])?];
    verify(&p, &names, &pair)?;
    fs::write(p.root.join(".github/workflows/ship.yml"), "repair\n")?;
    git(&p.root, &["commit", "-qam", "repair coordinator"])?;
    p.coordinator = Some(git(&p.root, &["rev-parse", "HEAD"])?);
    git(&p.root, &["checkout", "--detach", "-q", &p.sha])?;
    assert!(!can_create(&p, &pair)?);
    assert!(can_create(&p, &[None, None]).is_err());
    prepare(&p, &names, false)?;
    verify(&p, &names, &pair)?;
    pair[1].as_mut().unwrap().object = "e".repeat(40);
    assert!(verify(&p, &names, &pair).is_err());
    pair[1].as_mut().unwrap().commit = p.coordinator.clone().unwrap();
    assert!(can_create(&p, &pair).is_err());
    pair[1] = None;
    assert!(can_create(&p, &pair).is_err());
    assert!(verify(&p, &names, &pair).is_err());
    Ok(())
}
