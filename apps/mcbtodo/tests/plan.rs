use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

use anyhow::Result;
use mcbtodo_vault::Vault;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::{TempDir, tempdir};

const READ: &str = "30000000-0000-4000-8000-000000000001";
const BUILD: &str = "30000000-0000-4000-8000-000000000002";
const READ_PATH: &str = "projects/demo/units/read-spec.md";
const BUILD_PATH: &str = "projects/demo/units/implement.md";
const PENDING: &str = ".mcbtodo-plan.pending";

fn fixture() -> Result<TempDir> {
    let dir = tempdir()?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
    for name in [
        "projects/demo/project.md",
        "projects/demo/tasks/template.md",
        READ_PATH,
        BUILD_PATH,
    ] {
        let path = dir.path().join("vault").join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::copy(source.join(name), path)?;
    }
    Ok(dir)
}

fn cli(dir: &TempDir, action: &str, input: Option<&Value>) -> Result<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .arg("--vault")
        .arg(dir.path().join("vault"))
        .args(["--timezone", "UTC", "vault", action])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(input)?)?;
    }
    Ok(child.wait_with_output()?)
}

fn success(output: Output) -> Result<Value> {
    assert!(output.status.success(), "{output:?}");
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[test]
fn omitted_deadline_value_rejects_the_entire_request_and_null_clears_it() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path().join("vault");
    let before = Vault::load(&root, chrono_tz::UTC)?;
    let read = digest(&fs::read(root.join(READ_PATH))?);
    let build = digest(&fs::read(root.join(BUILD_PATH))?);
    let mut plan = json!([
        {"id": READ, "expected_revision": read, "changes": [
            {"field": "deadline", "value": {"kind": "date", "value": "2026-12-07"}}
        ]},
        {"id": BUILD, "expected_revision": build, "changes": [{"field": "deadline"}]}
    ]);
    let rejected = cli(&dir, "apply-plan", Some(&plan))?;
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("value"),
        "{rejected:?}"
    );
    assert!(before.has_same_documents(&Vault::load(&root, chrono_tz::UTC)?));
    assert!(!root.join(PENDING).exists());

    let edit = &mut plan.as_array_mut().unwrap()[1];
    edit["changes"][0]["value"] = Value::Null;
    let result = success(cli(&dir, "apply-plan", Some(&json!([edit])))?)?;
    let after = Vault::load(&root, chrono_tz::UTC)?;
    assert_eq!(after.deadline(BUILD.parse()?), Some(None));
    assert_eq!(result["written"], 1);
    assert_eq!(result.get("receipt"), Some(&Value::Null));
    assert_eq!(
        result["revisions"][BUILD],
        digest(&fs::read(root.join(BUILD_PATH))?)
    );
    assert_eq!(digest(&fs::read(root.join(READ_PATH))?), read);
    Ok(())
}

#[cfg(unix)]
#[test]
fn apply_plan_returns_file_digests_and_recovery_finishes_a_partial_edge_reversal() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path().join("vault");
    let first = root.join(READ_PATH);
    let second = root.join(BUILD_PATH);
    let read = digest(&fs::read(&first)?);
    let original = fs::read(&second)?;
    let build = digest(&original);
    let plan = json!([
        {"id": READ, "expected_revision": read, "changes": [{"field": "depends_on", "value": [BUILD]}]},
        {"id": BUILD, "expected_revision": build, "changes": [{"field": "depends_on", "value": []}]},
        {"id": BUILD, "expected_revision": build, "changes": [{"field": "deadline", "value": null}]}
    ]);

    let report = success(cli(&dir, "apply-plan", Some(&plan))?)?;
    let final_view = Vault::load(&root, chrono_tz::UTC)?;
    assert_eq!(
        final_view.task_graph().order(),
        [BUILD.parse::<mcbtodo_domain::Id>()?, READ.parse()?]
    );
    assert_eq!(final_view.deadline(BUILD.parse()?), Some(None));
    let revisions =
        json!({(READ): digest(&fs::read(&first)?), (BUILD): digest(&fs::read(&second)?)});
    assert_eq!(report["written"], 2);
    assert_eq!(report["revisions"], revisions);
    assert_eq!(report["receipt"]["documents"], revisions);
    assert_eq!(
        report["receipt"]["before"],
        json!({(READ):read, (BUILD):build})
    );
    assert_eq!(report["receipt"]["decision_id"].as_str().unwrap().len(), 64);
    assert!(!root.join(PENDING).exists());

    let stale = cli(&dir, "apply-plan", Some(&plan))?;
    assert_eq!(stale.status.code(), Some(1), "{stale:?}");
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("stale revision"),
        "{stale:?}"
    );
    assert!(final_view.has_same_documents(&Vault::load(&root, chrono_tz::UTC)?));
    assert!(!root.join(PENDING).exists());

    // Recreate the on-disk state after just the first replacement. This
    // intermediate graph is cyclic, so recovery must bypass normal loading.
    let intent = json!({"vault_id": null, "entries": [
        {"id": READ, "path": READ_PATH, "before": read, "replacement": {
            "after": revisions[READ], "patch": {"dependencies": [BUILD]}, "staged": ".mcbtodo-plan-first"
        }},
        {"id": BUILD, "path": BUILD_PATH, "before": build, "replacement": {
            "after": revisions[BUILD], "patch": {"dependencies": [], "deadline": null}, "staged": ".mcbtodo-plan-second"
        }}
    ]}).to_string();
    let journal = format!("{}\n{intent}", digest(intent.as_bytes()));
    fs::write(root.join(PENDING), &journal)?;
    let edited = [original.as_slice(), b"\nExternal edit\n"].concat();
    fs::write(&second, &edited)?;
    let conflict = cli(&dir, "recover-plan", None)?;
    assert_eq!(conflict.status.code(), Some(1), "{conflict:?}");
    assert!(
        String::from_utf8_lossy(&conflict.stderr).contains("plan recovery conflict"),
        "{conflict:?}"
    );
    assert_eq!(fs::read(root.join(PENDING))?, journal.as_bytes());
    assert_eq!(fs::read(&second)?, edited);

    fs::write(&second, &original)?;
    assert!(Vault::load(&root, chrono_tz::UTC).is_err());
    assert_eq!(
        success(cli(&dir, "recover-plan", None)?)?,
        json!({"recovered": true, "receipt": {
            "decision_id": digest(intent.as_bytes()), "vault_id":null,
            "before":{(READ):read, (BUILD):build}, "documents":revisions, "events":[]
        }})
    );
    assert!(!root.join(PENDING).exists());
    assert!(final_view.has_same_documents(&Vault::load(&root, chrono_tz::UTC)?));
    assert_eq!(
        success(cli(&dir, "recover-plan", None)?)?,
        json!({"recovered": false, "receipt":null})
    );
    Ok(())
}
