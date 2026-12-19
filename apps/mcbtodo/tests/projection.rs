use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_vault() -> PathBuf {
    repo_root().join("tests/fixtures/projection-vault")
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

fn cli(home: &Path, vault: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .args(["--vault"])
        .arg(vault)
        .args(["--timezone", "UTC"])
        .args(args)
        .output()
        .unwrap()
}

fn success(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn cli_initializes_and_exports_the_complete_fixture_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    copy_tree(&fixture_vault(), vault.path());
    let output_root = tempfile::tempdir().unwrap();
    let snapshot = output_root.path().join("snapshot");

    let stdout = success(cli(
        home.path(),
        vault.path(),
        &["projection", "init-vault-id"],
    ));
    assert!(stdout.contains("Vault ID already initialized: 11111111-1111-4111-8111-111111111111"));

    let stdout = success(cli(
        home.path(),
        vault.path(),
        &[
            "projection",
            "export",
            "--output",
            snapshot.to_str().unwrap(),
            "--observed-at",
            "2026-11-20T00:00:00Z",
        ],
    ));
    assert!(stdout.contains("Exported 8 records"));
    assert!(stdout.contains("Snapshot ID: sha256:"));
    assert_eq!(
        fs::read(snapshot.join("manifest.json")).unwrap(),
        fs::read(repo_root().join("docs/contracts/vectors/valid/complete-snapshot/manifest.json"))
            .unwrap()
    );
    assert_eq!(
        fs::read(snapshot.join("records.ndjson")).unwrap(),
        fs::read(repo_root().join("docs/contracts/vectors/valid/complete-snapshot/records.ndjson"))
            .unwrap()
    );
}

#[test]
fn cli_export_requires_explicit_vault_id_and_never_creates_it() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    copy_tree(&fixture_vault(), vault.path());
    let metadata = vault.path().join(".mcbtodo-vault.json");
    fs::remove_file(&metadata).unwrap();
    let output_root = tempfile::tempdir().unwrap();
    let snapshot = output_root.path().join("snapshot");

    let result = cli(
        home.path(),
        vault.path(),
        &[
            "projection",
            "export",
            "--output",
            snapshot.to_str().unwrap(),
            "--observed-at",
            "2026-11-20T00:00:00Z",
        ],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("missing_vault_id"), "{stderr}");
    assert!(!metadata.exists());
    assert!(!snapshot.exists());

    let stdout = success(cli(
        home.path(),
        vault.path(),
        &["projection", "init-vault-id"],
    ));
    assert!(stdout.contains("Initialized Vault ID:"));
    assert!(metadata.exists());
    success(cli(
        home.path(),
        vault.path(),
        &[
            "projection",
            "export",
            "--output",
            snapshot.to_str().unwrap(),
            "--observed-at",
            "2026-11-20T00:00:00Z",
        ],
    ));
    assert!(snapshot.join("manifest.json").is_file());
}

#[test]
fn cli_export_reports_contract_codes_for_invalid_documents() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    copy_tree(&fixture_vault(), vault.path());
    fs::write(
        vault.path().join("projects/demo/tasks/duplicate.md"),
        "---\nschema: mcbtodo.task/v1\nid: 02051d37-d7d9-4331-88f5-ce38a1a36f05\nproject_id: 10000000-0000-4000-8000-000000000001\n---\n\n# Duplicate\n",
    )
    .unwrap();
    let output_root = tempfile::tempdir().unwrap();
    let snapshot = output_root.path().join("snapshot");
    let result = cli(
        home.path(),
        vault.path(),
        &[
            "projection",
            "export",
            "--output",
            snapshot.to_str().unwrap(),
            "--observed-at",
            "2026-11-20T00:00:00Z",
        ],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("duplicate_external_id"), "{stderr}");
    assert!(!snapshot.exists());

    fs::remove_file(vault.path().join("projects/demo/tasks/duplicate.md")).unwrap();
    let dangling = vault.path().join("projects/demo/tasks/template.md");
    fs::write(
        &dangling,
        "---\nschema: mcbtodo.task/v1\nid: 02051d37-d7d9-4331-88f5-ce38a1a36f05\nproject_id: 99999999-9999-4999-8999-999999999999\n---\n\n# Template\n",
    )
    .unwrap();
    let result = cli(
        home.path(),
        vault.path(),
        &[
            "projection",
            "export",
            "--output",
            snapshot.to_str().unwrap(),
            "--observed-at",
            "2026-11-20T00:00:00Z",
        ],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("dangling_ref"), "{stderr}");
    assert!(!snapshot.exists());
}

#[test]
fn cli_export_rejects_output_overlapping_the_vault() {
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    copy_tree(&fixture_vault(), vault.path());
    let project_before = fs::read(vault.path().join("projects/demo/project.md")).unwrap();
    let metadata_before = fs::read(vault.path().join(".mcbtodo-vault.json")).unwrap();

    for output in [
        vault.path().to_path_buf(),
        vault.path().join("projects"),
        vault.path().join("new/nested/snapshot"),
    ] {
        let result = cli(
            home.path(),
            vault.path(),
            &[
                "projection",
                "export",
                "--output",
                output.to_str().unwrap(),
                "--observed-at",
                "2026-11-20T00:00:00Z",
            ],
        );
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("invalid_snapshot_target"), "{stderr}");
        assert_eq!(
            fs::read(vault.path().join("projects/demo/project.md")).unwrap(),
            project_before
        );
        assert_eq!(
            fs::read(vault.path().join(".mcbtodo-vault.json")).unwrap(),
            metadata_before
        );
    }
    assert!(!vault.path().join("new").exists());
}
