//! Read only the published manifest. SQLite and the full contract are owned
//! by the core. Matching this fingerprint alone never authorizes a write.
use super::{WORKSPACE_DIR, WORKSPACE_INIT};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};
use uuid::Uuid as Id;

/// Checked against the actual contract.json bytes by the storage crate.
pub const CURRENT_CONTRACT: &str =
    "bc1700b600470949fe9c8f0dd92514ffa4426d7fd9509994a0878e9e32cf84aa";
pub const CITATIONS_SOURCE: &str =
    "7098a20d2557a010530ac228695e7ec94562f0e6b343db797246cfea70bc8dba";
pub const PRIVATE_CITATIONS_SOURCE: &str =
    "6e35463547bf2df289b3043ff885c310c80388e7273bf33a32df6b94b9f246ed";
pub const LOCAL_RELATIONS_SOURCE: &str =
    "85e24a9e771f0e1c21cc7158097dd2372143e3e63a9946b367c2dc97c1104fdb";
pub const ROSTER_SOURCE: &str = "f952ce07274b80194605dff79101ee9510ad7ccaaa6d46f9cf288cd865bac881";
pub const SINGLE_SOURCE: &str = "e2111ff3b6a27db18bef52f315856ec7e78a9ee9b238406d01300af17ed34ea9";
pub const TEAM_SOURCE: &str = "58ab9b91d6cbbae7a1dee7af7f093ec0741a27eed5113b02f1d170a60d93186a";

/// Direct offline imports only. A live writer requires CURRENT_CONTRACT.
pub const PERSONAL_SOURCE: &str =
    "8f189817acc4842e074919a4caeb2eca8b7884f1d6fcfbb00964c658a5affdee";
pub const UPGRADE_SOURCE: &str = "e708a6fb8d19814a7e5a74ce4accb310a10a16c017b25f41183a181a80d5480b";

pub const UPGRADE_SOURCES: [&str; 8] = [
    CITATIONS_SOURCE,
    PRIVATE_CITATIONS_SOURCE,
    LOCAL_RELATIONS_SOURCE,
    ROSTER_SOURCE,
    SINGLE_SOURCE,
    TEAM_SOURCE,
    PERSONAL_SOURCE,
    UPGRADE_SOURCE,
];

/// Workspace backups first shipped with the personal-grant format. Earlier
/// roots require their original WAL and cannot be standalone backups.
pub fn supports_backup_upgrade(source: &str) -> bool {
    source != UPGRADE_SOURCE && UPGRADE_SOURCES.contains(&source)
}

pub fn manifest_for(id: Id, format: &str) -> String {
    format!(
        "format = \"mcbtodo.vault\"\nroot = \"{id}\"\nstore = \"sqlite\"\ncontract = \"sha256:{format}\"\n"
    )
}

#[cfg(unix)]
fn open_manifest(control: &Path) -> Result<File> {
    use rustix::fs::{Mode, OFlags, open, openat};
    use std::os::unix::fs::MetadataExt;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let dir = open(control, flags | OFlags::DIRECTORY, Mode::empty())?;
    let file = File::from(openat(&dir, "manifest.toml", flags, Mode::empty())?);
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "invalid workspace manifest"
    );
    Ok(file)
}

#[cfg(windows)]
fn open_manifest(control: &Path) -> Result<File> {
    let _directory = crate::private_file::private_directory(control)?;
    crate::private_file::read_private_file(&control.join("manifest.toml"))
}

pub fn manifest_text(control: &Path) -> Result<(Id, String)> {
    let file = open_manifest(control)?;
    ensure!(file.metadata()?.len() < 512, "invalid workspace manifest");
    let mut text = String::new();
    file.take(512).read_to_string(&mut text)?;
    let id = text
        .lines()
        .nth(1)
        .and_then(|s| s.strip_prefix("root = \""))
        .and_then(|s| s.strip_suffix('"'))
        .context("missing workspace root")?
        .parse()?;
    Ok((id, text))
}

/// Only a manifest with a supported source fingerprint qualifies.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error(
    "earlier SQLite format. Stop the old service and run `mcbtodo upgrade SOURCE NEW_ROOT` with a new directory"
)]
pub struct UpgradeRequired;

/// This manifest is neither current nor a supported upgrade source.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("unknown workspace format or contract")]
pub struct UnknownContract;

pub fn read_manifest(control: &Path) -> Result<Id> {
    let (id, text) = manifest_text(control)?;
    if text != manifest_for(id, CURRENT_CONTRACT) {
        ensure!(
            UPGRADE_SOURCES
                .iter()
                .any(|source| text == manifest_for(id, source)),
            UnknownContract
        );
        anyhow::bail!(UpgradeRequired);
    }
    Ok(id)
}

/// Discover an existing current root without opening SQLite or acquiring the owner lock.
pub fn workspace_id(root: &Path) -> Result<Id> {
    ensure_published(root)?;
    read_manifest(&root.join(WORKSPACE_DIR))
}

/// Only a known convertible manifest warrants offering a separate upgrade.
/// The upgrade itself must still verify the entire locked source.
pub fn requires_upgrade(root: &Path) -> Result<bool> {
    ensure_published(root)?;
    let (id, text) = manifest_text(&root.join(WORKSPACE_DIR))?;
    if text == manifest_for(id, CURRENT_CONTRACT) {
        return Ok(false);
    }
    ensure!(
        UPGRADE_SOURCES
            .iter()
            .any(|source| text == manifest_for(id, source)),
        UnknownContract
    );
    Ok(true)
}

pub fn ensure_published(root: &Path) -> Result<()> {
    ensure!(
        matches!(
            fs::symlink_metadata(root.join(WORKSPACE_INIT)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        ),
        "unfinished workspace initialization"
    );
    Ok(())
}
