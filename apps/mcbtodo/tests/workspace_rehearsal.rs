#![cfg(unix)]

use anyhow::Result;
use mcbtodo_client::proposal::{self, Operation, Queue};
use mcbtodo_domain::Id;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_storage_sqlite::focus::FocusStore;
use mcbtodo_vault::{CompleteWorkUnit, Vault, VaultStore};
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn pending_proposals_block_only_the_scratch_switch_and_preserve_the_snapshot() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let project = paths.vault_root().join("projects/rust-os");
    fs::create_dir_all(&project)?;
    fs::write(
        project.join("project.md"),
        include_str!("../../../tests/fixtures/vault/projects/rust-os/project.md"),
    )?;
    fs::create_dir(project.join("tasks"))?;
    fs::create_dir(project.join("units"))?;
    fs::write(
        project.join("tasks/memory.md"),
        include_str!("../../../tests/fixtures/vault/projects/rust-os/tasks/memory.md"),
    )?;
    fs::write(
        project.join("units/read-spec.md"),
        include_str!("../../../tests/fixtures/vault/projects/rust-os/units/read-spec.md")
            .replace("completed", "todo"),
    )?;
    let unit = Id::from_u128(0x30000000000040008000000000000001);
    let vault = Vault::load(&paths.vault_root(), chrono_tz::UTC)?;
    VaultStore::new(paths.vault_root(), chrono_tz::UTC).complete_work_unit(CompleteWorkUnit {
        id: unit,
        expected_revision: vault.revision(unit).unwrap().clone(),
    })?;
    drop(FocusStore::open(&paths.focus_database_path())?);
    let id = proposal::submit(
        &paths.vault_root(),
        chrono_tz::UTC,
        &paths,
        Operation::CaptureTask {
            project_id: Id::from_u128(0x10000000000040008000000000000001),
            title: "Pending capture".into(),
            body: String::new(),
        },
        None,
    )?
    .proposal_id;
    let queue = Queue::open(&paths.vault_root(), chrono_tz::UTC, &paths)?;
    for pending in [true, false] {
        if !pending {
            queue.reject(id)?;
        }
        let staged = tempfile::tempdir()?;
        let bundle = staged.path().join("bundle");
        let backup = Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .env("HOME", home.path())
            .arg("backup")
            .arg(&bundle)
            .output()?;
        assert!(backup.status.success(), "{backup:?}");
        let copy = WorkspacePaths::from_home(bundle.join("data"));
        let focus = copy.focus_database_path();
        let journal = copy.vault_root().join(".mcbtodo-events.sqlite3");
        let proposal = copy.proposals_dir().join(format!("{id}.json"));
        let bytes =
            || -> Result<_> { Ok((fs::read(&proposal)?, fs::read(&focus)?, fs::read(&journal)?)) };
        let before = bytes()?;
        let output = Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .env("HOME", home.path())
            .arg("--vault")
            .arg(copy.vault_root())
            .args([
                "--timezone",
                "UTC",
                "vault",
                "work-item",
                "migration-rehearsal",
                "--json",
                "--workspace-snapshot",
            ])
            .arg(copy.state_dir())
            .output()?;
        assert_eq!(output.status.code(), Some(i32::from(pending)), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(report["blocked"], pending);
        assert_eq!(report["switched"], !pending);
        assert_eq!(report["rolled_back"], !pending);
        assert_eq!(report["workspace_audit"]["proposals"], 1);
        assert_eq!(
            report["workspace_audit"]["unverified"],
            json!(["workflow.sqlite3", "workflows/revisions"])
        );
        if pending {
            assert!(
                report["workspace_audit"]["blockers"][0]
                    .as_str()
                    .unwrap()
                    .contains(&id.to_string())
            );
        } else {
            assert_eq!(report["verified"]["work_items"], 2);
            assert_eq!(report["verified"]["completions"], 1);
        }
        assert!(before == bytes()?);
        assert!(!copy.proposals_dir().join(".lock").exists());
        assert!(!copy.vault_root().join(".mcbtodo-vault.lock").exists());
    }
    Ok(())
}
