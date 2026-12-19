//! A workspace backup carries one Vault's day plans and guarded preimages.
//! Never copy the entire private state tree or use a list limited to recent plans.
use super::*;
use plan::day;
use rustix::{
    fs::{CWD, Dir, Mode, OFlags, openat},
    process::geteuid,
};
use std::{
    io::Read,
    os::{
        fd::AsFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    time::SystemTime,
};

pub(super) fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn validate_preimage(id: Id, source: &str, before: &str, after: &str) -> Result<()> {
    ensure!(
        is_digest(after) && before == hex::encode(Sha256::digest(source)),
        "damaged undo revision"
    );
    ensure!(
        matches!(document::parse(source)?.1, document::Metadata::Unit(unit) if unit.id == id),
        "undo history belongs to different work"
    );
    Ok(())
}

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

fn directory(parent: impl AsFd, path: &Path, private: bool) -> Result<Option<File>> {
    let fd = match openat(parent, path, READ | OFlags::DIRECTORY, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("opening directory {}", path.display())),
    };
    // The runtime creates subdirectories with the user's umask (often 0002).
    // Only enter them via an owned, private state descriptor, never a symlink.
    let meta = fd.metadata()?;
    ensure!(
        meta.uid() == geteuid().as_raw() && (!private || meta.mode() & 0o077 == 0),
        "unsafe daily state directory {}",
        path.display()
    );
    Ok(Some(fd))
}

fn visit(dir: &File, mut each: impl FnMut(&str) -> Result<()>) -> Result<()> {
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_str()?;
        if !matches!(name, "." | "..") {
            each(name).with_context(|| format!("checking daily state {name}"))?;
        }
    }
    Ok(())
}

fn read(dir: &File, name: &str) -> Result<(String, SystemTime)> {
    let mut file = File::from(openat(dir, name, READ, Mode::empty())?);
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.uid() == geteuid().as_raw()
            && meta.nlink() == 1
            && meta.mode() & 0o077 == 0,
        "expected a private regular file with exactly one link for {name}"
    );
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    Ok((contents, meta.modified()?))
}

fn create(dir: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    Ok(())
}

fn save(path: &Path, contents: &str, modified: Option<SystemTime>) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents.as_bytes())?;
    if let Some(time) = modified {
        file.set_modified(time)?;
    }
    file.sync_all()?;
    Ok(())
}

fn record_id(name: &str) -> Result<Id> {
    let id: Id = name
        .strip_suffix(".json")
        .context("unknown daily state file")?
        .parse()?;
    ensure!(
        name == format!("{id}.json"),
        "noncanonical daily state filename"
    );
    Ok(id)
}

/// Export daily records into a new private staging directory, omitted when empty.
/// The caller holds the canonical Vault's write lock throughout capture.
pub fn export_daily_state(
    state: &Path,
    vault: &Path,
    staged_vault: &Path,
    output: &Path,
) -> Result<()> {
    check_directory(staged_vault)?;
    require_settled(staged_vault)?;
    let identity = crate::projection::read_optional_vault_id(staged_vault)?;
    let initial = fs::symlink_metadata(vault)?;
    let verify_source = || -> Result<()> {
        require_settled(vault)?;
        let current = fs::symlink_metadata(vault)?;
        ensure!(
            current.is_dir()
                && (current.dev(), current.ino()) == (initial.dev(), initial.ino())
                && crate::projection::read_optional_vault_id(vault)? == identity,
            "Vault identity changed during backup"
        );
        Ok(())
    };
    verify_source()?;
    let Some(state) = directory(CWD, state, true)? else {
        return Ok(());
    };
    let mut created = false;
    let mut save_record = |name: String, contents: &str| {
        if !created {
            create(output)?;
            created = true;
        }
        save(&output.join(name), contents, None)
    };

    if let Some(base) = directory(&state, Path::new("day-plans"), false)? {
        let previous = day::scope(vault, None);
        if identity.is_some()
            && let Some(legacy) = directory(&base, Path::new(&previous), false)?
        {
            visit(&legacy, |_| {
                anyhow::bail!(
                    "found day plans from before Vault identity initialization. Preserve day-plans/{previous} separately and reconcile those plans before backup"
                )
            })?;
        }
        let scope = day::scope(vault, identity.as_deref());
        if let Some(dir) = directory(&base, Path::new(&scope), false)? {
            visit(&dir, |name| {
                ensure!(
                    name != "publishing",
                    "unfinished day plan. Run vault recover-plan if a journal exists, otherwise inspect and move the orphaned publishing record out of day-plans/{scope} before retrying"
                );
                let id = record_id(name)?;
                let (raw, modified) = read(&dir, name)?;
                save_record(
                    format!("plan-{id}.json"),
                    &day::export_plan(id, modified, &raw)?,
                )
            })?;
        }
    }
    if let Some(dir) = directory(&state, Path::new("daily-undo"), false)? {
        let prefix = format!("{}-", undo::scope(vault));
        visit(&dir, |name| {
            let Some(target) = name.strip_prefix(&prefix) else {
                return Ok(());
            };
            let id = record_id(target)?;
            let (raw, _) = read(&dir, name)?;
            undo::validate_backup(id, &raw)?;
            save_record(format!("undo-{id}.json"), &raw)
        })?;
    }
    verify_source()
}

/// Check all daily records in a portable directory without modifying it.
pub fn validate_daily_state(input: &Path) -> Result<()> {
    restore(input, None)
}

/// Import into a private workspace staging area. The caller publishes it as a unit.
/// Only the staged Vault is read. The final path is used solely for name binding.
pub fn import_daily_state(
    input: &Path,
    state: &Path,
    staged_vault: &Path,
    final_vault: &Path,
) -> Result<()> {
    check_directory(staged_vault)?;
    require_settled(staged_vault)?;
    let identity = crate::projection::read_optional_vault_id(staged_vault)?;
    let scope = day::scope(final_vault, identity.as_deref());
    directory(CWD, state, true)?.context("missing private staging state")?;
    restore(input, Some((state, &scope, &undo::scope(final_vault))))
}

fn restore(input: &Path, destination: Option<(&Path, &str, &str)>) -> Result<()> {
    let dir = directory(CWD, input, true)?.context("missing portable daily state")?;
    let mut plans = false;
    let mut history = false;
    visit(&dir, |name| {
        if let Some(target) = name.strip_prefix("plan-") {
            let id = record_id(target)?;
            let (raw, _) = read(&dir, name)?;
            let (modified, record) = day::import_plan(id, &raw)?;
            if let Some((state, scope, _)) = destination {
                let base = state.join("day-plans");
                let catalog = base.join(scope);
                if !plans {
                    create(&base)?;
                    create(&catalog)?;
                }
                save(&catalog.join(target), &record, Some(modified))?;
            }
            plans = true;
        } else {
            let target = name
                .strip_prefix("undo-")
                .context("unknown portable daily record")?;
            let id = record_id(target)?;
            let (raw, _) = read(&dir, name)?;
            undo::validate_backup(id, &raw)?;
            if let Some((state, _, scope)) = destination {
                let base = state.join("daily-undo");
                if !history {
                    create(&base)?;
                }
                save(&base.join(format!("{scope}-{target}")), &raw, None)?;
            }
            history = true;
        }
        Ok(())
    })?;
    ensure!(plans || history, "empty portable daily state");
    if let Some((state, scope, _)) = destination {
        if plans {
            let base = state.join("day-plans");
            sync_directory(open_directory(&base.join(scope))?)?;
            sync_directory(open_directory(&base)?)?;
        }
        if history {
            sync_directory(open_directory(&state.join("daily-undo"))?)?;
        }
        sync_directory(open_directory(state)?)?;
    }
    Ok(())
}
