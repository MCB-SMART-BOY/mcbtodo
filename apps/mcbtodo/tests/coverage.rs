use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use anyhow::Result;
use serde_json::{Value, json};
use tempfile::tempdir;

const WORK_ITEM: &str = "work-items/30000000-0000-4000-8000-000000000003.md";
const NATIVE: &str = "---\nschema: mcbtodo.work-item/v2\nid: 30000000-0000-4000-8000-000000000003\n---\n# Standalone\n";
const PROJECT: &str =
    include_str!("../../../tests/fixtures/projection-vault/projects/demo/project.md");

fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mcbtodo"));
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .args(["--timezone", "UTC"]);
    command
}

fn assert_exit(output: &Output, expected: i32) {
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
}

#[test]
fn local_coverage_accepts_native_items_while_v1_export_and_unknown_layouts_fail_closed()
-> Result<()> {
    let home = tempdir()?;
    let vault = tempdir()?;
    let root = vault.path();
    let invoke = |args: &[&str]| {
        cli(home.path())
            .arg("--vault")
            .arg(root)
            .args(args)
            .output()
    };
    let report = |exit| -> Result<Value> {
        let output = invoke(&["vault", "coverage", "--json"])?;
        assert_exit(&output, exit);
        Ok(serde_json::from_slice(&output.stdout)?)
    };

    fs::create_dir_all(root.join("projects/demo"))?;
    fs::write(root.join("projects/demo/project.md"), PROJECT)?;
    fs::write(root.join("README.md"), "# Scratch notes\n")?;
    let clean = report(0)?;
    assert_eq!(clean["complete"], true);
    assert_eq!(clean["documents"], json!(["projects/demo/project.md"]));
    assert_eq!(clean["ignored"], json!(["README.md"]));
    assert_eq!(clean["unsupported"], json!([]));
    assert_eq!(clean["errors"], json!([]));
    assert!(!root.join(".mcbtodo-vault.json").exists());
    assert_exit(&invoke(&["validate"])?, 0);

    assert_exit(&invoke(&["projection", "init-vault-id"])?, 0);
    fs::create_dir(root.join("work-items"))?;
    fs::write(root.join(WORK_ITEM), NATIVE)?;
    let mixed = report(0)?;
    assert_eq!(mixed["complete"], true);
    assert_eq!(
        mixed["documents"],
        json!(["projects/demo/project.md", WORK_ITEM])
    );
    assert_eq!(mixed["unsupported"], json!([]));
    assert_exit(&invoke(&["validate"])?, 0);
    let snapshot = home.path().join("snapshot");
    let export = invoke(&[
        "projection",
        "export",
        "--output",
        snapshot.to_str().unwrap(),
    ])?;
    assert_exit(&export, 1);
    assert!(!snapshot.exists());
    assert_eq!(fs::read_to_string(root.join(WORK_ITEM))?, NATIVE);

    fs::write(
        root.join(WORK_ITEM),
        NATIVE.replace("work-item/v2", "work-item/v99"),
    )?;
    assert_eq!(report(1)?["complete"], false);
    assert_exit(&invoke(&["validate"])?, 1);
    fs::remove_file(root.join(WORK_ITEM))?;
    fs::create_dir(root.join("inbox"))?;
    fs::write(root.join("inbox/.broken.md"), "broken")?;
    let broken = report(1)?;
    assert_eq!(broken["complete"], false);
    assert!(
        broken["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error.as_str().unwrap().contains(".broken.md"))
    );
    Ok(())
}

#[test]
fn migration_preview_reports_occupied_targets_without_writing_the_vault() -> Result<()> {
    const TASK: &str = "---\nschema: mcbtodo.task/v1\nid: 30000000-0000-4000-8000-000000000003\nproject_id: 10000000-0000-4000-8000-000000000001\n---\n# Plan\n\nKeep my notes.\n";
    let home = tempdir()?;
    let vault = tempdir()?;
    let root = vault.path();
    fs::create_dir_all(root.join("projects/demo/tasks"))?;
    fs::write(root.join("projects/demo/project.md"), PROJECT)?;
    let source = "projects/demo/tasks/source.md";
    fs::write(root.join(source), TASK)?;
    let preview = || -> Result<Value> {
        let output = cli(home.path())
            .arg("--vault")
            .arg(root)
            .args(["vault", "work-item", "migration-preview", "--json"])
            .output()?;
        assert_exit(&output, 0);
        Ok(serde_json::from_slice(&output.stdout)?)
    };

    let clean = preview()?;
    assert_eq!(clean["blocked"], false);
    assert_eq!(clean["summary"]["previewable"], 1);
    let item = &clean["items"][0];
    assert_eq!(item["source"]["path"], source);
    assert_eq!(item["proposed"]["schema"], "mcbtodo.work-item/v2");
    assert_eq!(item["proposed"]["path"], WORK_ITEM);
    assert_eq!(item["proposed"]["markdown"], "# Plan\n\nKeep my notes.\n");
    assert!(!root.join("work-items").exists());

    fs::create_dir(root.join("work-items"))?;
    fs::write(root.join(WORK_ITEM), NATIVE)?;
    let blocked = preview()?;
    assert_eq!(blocked["blocked"], true);
    assert_eq!(blocked["summary"]["blocked"], 1);
    assert_eq!(blocked["blockers"][0]["paths"], json!([WORK_ITEM]));
    assert_eq!(
        blocked["items"][0]["issues"],
        json!([{"code": "target_path_occupied", "path": WORK_ITEM}])
    );
    assert_eq!(fs::read_to_string(root.join(WORK_ITEM))?, NATIVE);
    assert_eq!(fs::read_to_string(root.join(source))?, TASK);
    assert!(!root.join(".mcbtodo-vault.json").exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn real_completion_events_survive_rehearsal_and_idempotent_retries() -> Result<()> {
    let home = tempdir()?;
    let vault = tempdir()?;
    let root = vault.path();
    let project = "projects/rust-os";
    fs::create_dir_all(root.join(project).join("tasks"))?;
    fs::create_dir(root.join(project).join("units"))?;
    for path in [
        "project.md",
        "tasks/memory.md",
        "units/read-spec.md",
        "units/mapping.md",
        "units/translation.md",
    ] {
        let relative = Path::new(project).join(path);
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/vault")
                .join(&relative),
            root.join(relative),
        )?;
    }
    let invoke = |args: &[&str]| -> Result<Output> {
        let output = cli(home.path())
            .arg("--vault")
            .arg(root)
            .args(args)
            .output()?;
        assert_exit(&output, 0);
        Ok(output)
    };
    invoke(&["projection", "init-vault-id"])?;
    let first = "30000000-0000-4000-8000-000000000002";
    let second = "30000000-0000-4000-8000-000000000003";
    for id in [first, second] {
        invoke(&["vault", "complete", "--unit", id])?;
    }
    let events = || -> Result<Vec<u8>> {
        Ok(invoke(&["vault", "completion-events", "--after", "0"])?.stdout)
    };
    let before = events()?;
    let journal = root.join(".mcbtodo-events.sqlite3");
    let bytes = fs::read(&journal)?;
    let run = || -> Result<Value> {
        Ok(serde_json::from_slice(
            &invoke(&["vault", "work-item", "migration-rehearsal", "--json"])?.stdout,
        )?)
    };
    let result = run()?;
    assert_eq!(run()?, result);
    assert_eq!(result["switched"], true);
    assert_eq!(result["rolled_back"], true);
    assert_eq!(result["verified"]["completions"], 2);
    assert_eq!(result["verified"]["workflow_eligible_completions"], 2);
    let preview = &result["preview"];
    for (index, id) in [first, second].iter().enumerate() {
        let fact = &preview["completion_journal"][index];
        let target = &preview["completion_targets"][index];
        assert_eq!(target["work_item_id"], *id);
        assert_eq!(target["event_id"], fact["event"]["event_id"]);
        assert!(fact["origin_device_id"].is_string());
    }
    assert_eq!(fs::read(journal)?, bytes);
    invoke(&["vault", "complete", "--unit", second])?;
    assert_eq!(events()?, before);
    Ok(())
}

#[cfg(unix)]
#[test]
fn backup_and_restore_preserve_native_v2_and_reject_unknown_schemas_before_publication()
-> Result<()> {
    use sha2::{Digest, Sha256};

    let home = tempdir()?;
    let destination = tempdir()?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .env("HOME", home.path())
            .args(args)
            .output()
    };
    assert_exit(&run(&["init"])?, 0);
    let refused = destination.path().join("refused");
    assert_exit(
        &run(&["--timezone", "UTC", "backup", refused.to_str().unwrap()])?,
        1,
    );
    assert!(!refused.exists());

    let root = home.path().join(".mcbtodo/vault");
    fs::create_dir_all(root.join("work-items"))?;
    fs::write(root.join(WORK_ITEM), NATIVE)?;
    let verified = destination.path().join("verified");
    let archive_v2 = destination.path().join("v2");
    assert_exit(&run(&["backup", archive_v2.to_str().unwrap()])?, 0);
    assert_exit(
        &run(&[
            "restore",
            archive_v2.to_str().unwrap(),
            verified.to_str().unwrap(),
        ])?,
        0,
    );
    assert_eq!(
        fs::read_to_string(verified.join(".mcbtodo/vault").join(WORK_ITEM))?,
        NATIVE
    );

    // A matching byte inventory must not make an unknown schema valid.
    let unknown = NATIVE.replace("work-item/v2", "work-item/v99");
    let archive = destination.path().join("archive");
    let backup = |path: &Path| run(&["backup", path.to_str().unwrap()]);
    assert_exit(&backup(&archive)?, 0);
    let manifest = archive.join("mcbtodo-backup-v2.json");
    let mut files: Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    let relative = format!(".mcbtodo/vault/{WORK_ITEM}");
    let item = archive.join("data").join(&relative);
    fs::write(&item, &unknown)?;
    files[".mcbtodo/vault/work-items"] = json!("directory");
    files[&relative] = json!(hex::encode(Sha256::digest(&unknown)));
    fs::write(&manifest, serde_json::to_vec(&files)?)?;
    let restored = destination.path().join("restored");
    let output = run(&[
        "restore",
        archive.to_str().unwrap(),
        restored.to_str().unwrap(),
    ])?;
    assert_exit(&output, 1);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("validating backup Vault"),
        "{output:?}"
    );
    assert!(!restored.exists());

    fs::write(root.join(WORK_ITEM), &unknown)?;
    let refused = destination.path().join("refused");
    assert_exit(&backup(&refused)?, 1);
    assert!(!refused.exists());
    assert_eq!(fs::read_to_string(root.join(WORK_ITEM))?, unknown);
    Ok(())
}
