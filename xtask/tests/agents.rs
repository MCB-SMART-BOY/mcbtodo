use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use sha2::{Digest, Sha256};

fn xtask(root: &Path, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    command
        .current_dir(root)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("PATH", home);
    command
}

fn agent(root: &Path, home: &Path) -> Command {
    let mut command = xtask(root, home);
    command.arg("agent");
    command
}

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn validation_fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let agents = root.join(".agents");
    fs::create_dir_all(root.join("xtask")).unwrap();
    fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(root.join("xtask/Cargo.toml"), "[package]\n").unwrap();
    fs::write(root.join("AGENTS.md"), "# Repository instructions\n").unwrap();
    let mut index = String::new();
    for (id, path) in [
        ("base", "instructions.md"),
        ("context", "context/index.md"),
        ("handoff", "protocols/collaboration.md"),
        ("test", "harness/test.md"),
        ("generic", "harness/generic.md"),
        ("develop", "workflows/develop.md"),
        ("review", "workflows/review.md"),
        ("implementer", "roles/implementer.md"),
        ("reviewer", "roles/reviewer.md"),
        ("test-skill", "skills/test-skill/SKILL.md"),
    ] {
        let file = agents.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let doc = if id == "test-skill" {
            "---\nname: test-skill\ndescription: Rehearsal\n---\n# Test skill\n".to_owned()
        } else {
            format!("# {path}\n")
        };
        fs::write(file, doc).unwrap();
        index.push_str(&format!("[`{id}`]({path})\n"));
    }
    fs::write(agents.join("README.md"), index).unwrap();
    fs::write(
        agents.join("registry.toml"),
        r#"
auto_order = ["test"]
default_workflow = "develop"
roles = ["implementer", "reviewer"]
skills = ["test-skill"]
[harnesses.test]
executable = "test-client"
args = ["--prompt"]
[harnesses.generic]
[workflows]
develop = { role = "implementer", skill = "test-skill" }
review = { role = "reviewer" }
"#,
    )
    .unwrap();
    temp
}

fn replace(path: &Path, from: &str, to: &str) {
    let original = fs::read_to_string(path).unwrap();
    assert!(original.contains(from), "missing fixture text {from}");
    fs::write(path, original.replace(from, to)).unwrap();
}

fn refused(output: Output, expected: &str) {
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains(expected), "{message}");
}

fn prepare(root: &Path, home: &Path, args: &[&str]) -> String {
    let path = stdout(
        agent(root, home)
            .arg("prepare")
            .args(args)
            .output()
            .unwrap(),
    );
    fs::read_to_string(path.trim_end()).unwrap()
}

fn validate_registry(root: &Path) -> Output {
    agent(root, root).arg("validate").output().unwrap()
}

#[cfg(windows)]
#[test]
fn prepare_auto_detects_a_windows_executable_on_path() {
    let fixture = validation_fixture();
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join("test-client.cmd"), "").unwrap();
    let prepare = || {
        let prepared = stdout(
            agent(fixture.path(), home.path())
                .arg("prepare")
                .output()
                .unwrap(),
        );
        fs::read_to_string(prepared.trim_end()).unwrap()
    };
    assert!(prepare().contains("# harness/generic.md"));
    fs::copy(
        env!("CARGO_BIN_EXE_xtask"),
        home.path().join("test-client.exe"),
    )
    .unwrap();
    assert!(prepare().contains("# harness/test.md"));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn linux_tasks_report_unsupported_before_creating_outputs() {
    let fixture = validation_fixture();
    let home = tempfile::tempdir().unwrap();
    for (args, message) in [
        (
            &["smoke", "--sandbox"][..],
            "workspace smoke requires Linux",
        ),
        (
            &["smoke-systemd"],
            "smoke-systemd requires a Linux user manager",
        ),
        (&["linux-dist", "--check"], "unrecognized subcommand"),
        (
            &["workflow-example"],
            "the sandbox workflow example requires Linux",
        ),
    ] {
        let result = xtask(fixture.path(), home.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{stderr}");
    }
    assert!(!fixture.path().join("target").exists());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn actual_routes_load_only_the_selected_local_components() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let read = |path: &str| fs::read_to_string(root.join(path)).unwrap();
    let registry = read(".agents/registry.toml")
        .parse::<toml::Table>()
        .unwrap();
    let harnesses = registry["harnesses"].as_table().unwrap();
    let workflows = registry["workflows"].as_table().unwrap();
    let env = tempfile::tempdir().unwrap();
    let list = stdout(agent(root, env.path()).arg("list").output().unwrap());
    assert_eq!(list.lines().count(), workflows.len() + 1);
    assert_eq!(
        stdout(agent(root, env.path()).arg("validate").output().unwrap()),
        "agent registry valid\n"
    );
    assert!(!env.path().join(".mcbtodo").exists());

    for (workflow, route) in workflows {
        let role = route["role"].as_str().unwrap();
        let skill = route.get("skill").and_then(|s| s.as_str());
        assert!(
            list.lines()
                .any(|row| row == format!("{workflow}\t{role}\t{}", skill.unwrap_or("-")))
        );
        for harness in harnesses.keys() {
            let home = tempfile::tempdir().unwrap();
            let context = prepare(
                root,
                home.path(),
                &["--harness", harness, "--workflow", workflow],
            );
            let mut expected = vec![
                read("AGENTS.md"),
                read(".agents/instructions.md"),
                read(&format!(".agents/harness/{harness}.md")),
                read(&format!(".agents/roles/{role}.md")),
                read(&format!(".agents/workflows/{workflow}.md")),
            ];
            if let Some(skill) = skill {
                expected.push(read(&format!(".agents/skills/{skill}/SKILL.md")));
            }
            assert_eq!(context, expected.join("\n\n"));
        }
    }
}

#[test]
fn prepare_defaults_to_local_generic_and_repairs_corrupt_cache() {
    let temp = validation_fixture();
    let root = temp.path();
    let prepared = || stdout(agent(root, root).arg("prepare").output().unwrap());
    let first = prepared();
    let path = Path::new(first.trim_end());
    let context = fs::read_to_string(path).unwrap();
    assert!(context.contains("# harness/generic.md"));
    assert!(context.contains("# roles/implementer.md"));
    assert!(context.contains("# workflows/develop.md"));
    assert_eq!(context.matches("# Test skill").count(), 1);
    assert_eq!(
        path.file_stem().unwrap().to_str().unwrap(),
        hex::encode(Sha256::digest(context.as_bytes()))
    );
    fs::write(path, "corruption").unwrap();
    assert_eq!(prepared(), first);
    assert_eq!(fs::read_to_string(path).unwrap(), context);
    assert_eq!(prepare(root, root, &["--skill", "test-skill"]), context);
    let review = prepare(
        root,
        root,
        &[
            "--workflow",
            "review",
            "--skill",
            "test-skill",
            "--skill",
            "test-skill",
        ],
    );
    assert!(review.contains("# roles/reviewer.md"));
    assert_eq!(review.matches("# Test skill").count(), 1);
}

#[test]
fn missing_unselected_skill_does_not_enter_review_but_fails_full_validation() {
    let temp = validation_fixture();
    let root = temp.path();
    fs::remove_file(root.join(".agents/skills/test-skill/SKILL.md")).unwrap();
    let review = prepare(root, root, &["--workflow", "review"]);
    assert!(!review.contains("# Test skill"));
    refused(validate_registry(root), "SKILL.md");
    refused(
        agent(root, root).arg("prepare").output().unwrap(),
        "SKILL.md",
    );
}

#[test]
fn identifiers_are_registered_local_choices_and_never_input_paths() {
    let temp = validation_fixture();
    let root = temp.path();
    for (flag, name, reason) in [
        ("--skill", "../outside", "unknown skill"),
        ("--skill", "https://example.invalid/test", "unknown skill"),
        ("--workflow", "undeclared", "unknown agent workflow"),
        ("--harness", "fake", "unknown agent harness"),
    ] {
        refused(
            agent(root, root)
                .args(["prepare", flag, name])
                .output()
                .unwrap(),
            reason,
        );
    }
    assert!(!root.join(".mcbtodo").exists());
}

#[test]
fn reject_registry_and_index_drift() {
    for (file, from, to, reason) in [
        (
            "registry.toml",
            "default_workflow = \"develop\"",
            "default_workflow = \"missing\"",
            "default workflow",
        ),
        (
            "registry.toml",
            "[harnesses.generic]",
            "",
            "generic fallback",
        ),
        (
            "registry.toml",
            "auto_order = [\"test\"]",
            "auto_order = [\"test\", \"test\"]",
            "duplicate harness",
        ),
        (
            "registry.toml",
            "auto_order = [\"test\"]",
            "auto_order = [\"other\"]",
            "unregistered harness",
        ),
        (
            "registry.toml",
            "role = \"reviewer\"",
            "role = \"missing\"",
            "unknown role",
        ),
        (
            "registry.toml",
            "skill = \"test-skill\"",
            "skill = \"other\"",
            "unknown skill",
        ),
        (
            "registry.toml",
            "roles = [",
            "roles = [\"../escape\", ",
            "invalid role",
        ),
        (
            "registry.toml",
            "role = \"reviewer\"",
            "role = \"reviewer\", url = \"https://bad.invalid/new.md\"",
            "unknown field",
        ),
        (
            "README.md",
            "(workflows/review.md)",
            "(workflows/develop.md)",
            "stale",
        ),
        (
            "skills/test-skill/SKILL.md",
            "name: test-skill",
            "name: other",
            "invalid skill",
        ),
        (
            "skills/test-skill/SKILL.md",
            "description: Rehearsal",
            "description: ",
            "invalid skill",
        ),
    ] {
        let temp = validation_fixture();
        let root = temp.path();
        replace(&root.join(".agents").join(file), from, to);
        refused(validate_registry(root), reason);
        assert!(!root.join(".mcbtodo").exists());
    }
}

#[test]
fn reject_unregistered_source_and_invalid_entrypoint() {
    let temp = validation_fixture();
    let root = temp.path();
    let stray = root.join(".agents/workflows/unused.md");
    fs::write(&stray, "# Unregistered").unwrap();
    refused(validate_registry(root), "unregistered workflows");
    fs::remove_file(stray).unwrap();
    let path = root.join("AGENTS.md");
    fs::remove_file(&path).unwrap();
    refused(validate_registry(root), "AGENTS.md");
    fs::write(&path, [0xff]).unwrap();
    refused(validate_registry(root), "UTF-8");
    fs::write(&path, vec![b'a'; 128 * 1024 + 1]).unwrap();
    refused(validate_registry(root), "too large");
}

#[test]
#[cfg(unix)]
fn reject_source_outside_the_agent_tree_before_writing_context() {
    let temp = validation_fixture();
    let root = temp.path();
    let file = root.join(".agents/roles/reviewer.md");
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(root.join("AGENTS.md"), file).unwrap();
    refused(validate_registry(root), "escapes");
    refused(
        agent(root, root)
            .args(["prepare", "--workflow", "review"])
            .output()
            .unwrap(),
        "escapes",
    );
    assert!(!root.join(".mcbtodo").exists());
}

#[test]
#[cfg(unix)]
fn launch_from_member_delivers_one_prompt_and_uses_a_file_for_large_contexts() {
    let temp = validation_fixture();
    let root = temp.path();
    let member = root.join("xtask");
    let task = "--task\nwith a second line";
    let call = || {
        agent(&member, root)
            .env("MCBTODO_WORKFLOW", "develop")
            .args([
                "run",
                "--harness",
                "test",
                "--workflow",
                "review",
                "--",
                task,
            ])
            .output()
            .unwrap()
    };
    refused(call(), "was not found on PATH");
    assert!(!root.join(".mcbtodo").exists());
    let fixture = root.join("test_client.rs");
    fs::write(
        &fixture,
        r#"
        fn main() {
            let args: Vec<_> = std::env::args().collect();
            assert_eq!(args.len(),3);
            assert_eq!(args[1],"--prompt");
            assert_eq!(std::env::var("MCBTODO_HARNESS").unwrap(),"test");
            assert_eq!(std::env::var("MCBTODO_WORKFLOW").unwrap(),"review");
            assert!(std::path::Path::new(".agents/registry.toml").is_file());
            print!("{}",args[2]);
        }
    "#,
    )
    .unwrap();
    assert!(
        Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg(&fixture)
            .arg("-o")
            .arg(root.join("test-client"))
            .status()
            .unwrap()
            .success()
    );
    let prompt = stdout(call());
    assert!(prompt.contains("# roles/reviewer.md"));
    assert!(!prompt.contains("# Test skill"));
    assert!(prompt.ends_with(task));
    assert!(!root.join(".mcbtodo").exists());

    let long = "long review\n".repeat(10600);
    fs::write(root.join(".agents/workflows/review.md"), &long).unwrap();
    let prompt = stdout(call());
    let prepared = stdout(
        agent(&member, root)
            .args(["prepare", "--harness", "test", "--workflow", "review"])
            .output()
            .unwrap(),
    );
    assert!(prompt.contains(prepared.trim_end()));
    assert!(prompt.ends_with(task));
    assert!(
        fs::read_to_string(prepared.trim_end())
            .unwrap()
            .ends_with(&long)
    );
}

#[test]
fn review_and_audit_use_read_only_guidance_without_implementation_skills() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let home = tempfile::tempdir().unwrap();
    let reviewer = fs::read_to_string(root.join(".agents/roles/reviewer.md")).unwrap();
    for workflow in ["review", "audit"] {
        let context = prepare(root, home.path(), &["--workflow", workflow]);
        assert!(context.contains(&reviewer));
        assert!(!context.contains("name: mcbtodo-"));
    }
}
