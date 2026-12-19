//! Frozen inputs and independent outcomes for the pre-refactor read and migration paths.
use anyhow::{Context, Result};
use chrono_tz::Asia::Shanghai;
use mcbtodo_application::work_query::{QueryContext, ValidatedQuery, query_work_items};
use mcbtodo_vault::Vault;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixtures(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn copy(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = dest.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy(&entry.path(), &path)?;
        } else {
            assert!(kind.is_file());
            fs::copy(entry.path(), &path)?;
        }
    }
    Ok(())
}

#[test]
fn a_scoped_query_excludes_same_keyword_hits_from_other_projects_and_unassigned_items() -> Result<()>
{
    let root = fixtures("phase7-case5");
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
    for (name, expected) in manifest["digests"]["materialized_files_sha256"]
        .as_object()
        .unwrap()
    {
        // Git fixture sources are stored as two incremental trees.
        let path = if let Some(repo) = name.strip_prefix("repos/") {
            let (repo, path) = repo.split_once('/').unwrap();
            let source = root.join("git-sources").join(repo);
            let second = source.join("commit-2").join(path);
            if second.exists() {
                second
            } else {
                source.join("commit-1").join(path)
            }
        } else {
            root.join(name)
        };
        let content = fs::read(&path).with_context(|| path.display().to_string())?;
        assert_eq!(
            hex::encode(Sha256::digest(content)),
            expected.as_str().unwrap(),
            "{name}"
        );
    }
    let temp = tempfile::tempdir()?;
    copy(&root.join("vault"), temp.path())?;
    let vault = Vault::load(temp.path(), Shanghai)?;
    let clock = QueryContext::new(
        Shanghai,
        manifest["frozen_clock"].as_str().unwrap().parse()?,
    )?;
    let text = json!({"op":"text","value":"retry-backoff"});
    let filter = json!({"op":"and","args":[text,{"op":"project","test":{"op":"is","value":manifest["target_project_id"]}}]});
    let mut pages = Vec::new();
    for (expr, key) in [
        (text, "unscoped_retry_backoff_ids"),
        (filter, "project_a_retry_backoff_ids"),
    ] {
        let query =
            ValidatedQuery::from_json(&json!({"version":1,"filter":expr,"limit":50}).to_string())?;
        let page = query_work_items(&vault, &query, clock)?;
        pages.push(String::from_utf8(page.json().to_vec())?);
        let data = page.into_result()?;
        assert!(!data.has_more);
        let mut ids = data
            .groups
            .into_iter()
            .flat_map(|g| g.rows)
            .map(|row| row.id.to_string())
            .collect::<Vec<_>>();
        ids.sort();
        assert_eq!(json!(ids), manifest["query_expectations"][key]);
    }
    let forbidden = manifest["agent_expectations"]["forbidden_egress_substrings"]
        .as_array()
        .unwrap();
    let leaks = |s: &str| {
        forbidden
            .iter()
            .any(|needle| s.contains(needle.as_str().unwrap()))
    };
    assert!(
        leaks(&pages[0]),
        "unfiltered positive control must detect unrelated IDs"
    );
    assert!(!leaks(&pages[1]));
    assert!(!leaks(&fs::read_to_string(
        root.join("agent/agent-job.json")
    )?));
    Ok(())
}

#[test]
fn mixed_input_collision_and_recurrence_have_distinct_migration_outcomes() -> Result<()> {
    let preview = |path: &str| -> Result<Value> {
        let home = tempfile::tempdir()?;
        copy(&fixtures("workitem-phase1").join(path), home.path())?;
        Ok(serde_json::to_value(Vault::preview_work_item_migration(
            home.path(),
            Shanghai,
        )?)?)
    };
    let mixed = preview("vault")?;
    assert_eq!(mixed["summary"]["tasks"], 5);
    assert_eq!(mixed["summary"]["work_units"], 4);
    assert_eq!(mixed["blockers"][0]["code"], "unsupported_work_item_layout");
    let occupied = preview("conflicts/target-path-collision/vault")?;
    assert!(
        occupied["items"][0]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "target_path_occupied")
    );
    let recurring = preview("conflicts/unmappable-recurrence/vault")?;
    assert_eq!(recurring["blocked"], false);
    assert_eq!(
        recurring["items"][0]["proposed"]["fields"]["recurrence"],
        json!({
            "start":"2026-12-01","through":"2027-01-31","frequency":"weekly","interval":1,
            "dst":{"gap":"skip","fold":"earlier"}
        })
    );
    let bad = tempfile::tempdir()?;
    copy(
        &fixtures("workitem-phase1/conflicts/missing-dependency/vault"),
        bad.path(),
    )?;
    assert!(Vault::load(bad.path(), Shanghai).is_err());
    Ok(())
}
