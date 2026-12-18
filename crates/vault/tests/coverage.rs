//! A full load, a staged backup and an export must agree on the Vault boundary.
use std::{fs, path::Path};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_vault::{GRAPH_STAGE_PREFIX, Vault, VaultStore, projection};
use serde_json::Value;
use tempfile::tempdir;

const PROJECT: &str =
    include_str!("../../../tests/fixtures/projection-vault/projects/demo/project.md");
const INBOX: &str = "---\nschema: mcbtodo.inbox-entry/v1\nid: 60000000-0000-4000-8000-000000000001\ncaptured_at: '2026-11-20T01:02:03Z'\n---\n# Captured idea\n";
const NATIVE: &str = "---\nschema: mcbtodo.work-item/v2\nid: 30000000-0000-4000-8000-000000000003\n---\n# Standalone\n";

fn put(root: &Path, name: &str, body: &str) -> Result<()> {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, body)?;
    Ok(())
}

fn reject(root: &Path, suspect: &str) -> Result<()> {
    let destination = tempdir()?;
    let output = destination.path().join("snapshot");
    Vault::load(root, UTC).expect_err(suspect);
    VaultStore::new(root, UTC)
        .validate_staged_snapshot()
        .expect_err(suspect);
    projection::export_projection(root, UTC, &output, None).expect_err(suspect);
    assert!(!output.exists());
    Ok(())
}

#[test]
fn local_reads_allow_an_uninitialized_vault_and_exports_cover_hidden_sources() -> Result<()> {
    let vault = tempdir()?;
    let root = vault.path();
    put(root, "projects/demo/project.md", PROJECT)?;
    put(root, "inbox/.entry.md", INBOX)?;
    put(root, "README.md", "# Notes\n\nschema: mcbtodo.task/v1\n")?;
    put(
        root,
        "notes/design.md",
        "---\nschema: notes/v1\n---\n# Plan\n",
    )?;
    put(root, "inbox/archive/ideas.md", "# Not an Inbox document\n")?;
    // The graph writer reloads the live tree while its private copy still exists.
    put(
        root,
        &format!("projects/demo/{GRAPH_STAGE_PREFIX}tmp/copy.md"),
        PROJECT,
    )?;
    assert_eq!(Vault::load(root, UTC)?.inbox_entries().count(), 1);
    VaultStore::new(root, UTC).validate_staged_snapshot()?;
    assert!(!root.join(".mcbtodo-vault.json").exists());

    projection::initialize_vault_id(root)?;
    let captured = projection::capture_projection(root, UTC)?;
    assert_eq!(captured.record_count(), 2);
    let manifest: Value = serde_json::from_slice(captured.manifest_bytes())?;
    let paths: Vec<_> = manifest["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|source| source["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["inbox/.entry.md", "projects/demo/project.md"]);
    Ok(())
}

#[test]
fn native_items_load_locally_but_cannot_disappear_from_v1_projection() -> Result<()> {
    let vault = tempdir()?;
    let root = vault.path();
    projection::initialize_vault_id(root)?;
    put(root, "projects/demo/project.md", PROJECT)?;
    let id = "30000000-0000-4000-8000-000000000003";
    put(root, &format!("work-items/{id}.md"), NATIVE)?;
    let snapshot = Vault::load(root, UTC)?;
    assert_eq!(snapshot.work_item(id.parse()?).unwrap().title, "Standalone");
    VaultStore::new(root, UTC).validate_staged_snapshot()?;
    assert!(Vault::coverage(root, UTC)?.complete);
    let output = tempdir()?;
    let dest = output.path().join("projection");
    assert!(projection::export_projection(root, UTC, &dest, None).is_err());
    assert!(!dest.exists());
    Ok(())
}

#[test]
fn no_full_read_can_silently_drop_unsupported_or_misplaced_records() -> Result<()> {
    for (path, source) in [
        ("work-items/.draft.md", "# Still a reserved business path\n"),
        (
            "work-items/draft.MD",
            "# Reserved even on case-insensitive volumes\n",
        ),
        ("archive/old/entry.md", INBOX),
        (
            "archive/inline.md",
            "---\n{schema: 'mcbtodo.inbox-entry/v1', id: 60000000-0000-4000-8000-000000000001, captured_at: '2026-11-20T01:02:03Z'}\n---\n# Archived\n",
        ),
        ("projects/orphan/notes.md", "# No project.md here\n"),
        ("inbox/archive/entry.md", INBOX),
        ("calendar/wrong-kind.md", INBOX),
        ("inbox/.broken.md", "# Missing front matter\n"),
        (
            ".mcbtodo-vault.json",
            r#"{"schema":"mcbtodo.vault/v2","vault_id":"11111111-1111-4111-8111-111111111111"}"#,
        ),
    ] {
        let vault = tempdir()?;
        let root = vault.path();
        projection::initialize_vault_id(root)?;
        put(root, "projects/demo/project.md", PROJECT)?;
        put(root, path, source)?;
        reject(root, path)?;
        assert_eq!(fs::read_to_string(root.join(path))?, source);
    }
    let vault = tempdir()?;
    projection::initialize_vault_id(vault.path())?;
    let collision = "work-items/30000000-0000-4000-8000-000000000003.md";
    fs::create_dir_all(vault.path().join(collision))?;
    reject(vault.path(), collision)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn root_aliases_are_valid_but_internal_symlinks_cannot_supply_documents() -> Result<()> {
    use std::os::unix::fs::symlink;

    let vault = tempdir()?;
    let outside = tempdir()?;
    let alias = outside.path().join("alias");
    symlink(vault.path(), &alias)?;
    projection::initialize_vault_id(vault.path())?;
    put(vault.path(), "projects/demo/project.md", PROJECT)?;
    assert_eq!(Vault::load(&alias, UTC)?.outline().len(), 1);
    assert_eq!(
        projection::capture_projection(&alias, UTC)?.record_count(),
        1
    );

    put(outside.path(), "external/entry.md", INBOX)?;
    let inbox = vault.path().join("inbox");
    symlink(outside.path().join("external"), &inbox)?;
    reject(&alias, "inbox")?;
    fs::remove_file(&inbox)?;
    fs::create_dir(&inbox)?;
    symlink(
        outside.path().join("external/entry.md"),
        inbox.join("entry.md"),
    )?;
    reject(&alias, "inbox/entry.md")?;
    assert_eq!(
        fs::read_to_string(outside.path().join("external/entry.md"))?,
        INBOX
    );
    Ok(())
}
#[test]
fn a_filename_equal_to_the_extension_is_still_markdown() -> Result<()> {
    let vault = tempdir()?;
    put(vault.path(), "inbox/.md", INBOX)?;
    let report = Vault::coverage(vault.path(), UTC)?;
    assert!(report.complete);
    assert_eq!(report.documents, ["inbox/.md"]);
    assert_eq!(Vault::load(vault.path(), UTC)?.inbox_entries().count(), 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn unrepresentable_source_paths_are_reported_instead_of_lost() -> Result<()> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let vault = tempdir()?;
    put(vault.path(), r"inbox/foo\bar.md", INBOX)?;
    fs::write(
        vault
            .path()
            .join("inbox")
            .join(OsString::from_vec(b"bad-\xff.md".to_vec())),
        INBOX,
    )?;
    let report = Vault::coverage(vault.path(), UTC)?;
    assert!(!report.complete);
    assert_eq!(report.errors.len(), 2);
    projection::initialize_vault_id(vault.path())?;
    assert!(projection::capture_projection(vault.path(), UTC).is_err());
    fs::remove_file(vault.path().join(r"inbox/foo\bar.md"))?;
    assert_eq!(Vault::load(vault.path(), UTC)?.inbox_entries().count(), 1);
    Ok(())
}
