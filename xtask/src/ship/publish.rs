//! Full release, in dependency order. Remotely visible versions, build records
//! and digests are the restart points for a fresh runner.
mod desktop;
mod mirror;
mod repair;
use super::{
    CORE, DESKTOP, Pair, Product, actions, android, assets, aur, checks, io::*, registry, windows,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{fs, path::Path};

pub(super) fn identity(dir: &Path) -> Result<()> {
    // Only disposable clones use this identity.
    git(
        dir,
        &["config", "--local", "user.name", "github-actions[bot]"],
    )?;
    git(
        dir,
        &[
            "config",
            "--local",
            "user.email",
            "41898282+github-actions[bot]@users.noreply.github.com",
        ],
    )?;
    Ok(())
}

fn preflight(pair: &Pair) -> Result<()> {
    ensure!(
        pair.core.version == env!("CARGO_PKG_VERSION"),
        "use the xtask built from the reviewed core version"
    );
    for p in [&pair.core, &pair.desktop] {
        p.require_clean()?;
        if let Some(r) = assets::by_tag(p, &p.tag())? {
            ensure!(
                r["prerelease"] == false
                    && r["name"] == format!("{} {}", p.repo.split_once('/').unwrap().1, p.tag())
                    && assets::owned(p, pair, &r)?,
                "existing release is not owned by ship"
            );
        }
        for name in [p.tag(), pair.android_tag()] {
            let tag = actions::owned_tag(p, &name)?;
            ensure!(
                tag.as_ref().is_none_or(|h| h == &p.sha),
                "{} {name} is already published at another revision",
                p.repo
            );
        }
    }
    let missing: Vec<_> = SECRETS
        .iter()
        .filter(|name| secret(name).is_err())
        .collect();
    ensure!(
        missing.is_empty(),
        "missing release credentials: {missing:?}. No upload attempted"
    );
    for p in [&pair.core, &pair.desktop] {
        let r = get(&format!("repos/{}", p.repo))?;
        ensure!(
            r["permissions"]["push"] == true && r["default_branch"] == "main",
            "missing push access to {}",
            p.repo
        );
    }
    actions::main_at(&pair.core, pair.core.main_revision())?;
    if pair.core.coordinator.is_some() {
        actions::pushed(pair, &pair.core.main_product(), "ci.yml", "main", 4)?;
    }
    aur::preflight(pair)?;
    android::preflight(pair)?;
    registry::preflight(pair)?;
    actions::pushed(pair, &pair.core, "ci.yml", "main", 4)?;
    Ok(())
}

fn prepare(pair: &Pair, p: &Product, run: u64) -> Result<()> {
    let mut names = checks::base_files(p, &pair.sdk);
    if p.repo == CORE {
        for name in [
            "mcbtodo-source",
            "mcbtodo-linux-aarch64",
            "mcbtodo-linux-x86_64",
            "mcbtodo-aarch64-pc-windows-msvc",
            "mcbtodo-x86_64-pc-windows-msvc",
        ] {
            actions::artifact(p, run, name, &p.dist)?;
        }
        names.remove("SHA256SUMS");
        ensure!(
            checks::names(&p.dist)? == names,
            "unexpected core artifacts"
        );
        checks::save(&p.dist, "SHA256SUMS", &names)?;
        let archive = format!("mcbtodo-{}-source.tar.gz", p.version);
        let generated = pair.tmp.path().join("source");
        super::io::run(
            child(std::env::current_exe()?.to_str().context("xtask path")?)
                .current_dir(&p.root)
                .args(["source-archive", "--out-dir"])
                .arg(&generated),
        )?;
        ensure!(
            digest(&generated.join(&archive))? == digest(&p.dist.join(&archive))?,
            "source differs from tagged commit"
        );
    } else {
        actions::artifact(p, run, "desktop-distribution", &p.dist)?;
        ensure!(
            checks::names(&p.dist)? == names,
            "unexpected Desktop artifacts"
        );
    }
    checks::native(pair, p)?;
    pair.record(
        "build verified",
        json!({"repo":p.repo,"run":run,"checksums":digest(&p.dist.join("SHA256SUMS"))?}),
    )
}

fn publish(pair: &Pair, p: &Product, prior: checks::Table) -> Result<checks::Table> {
    let tag = p.tag();
    actions::tag(pair, p, &tag)?;
    let run = if p.repo == CORE {
        actions::pushed(pair, p, "android.yml", &tag, 1)?;
        actions::pushed(pair, p, "release-preparation.yml", &tag, 8)?
    } else {
        actions::pushed(pair, p, "ci.yml", &tag, 5)?
    };
    let existing = assets::by_tag(p, &tag)?;
    if let Some(ref r) = existing {
        ensure!(
            assets::owned(p, pair, r)?,
            "release not owned by this operation"
        );
    }
    if existing.as_ref().is_some_and(|r| r["draft"] == false) {
        assets::public(pair, p)?;
        checks::native(pair, p)?;
    } else {
        prepare(pair, p, run)?;
    }
    let packages = registry::check(pair, Some(p.repo), prior)?;
    actions::main_at(p, p.main_revision())?;
    assets::release(pair, p)?;
    Ok(packages)
}

pub(super) fn start(
    pair: &mut Pair,
    approved: &str,
    coordinator: Option<&str>,
) -> Result<Option<String>> {
    let (core, desktop) = approved
        .split_once(':')
        .context("use --confirm CORE_SHA:DESKTOP_SHA")?;
    ensure!(
        checked_hex(core, 40) && checked_hex(desktop, 40),
        "both reviewed commit IDs are required"
    );
    if let Some(head) = coordinator {
        repair::bind(&mut pair.core, core, head)?;
        pair.record("coordinator", json!({"source":core,"main":head}))?;
    }
    ensure!(
        pair.core.sha == core,
        "core differs from the approved source"
    );
    identity(&pair.core.root)?;
    identity(&pair.desktop.root)?;
    let generated = desktop::base(&mut pair.desktop, desktop)?;
    if let Some(sha) = mirror::already_pushed(pair)? {
        // All distribution steps must already be public. Do not resume writes
        // on a later head. The independent audit and tree comparison follow.
        return Ok(Some(sha));
    }
    preflight(pair)?;
    let packages = publish(pair, &pair.core, checks::Table::new())?;
    desktop::pin(pair, desktop, generated.as_deref())?;
    checks::fixture(pair)?;
    actions::pushed(pair, &pair.desktop, "ci.yml", "main", 5)?;
    let packages = publish(pair, &pair.desktop, packages)?;
    // Free Cargo verification trees before staging the dual-ABI build.
    let staging = pair.tmp.path().join("crate-build");
    if staging.is_dir() {
        fs::remove_dir_all(staging)?;
    }
    windows::ship(pair)?;
    android::ship(pair, &packages)?;
    aur::check(pair, true)?;
    Ok(None)
}

pub(super) fn finish(pair: &Pair, previous: Option<&str>) -> Result<()> {
    if previous.is_none() {
        super::catalog::finish(pair)?;
    }
    mirror::sync(pair, previous)
}
