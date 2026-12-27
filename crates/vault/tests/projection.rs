use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use chrono_tz::UTC;
use mcbtodo_vault::projection::{codes, export_projection, initialize_vault_id, read_vault_id};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_vault() -> PathBuf {
    repo_root().join("tests/fixtures/projection-vault")
}

fn example_snapshot() -> PathBuf {
    repo_root().join("docs/contracts/vectors/valid/complete-snapshot")
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn temp_vault() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    copy_tree(&fixture_vault(), root.path());
    root
}

fn observed_at() -> DateTime<Utc> {
    "2026-11-20T00:00:00Z".parse().unwrap()
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, current: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(current)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files
}

fn read_records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn temp_siblings(parent: &Path) -> Vec<PathBuf> {
    fs::read_dir(parent)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".mcbtodo-projection-"))
        })
        .collect()
}

#[test]
fn fixture_export_matches_the_committed_complete_snapshot_example() {
    let output = tempfile::tempdir().unwrap();
    let snapshot = output.path().join("snapshot");
    let receipt = export_projection(&fixture_vault(), UTC, &snapshot, Some(observed_at())).unwrap();
    assert_eq!(receipt.record_count, 8);
    assert_eq!(
        fs::read(snapshot.join("manifest.json")).unwrap(),
        fs::read(example_snapshot().join("manifest.json")).unwrap()
    );
    assert_eq!(
        fs::read(snapshot.join("records.ndjson")).unwrap(),
        fs::read(example_snapshot().join("records.ndjson")).unwrap()
    );
}

#[test]
fn export_is_deterministic_and_maps_entities_relations_and_attributes() {
    let vault = temp_vault();
    let before = tree(vault.path());
    let output = tempfile::tempdir().unwrap();
    let first = output.path().join("first");
    let second = output.path().join("second");
    let first_receipt = export_projection(vault.path(), UTC, &first, Some(observed_at())).unwrap();
    let second_receipt =
        export_projection(vault.path(), UTC, &second, Some(observed_at())).unwrap();
    assert_eq!(first_receipt.snapshot_id, second_receipt.snapshot_id);
    assert_eq!(
        fs::read(first.join("manifest.json")).unwrap(),
        fs::read(second.join("manifest.json")).unwrap()
    );
    assert_eq!(
        fs::read(first.join("records.ndjson")).unwrap(),
        fs::read(second.join("records.ndjson")).unwrap()
    );

    let manifest: Value =
        serde_json::from_slice(&fs::read(first.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["contract"], "mcbtodo.projection");
    assert_eq!(manifest["contract_version"], 1);
    assert_eq!(manifest["vault_id"], "11111111-1111-4111-8111-111111111111");
    assert_eq!(manifest["observed_at"], "2026-11-20T00:00:00Z");
    assert_eq!(manifest["exporter"]["name"], "mcbtodo");
    let sources = manifest["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 8);
    let mut paths: Vec<_> = sources
        .iter()
        .map(|source| source["path"].as_str().unwrap())
        .collect();
    let sorted = paths.clone();
    paths.sort_unstable();
    assert_eq!(paths, sorted);
    for source in sources {
        let relative = source["path"].as_str().unwrap();
        let digest = hex::encode(Sha256::digest(
            fs::read(vault.path().join(relative)).unwrap(),
        ));
        assert_eq!(source["sha256"], digest);
    }

    let records = read_records(&first.join("records.ndjson"));
    assert_eq!(records.len(), 8);
    let mut previous_key: Option<(String, String)> = None;
    for record in &records {
        assert!(record["kind"].is_string() && record["id"].is_string());
        let key = (
            record["kind"].as_str().unwrap().to_owned(),
            record["id"].as_str().unwrap().to_owned(),
        );
        if let Some(previous) = &previous_key {
            assert!(
                previous < &key,
                "exporter records are not strictly sorted by (kind, id): {previous:?} then {key:?}"
            );
        }
        previous_key = Some(key);
    }
    let record = |id: &str| {
        records
            .iter()
            .find(|record| record["id"] == id)
            .unwrap_or_else(|| panic!("missing record {id}"))
    };

    let occurrence = record("f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a");
    assert_eq!(occurrence["kind"], "mcbtodo.task/v1");
    assert_eq!(occurrence["refs"][0]["rel"], "project");
    assert_eq!(occurrence["refs"][0]["target_kind"], "mcbtodo.project/v1");
    assert_eq!(occurrence["refs"][1]["rel"], "template");
    assert_eq!(
        occurrence["refs"][1]["target_id"],
        "02051d37-d7d9-4331-88f5-ce38a1a36f05"
    );
    assert_eq!(occurrence["attributes"]["status"], "todo");
    assert_eq!(occurrence["attributes"]["priority"], "normal");
    assert!(occurrence["attributes"]["active_period"].is_null());
    assert_eq!(occurrence["attributes"]["deadline"]["value"], "2026-11-21");
    assert_eq!(occurrence["attributes"]["tags"], serde_json::json!([]));

    let unit = record("30000000-0000-4000-8000-000000000002");
    assert_eq!(unit["kind"], "mcbtodo.work-unit/v1");
    assert_eq!(
        unit["attributes"]["workflow_revision"],
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    );
    assert_eq!(unit["attributes"]["estimated_minutes"], 120);
    assert_eq!(unit["attributes"]["time_blocks"][0]["availability"], "busy");
    assert_eq!(unit["refs"].as_array().unwrap().len(), 3);
    assert_eq!(unit["refs"][0]["rel"], "project");
    assert_eq!(unit["refs"][1]["rel"], "parent_task");
    assert_eq!(unit["refs"][2]["rel"], "depends_on");
    assert_eq!(
        unit["refs"][2]["target_id"],
        "30000000-0000-4000-8000-000000000001"
    );
    assert!(unit["attributes"].get("evidence").is_none());

    let reminder = record("50000000-0000-4000-8000-000000000001");
    assert_eq!(reminder["kind"], "mcbtodo.reminder/v1");
    assert_eq!(reminder["refs"][0]["rel"], "target");
    assert_eq!(reminder["refs"][0]["target_kind"], "mcbtodo.work-unit/v1");
    assert_eq!(reminder["attributes"]["schedule"]["kind"], "once");

    let event = record("40000000-0000-4000-8000-000000000001");
    assert_eq!(event["kind"], "mcbtodo.calendar-event/v1");
    assert_eq!(event["refs"], serde_json::json!([]));
    assert_eq!(event["attributes"]["when"]["kind"], "date_span");
    assert!(event["attributes"].get("recurrence").is_none());

    let inbox = record("60000000-0000-4000-8000-000000000001");
    assert_eq!(inbox["kind"], "mcbtodo.inbox-entry/v1");
    assert_eq!(inbox["refs"][0]["rel"], "project");
    assert_eq!(inbox["attributes"]["captured_at"], "2026-11-20T01:02:03Z");

    let records_text = fs::read_to_string(first.join("records.ndjson")).unwrap();
    assert!(!records_text.contains("Evidence references"));
    assert!(!records_text.contains("70000000-0000-4000-8000-000000000001"));
    assert!(!records_text.contains("Project body text"));
    assert!(!records_text.contains("Projection Demo"));

    assert_eq!(tree(vault.path()), before);
    assert!(temp_siblings(output.path()).is_empty());
}

#[test]
fn changing_one_document_changes_sources_records_and_snapshot_id() {
    let vault = temp_vault();
    let output = tempfile::tempdir().unwrap();
    let first = output.path().join("first");
    let receipt = export_projection(vault.path(), UTC, &first, Some(observed_at())).unwrap();
    let task_path = vault.path().join("projects/demo/tasks/template.md");
    let source = fs::read_to_string(&task_path).unwrap();
    fs::write(
        &task_path,
        source.replace("tags: [weekly]", "tags: [weekly, changed]"),
    )
    .unwrap();
    let second = output.path().join("second");
    let changed = export_projection(vault.path(), UTC, &second, Some(observed_at())).unwrap();
    assert_ne!(receipt.snapshot_id, changed.snapshot_id);
    assert_ne!(
        fs::read(first.join("records.ndjson")).unwrap(),
        fs::read(second.join("records.ndjson")).unwrap()
    );
    assert_ne!(
        fs::read(first.join("manifest.json")).unwrap(),
        fs::read(second.join("manifest.json")).unwrap()
    );
}

#[test]
fn vault_id_must_be_explicitly_initialized_and_export_never_creates_it() {
    let vault = temp_vault();
    let metadata = vault.path().join(".mcbtodo-vault.json");
    fs::remove_file(&metadata).unwrap();
    let before = tree(vault.path());
    let output = tempfile::tempdir().unwrap();
    let snapshot = output.path().join("snapshot");
    let error = export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap_err();
    assert_eq!(error.code(), codes::MISSING_VAULT_ID);
    assert!(!snapshot.exists());
    assert_eq!(tree(vault.path()), before);
    assert!(!metadata.exists());

    let initiated = initialize_vault_id(vault.path()).unwrap();
    assert!(initiated.created);
    assert_eq!(read_vault_id(vault.path()).unwrap(), initiated.vault_id);
    let repeated = initialize_vault_id(vault.path()).unwrap();
    assert!(!repeated.created);
    assert_eq!(repeated.vault_id, initiated.vault_id);

    let business_before = tree(vault.path());
    let receipt = export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap();
    assert_eq!(receipt.vault_id, initiated.vault_id);
    assert_eq!(tree(vault.path()), business_before);
}

#[test]
fn invalid_documents_are_rejected_with_contract_diagnostics_and_no_publish() {
    let cases: [(&str, &str, &str, &str); 4] = [
        (
            "duplicate task UUID",
            "projects/demo/tasks/duplicate.md",
            "---\nschema: mcbtodo.task/v1\nid: 02051d37-d7d9-4331-88f5-ce38a1a36f05\nproject_id: 10000000-0000-4000-8000-000000000001\n---\n\n# Duplicate\n",
            codes::DUPLICATE_EXTERNAL_ID,
        ),
        (
            "dangling project",
            "projects/demo/tasks/template.md",
            "---\nschema: mcbtodo.task/v1\nid: 02051d37-d7d9-4331-88f5-ce38a1a36f05\nproject_id: 99999999-9999-4999-8999-999999999999\n---\n\n# Template\n",
            codes::DANGLING_REF,
        ),
        (
            "dangling parent task",
            "projects/demo/units/implement.md",
            "---\nschema: mcbtodo.work-unit/v1\nid: 30000000-0000-4000-8000-000000000002\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: 99999999-9999-4999-8999-999999999999\n---\n\n# Implement\n",
            codes::DANGLING_REF,
        ),
        (
            "dangling depends_on",
            "projects/demo/units/implement.md",
            "---\nschema: mcbtodo.work-unit/v1\nid: 30000000-0000-4000-8000-000000000002\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: 02051d37-d7d9-4331-88f5-ce38a1a36f05\ndepends_on: [99999999-9999-4999-8999-999999999999]\n---\n\n# Implement\n",
            codes::DANGLING_REF,
        ),
    ];

    let output = tempfile::tempdir().unwrap();
    for (index, (label, relative, replacement, expected)) in cases.into_iter().enumerate() {
        let vault = temp_vault();
        fs::write(vault.path().join(relative), replacement).unwrap();
        let snapshot = output.path().join(format!("snapshot-{index}"));
        let error =
            export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap_err();
        assert_eq!(error.code(), expected, "{label}: {error}");
        assert!(!snapshot.exists(), "{label} published a partial snapshot");
        assert!(
            temp_siblings(output.path()).is_empty(),
            "{label} left a staging directory"
        );
    }
}

#[test]
fn failed_export_keeps_the_previous_snapshot_and_removes_staging_directories() {
    let vault = temp_vault();
    let output = tempfile::tempdir().unwrap();
    let snapshot = output.path().join("snapshot");
    export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap();
    let manifest_before = fs::read(snapshot.join("manifest.json")).unwrap();
    let records_before = fs::read(snapshot.join("records.ndjson")).unwrap();

    fs::write(
        vault.path().join("projects/demo/tasks/duplicate.md"),
        "---\nschema: mcbtodo.task/v1\nid: 02051d37-d7d9-4331-88f5-ce38a1a36f05\nproject_id: 10000000-0000-4000-8000-000000000001\n---\n\n# Duplicate\n",
    )
    .unwrap();
    let error = export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap_err();
    assert_eq!(error.code(), codes::DUPLICATE_EXTERNAL_ID);
    assert_eq!(
        fs::read(snapshot.join("manifest.json")).unwrap(),
        manifest_before
    );
    assert_eq!(
        fs::read(snapshot.join("records.ndjson")).unwrap(),
        records_before
    );
    assert!(temp_siblings(output.path()).is_empty());

    fs::remove_file(vault.path().join("projects/demo/tasks/duplicate.md")).unwrap();
    let changed_at: DateTime<Utc> = "2026-11-20T00:00:01Z".parse().unwrap();
    let receipt = export_projection(vault.path(), UTC, &snapshot, Some(changed_at)).unwrap();
    assert_ne!(
        fs::read(snapshot.join("manifest.json")).unwrap(),
        manifest_before
    );
    assert_eq!(receipt.observed_at, "2026-11-20T00:00:01Z");
    assert!(temp_siblings(output.path()).is_empty());
}

#[test]
fn invalid_vault_metadata_is_rejected_without_overwrite() {
    let vault = temp_vault();
    let metadata = vault.path().join(".mcbtodo-vault.json");
    fs::write(
        &metadata,
        "{\"schema\":\"mcbtodo.vault/v1\",\"vault_id\":\"NOT-A-UUID\"}\n",
    )
    .unwrap();
    let invalid = fs::read(&metadata).unwrap();
    let output = tempfile::tempdir().unwrap();
    let snapshot = output.path().join("snapshot");
    let error = export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_VAULT_ID);
    let error = initialize_vault_id(vault.path()).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_VAULT_ID);
    assert_eq!(fs::read(&metadata).unwrap(), invalid);
    assert!(!snapshot.exists());
}

#[test]
fn export_rejects_output_paths_that_overlap_the_vault() {
    let outer = tempfile::tempdir().unwrap();
    let vault = outer.path().join("vault");
    copy_tree(&fixture_vault(), &vault);
    let before = tree(&vault);

    let overlapping = [
        ("vault root", vault.clone()),
        ("existing Vault subdirectory", vault.join("projects")),
        (
            "missing Vault subdirectory",
            vault.join("new/nested/snapshot"),
        ),
        ("Vault parent directory", outer.path().to_path_buf()),
        (
            "dotdot path resolving inside Vault",
            vault.join("projects/../calendar"),
        ),
        (
            "dotdot path resolving to Vault root",
            vault.join("projects/.."),
        ),
    ];
    for (label, output) in overlapping {
        let error = export_projection(&vault, UTC, &output, Some(observed_at())).unwrap_err();
        assert_eq!(
            error.code(),
            codes::INVALID_SNAPSHOT_TARGET,
            "{label}: {error}"
        );
        assert_eq!(tree(&vault), before, "{label} changed Vault bytes");
    }
    assert!(!vault.join("new").exists());
    assert!(temp_siblings(outer.path()).is_empty());

    // A normal external target still publishes and replaces atomically.
    let external = tempfile::tempdir().unwrap();
    let snapshot = external.path().join("snapshot");
    export_projection(&vault, UTC, &snapshot, Some(observed_at())).unwrap();
    let first_manifest = fs::read(snapshot.join("manifest.json")).unwrap();
    let later: DateTime<Utc> = "2026-11-20T01:00:00Z".parse().unwrap();
    export_projection(&vault, UTC, &snapshot, Some(later)).unwrap();
    assert_ne!(
        fs::read(snapshot.join("manifest.json")).unwrap(),
        first_manifest
    );
    assert_eq!(tree(&vault), before);
    assert!(temp_siblings(external.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn export_rejects_symlinked_output_paths_overlapping_the_vault() {
    use std::os::unix::fs::symlink;

    let outer = tempfile::tempdir().unwrap();
    let vault = outer.path().join("vault");
    copy_tree(&fixture_vault(), &vault);
    let before = tree(&vault);
    let links = outer.path().join("links");
    fs::create_dir(&links).unwrap();
    symlink(&vault, links.join("vault-root")).unwrap();
    symlink(vault.join("projects"), links.join("projects")).unwrap();
    let symlinked_parent = outer.path().join("vault-parent-link");
    symlink(&vault, &symlinked_parent).unwrap();

    let overlapping = [
        ("symlink to Vault root", links.join("vault-root")),
        ("symlink inside Vault", links.join("projects")),
        (
            "missing target through symlink to Vault root",
            symlinked_parent.join("new-snapshot"),
        ),
        (
            "path through symlink to Vault root",
            links.join("vault-root/calendar"),
        ),
    ];
    for (label, output) in overlapping {
        let error = export_projection(&vault, UTC, &output, Some(observed_at())).unwrap_err();
        assert_eq!(
            error.code(),
            codes::INVALID_SNAPSHOT_TARGET,
            "{label}: {error}"
        );
        assert_eq!(tree(&vault), before, "{label} changed Vault bytes");
    }
    assert!(!vault.join("new-snapshot").exists());
    assert!(links.join("vault-root").is_symlink());
}

#[test]
fn sparse_capture_is_byte_identical_to_an_independent_full_export() {
    use mcbtodo_vault::projection::{ProjectionReader, capture_projection_at};
    let vault = temp_vault();
    let root = vault.path();
    let mut reader = ProjectionReader::default();
    let mut compare = |parsed, encoded| {
        let cached = reader.capture(root, UTC).unwrap();
        let full =
            capture_projection_at(root, UTC, Some(cached.observed_at().parse().unwrap())).unwrap();
        assert_eq!(cached.manifest_bytes(), full.manifest_bytes());
        assert_eq!(cached.records_bytes(), full.records_bytes());
        assert_eq!(cached.timings.parsed, parsed);
        assert_eq!(cached.timings.encoded, encoded);
    };
    compare(8, 8);
    compare(0, 0);
    let file = root.join("projects/demo/units/implement.md");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(&file, original.replace("Implement Projection", "Build")).unwrap();
    compare(1, 1);
    fs::write(&file, original.replace("in_progress", "completed")).unwrap();
    compare(1, 1);
    // The reminder's own source is unchanged but its target kind changes.
    let task = root.join("projects/demo/tasks/replacement.md");
    fs::remove_file(&file).unwrap();
    fs::write(&task,"---\nschema: mcbtodo.task/v1\nid: 30000000-0000-4000-8000-000000000002\nproject_id: 10000000-0000-4000-8000-000000000001\n---\n# Reclassified\n").unwrap();
    compare(1, 2);
    fs::remove_file(task).unwrap();
    fs::write(file, original).unwrap();
    compare(1, 2);
    fs::remove_file(root.join("reminders/review.md")).unwrap();
    compare(0, 0);
    compare(0, 0);
}

#[test]
fn projection_keeps_the_cycle_and_does_not_blame_its_first_blocked_successor() {
    use mcbtodo_domain::{GraphError, Id};
    let vault = temp_vault();
    let units = vault.path().join("projects/demo/units");
    let id = |n: u128| Id::from_u128(0x30000000_0000_4000_8000_000000000000 + n);
    let mut edges = Vec::new();
    // Paths and IDs disagree with traversal order. Check each returned
    // prerequisite → dependent pair against these source documents.
    for (file, n, dep) in [("read-spec", 1, 3), ("implement", 2, 3), ("other", 3, 2)] {
        let doc = format!(
            "---\nschema: mcbtodo.work-unit/v1\nid: {}\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: 02051d37-d7d9-4331-88f5-ce38a1a36f05\ndepends_on: [{}]\n---\n\n# Unit\n",
            id(n),
            id(dep)
        );
        fs::write(units.join(format!("{file}.md")), doc).unwrap();
        edges.push((id(dep), id(n)));
    }
    let output = tempfile::tempdir().unwrap();
    let snapshot = output.path().join("snapshot");
    let error = export_projection(vault.path(), UTC, &snapshot, Some(observed_at())).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_VAULT_DOCUMENT);
    let Some(GraphError::Cycle {
        unresolved,
        witness,
    }) = error.graph()
    else {
        panic!("{error:?}")
    };
    assert_eq!(*unresolved, id(1));
    assert_eq!(witness.len(), 3);
    assert_eq!(witness.first(), witness.last());
    assert!(!witness.contains(unresolved));
    assert!(
        witness
            .windows(2)
            .all(|edge| edges.contains(&(edge[0], edge[1])))
    );
    assert!(std::error::Error::source(&error).is_some());
    assert!(!snapshot.exists());
}
