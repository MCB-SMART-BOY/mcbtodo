use super::super::DESKTOP;
use super::*;

fn product() -> Product {
    Product {
        root: Default::default(),
        dist: Default::default(),
        version: "1.2.3".into(),
        coordinator: None,
        sha: "a".repeat(40),
        repo: DESKTOP,
    }
}

#[test]
fn a_resume_matches_exactly_one_complete_run_with_its_own_inputs() -> Result<()> {
    let p = product();
    let flow = Workflow {
        product: &p,
        file: "windows-installer.yml",
        branch: "main",
        title: Some("MSIX v1.0.0 + v1.2.3"),
        jobs: 5,
    };
    let run = json!({"id":624,"repository":{"full_name":p.repo},"event":"workflow_dispatch","head_sha":p.sha,"head_branch":"main","path":".github/workflows/windows-installer.yml","display_title":"MSIX v1.0.0 + v1.2.3"});
    let page = |row: &Value| json!({"total_count":1,"workflow_runs":[row]});
    assert_eq!(flow.select(&page(&run))?, Some(624));
    for key in [
        "repository",
        "event",
        "head_sha",
        "head_branch",
        "path",
        "display_title",
    ] {
        let mut other = run.clone();
        other[key] = Value::Null;
        assert!(flow.select(&page(&other))?.is_none());
    }
    assert!(
        flow.select(&json!({"total_count":2,"workflow_runs":[run,run]}))
            .is_err()
    );
    assert!(
        flow.select(&json!({"total_count":2,"workflow_runs":[run]}))
            .is_err()
    );
    Ok(())
}

#[test]
fn only_desktop_main_must_skip_publication() -> Result<()> {
    let p = product();
    let main = Workflow {
        product: &p,
        file: "ci.yml",
        branch: "main",
        title: None,
        jobs: 2,
    };
    let tag = Workflow {
        branch: "v1.2.3",
        ..main
    };
    let mut jobs = json!({"total_count":2,"jobs":[{"name":"linux","conclusion":"success"},{"name":"publish","conclusion":"skipped"}]});
    main.accept_jobs(&jobs)?;
    assert!(tag.accept_jobs(&jobs).is_err());
    jobs["jobs"][1]["conclusion"] = json!("success");
    assert!(main.accept_jobs(&jobs).is_err());
    tag.accept_jobs(&jobs)?;
    jobs["jobs"][1]["name"] = json!("linux");
    assert!(tag.accept_jobs(&jobs).is_err());
    jobs["total_count"] = json!(3);
    assert!(main.accept_jobs(&jobs).is_err());
    Ok(())
}
