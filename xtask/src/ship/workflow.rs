//! Exercise the actual credential-free handoff used by Release mcbtodo.
use super::*;
use std::process::Command;

fn workflow() -> Result<Value> {
    Ok(serde_saphyr::from_str(include_str!(
        "../../../.github/workflows/ship.yml"
    ))?)
}

#[test]
fn one_run_plans_before_the_protected_job_and_checks_out_its_desktop_sha() -> Result<()> {
    let spec = workflow()?;
    let inspect = &spec["jobs"]["inspect"];
    let publish = &spec["jobs"]["publish"];
    assert!(inspect.get("environment").is_none());
    assert!(!inspect.to_string().contains("secrets."));
    assert_eq!(publish["needs"], "inspect");
    assert_eq!(publish["environment"], "release");
    assert_eq!(publish["concurrency"]["cancel-in-progress"], false);
    assert!(
        publish["if"]
            .as_str()
            .unwrap()
            .contains("inputs.operation == 'publish'")
    );
    assert_eq!(
        inspect["outputs"]["confirmation"],
        "${{ steps.sources.outputs.confirmation }}"
    );
    assert_eq!(
        inspect["outputs"]["desktop_sha"],
        "${{ steps.sources.outputs.desktop_sha }}"
    );
    let steps = publish["steps"].as_array().unwrap();
    let desktop = steps
        .iter()
        .find(|step| step["with"]["repository"] == DESKTOP)
        .unwrap();
    assert_eq!(
        desktop["with"]["ref"],
        "${{ needs.inspect.outputs.desktop_sha }}"
    );
    let secret_steps: Vec<_> = steps
        .iter()
        .filter(|s| s.to_string().contains("secrets."))
        .collect();
    assert_eq!(secret_steps.len(), 1);
    assert_eq!(
        secret_steps[0]["env"]["CONFIRM"],
        "${{ needs.inspect.outputs.confirmation }}"
    );
    assert_eq!(
        secret_steps[0]["env"]["GH_TOKEN"],
        "${{ secrets.RELEASE_TOKEN }}"
    );
    Ok(())
}

fn checkout(path: &Path) -> Result<String> {
    fs::create_dir(path)?;
    git(path, &["init", "-q"])?;
    publish::identity(path)?;
    let name = path.file_name().unwrap().to_str().unwrap();
    git(path, &["commit", "-qm", name, "--allow-empty"])?;
    git(path, &["rev-parse", "HEAD"])
}

#[test]
fn automatic_confirmation_requires_one_unblocked_plan_matching_both_sources() -> Result<()> {
    let spec = workflow()?;
    let steps = spec["jobs"]["inspect"]["steps"].as_array().unwrap();
    let select = steps.iter().find(|step| step["id"] == "sources").unwrap();
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let core = checkout(&root.join("mcbtodo"))?;
    let desktop = checkout(&root.join("mcbtodo-desktop"))?;
    assert_ne!(core, desktop);
    let original = format!("{core}:{desktop}");
    let confirmation = json!({"stage":"confirmation","data":{"approval":original}}).to_string();
    let select_pair = |report: &str, confirm: &str, coordinator: &str| -> Result<Option<String>> {
        let out = root.join("out");
        fs::write(&out, "")?;
        fs::write(root.join("receipt.jsonl"), report)?;
        let result = Command::new("bash")
            .current_dir(root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GITHUB_SHA", &core)
            .env("RUNNER_TEMP", root)
            .env("GITHUB_OUTPUT", &out)
            .env("GITHUB_STEP_SUMMARY", root.join("summary"))
            .env("CONFIRM", confirm)
            .env("COORDINATOR", coordinator)
            .args(["-ec", select["run"].as_str().unwrap()])
            .output()?;
        let data = fs::read_to_string(out)?;
        if result.status.success() {
            Ok(Some(data))
        } else {
            assert!(data.is_empty());
            Ok(None)
        }
    };
    let expected = format!("confirmation={original}\ndesktop_sha={desktop}\n");
    assert_eq!(select_pair(&confirmation, "", "")?, Some(expected.clone()));
    for invalid in [
        String::new(),
        format!("{confirmation}\n{confirmation}"),
        format!("{confirmation}\n{{\"stage\":\"blocked\"}}"),
        confirmation.replace(&original, &format!("{core}:{}", "a".repeat(40))),
        confirmation.replace(&original, &format!("{}:{desktop}", "b".repeat(40))),
    ] {
        assert!(select_pair(&invalid, "", "")?.is_none());
    }
    git(
        &root.join("mcbtodo-desktop"),
        &["commit", "-qm", "moved", "--allow-empty"],
    )?;
    assert!(select_pair(&confirmation, "", "")?.is_none());
    assert_eq!(select_pair("", &original, "")?, Some(expected));
    let repair = format!("{}:{desktop}", "a".repeat(40));
    assert!(select_pair("", &repair, "")?.is_none());
    assert!(select_pair("", &repair, &core)?.is_some());
    assert!(select_pair("", &format!("{original}\nextra=x"), "")?.is_none());
    assert!(select_pair(&confirmation, "", &core)?.is_none());
    Ok(())
}
