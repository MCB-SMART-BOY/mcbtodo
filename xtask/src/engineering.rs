//! Cargo owns workspace and build paths. Only explicit artifact checks may skip a build.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::path::PathBuf;
use std::{env, path::Path, process::Command};

pub(crate) fn cargo(root: &Path) -> Command {
    let mut c = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    c.current_dir(root);
    c
}

pub(crate) fn run(c: &mut Command) -> Result<()> {
    eprintln!("+ {c:?}");
    let status = c.status().with_context(|| format!("launching {c:?}"))?;
    ensure!(status.success(), "{c:?} exited with {status}");
    Ok(())
}

pub(crate) fn metadata(root: &Path) -> Result<Value> {
    let out = cargo(root)
        .args(["metadata", "--format-version", "1", "--locked", "--no-deps"])
        .output()?;
    ensure!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}

#[cfg(target_os = "linux")]
pub(crate) fn target(root: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(
        metadata(root)?["target_directory"]
            .as_str()
            .context("missing Cargo target_directory")?,
    ))
}

pub(crate) fn sources(root: &Path) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored",
            "--",
            "tests/fixtures/vault",
            "tests/fixtures/projection-vault",
            "docs/contracts/vectors/valid/complete-snapshot",
        ])
        .output()?;
    ensure!(out.status.success(), "cannot inspect Vault fixture sources");
    Ok(out.stdout)
}
pub(crate) enum Profile {
    Quick,
    Verify,
    Ci,
}

pub(crate) fn verify(root: &Path, profile: Profile) -> Result<()> {
    crate::agents::validate(root)?;
    if matches!(profile, Profile::Ci) {
        ensure!(
            sources(root)?.is_empty(),
            "expected clean source fixtures before CI"
        );
    }
    #[cfg(any(windows, target_os = "macos"))]
    if matches!(profile, Profile::Ci | Profile::Verify) {
        return portable_clients(root);
    }
    run(cargo(root).args(["fmt", "--all", "--", "--check"]))?;
    if matches!(profile, Profile::Quick) {
        for args in [
            &[
                "-p",
                "mcbtodo-xtask",
                "--bin",
                "xtask",
                "--test",
                "dependency_boundary",
                "--test",
                "engineering",
                "--test",
                "agents",
            ][..],
            &[
                "-p",
                "mcbtodo-application",
                "--test",
                "vault_stages",
                "--test",
                "workspace_contracts",
                "--test",
                "daily_edit",
            ],
            &["-p", "mcbtodo-meros-adapter", "--lib"],
        ] {
            run(cargo(root).args(["test", "--locked"]).args(args))?;
        }
        #[cfg(unix)]
        run(cargo(root).args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-domain",
            "-p",
            "mcbtodo-storage-sqlite",
            "-p",
            "mcbtodo-vault",
            "--lib",
            "workspace::",
        ]))?;
        #[cfg(unix)]
        run(cargo(root).args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-application",
            "--lib",
            "workspace::",
        ]))?;
        #[cfg(target_os = "linux")]
        run(cargo(root).args([
            "test",
            "--locked",
            "-p",
            "mcbtodo-application",
            "--test",
            "completion",
        ]))?;
        return Ok(());
    }
    run(cargo(root).args([
        "clippy",
        "--locked",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]))?;
    let mut tests = cargo(root);
    #[cfg(target_os = "linux")]
    tests.env("MCBTODO_TEST_CORE", build(root, false)?.join("mcbtodo"));
    if matches!(profile, Profile::Ci) && cfg!(target_os = "linux") {
        tests.env("MCBTODO_REQUIRE_SANDBOX", "1");
    }
    run(tests.args(["test", "--locked", "--workspace"]))?;
    #[cfg(not(target_os = "linux"))]
    validate_example(root)?;
    #[cfg(target_os = "linux")]
    {
        let bin = build(root, false)?;
        let before = fingerprints(&bin)?;
        run(Command::new(bin.join("mcbtodo"))
            .current_dir(root)
            .args(EXAMPLE))?;
        paired_core(root, &bin)?;
        crate::journeys::resident(&bin)?;
        crate::journeys::sdk(root, &bin)?;
        if matches!(profile, Profile::Ci) {
            let runtime = bin.canonicalize()?;
            run(sdk_tests(root, &runtime).args([
                "--test",
                "team_access",
                "--test",
                "background_recovery",
                "--test",
                "question_delivery",
                "--",
                "--ignored",
            ]))?;
            installed_projects(root, &runtime)?;
            let minimal = target(root)?.join("minimal");
            let mut compile = cargo(root);
            compile
                .args(["build", "--no-default-features", "--target-dir"])
                .arg(&minimal);
            let minimal_bin = build_programs(compile)?;
            run(cargo(root)
                .args([
                    "test",
                    "--locked",
                    "-p",
                    "mcbtodo-daemon",
                    "--no-default-features",
                    "--target-dir",
                ])
                .arg(&minimal)
                .env("MCBTODO_TEST_CORE", minimal_bin.join("mcbtodo")))?;
            ensure!(
                before == fingerprints(&bin)?,
                "minimal tests changed the standard binaries"
            );
            crate::journeys::daily(&bin)?;
            crate::journeys::replay::current(root, &bin)?;
            crate::journeys::mcp(&bin, None)?;
        }
    }
    #[cfg(not(target_os = "linux"))]
    eprintln!("Skipping Linux daemon scenarios on this platform");
    if matches!(profile, Profile::Ci) {
        ensure!(sources(root)?.is_empty(), "CI modified source fixtures");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) const PROGRAMS: [&str; 1] = ["mcbtodo"];

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn digest(file: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut input =
        std::fs::File::open(file).with_context(|| format!("reading {}", file.display()))?;
    use std::io::Read;
    let mut buf = [0u8; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(target_os = "linux")]
pub(crate) fn fingerprints(dir: &Path) -> Result<Vec<String>> {
    use std::os::unix::fs::PermissionsExt;
    PROGRAMS
        .iter()
        .map(|name| {
            let file = dir.join(name);
            ensure!(
                file.is_file() && file.metadata()?.permissions().mode() & 0o111 != 0,
                "missing executable {}",
                file.display()
            );
            let hash = digest(&file)?;
            eprintln!("sha256 {hash}  {}", file.display());
            Ok(hash)
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn report(root: &Path) {
    for (tool, args) in [
        ("rustc", &["-Vv"][..]),
        ("git", &["rev-parse", "HEAD"]),
        ("git", &["status", "--porcelain"]),
    ] {
        if let Ok(out) = Command::new(tool).current_dir(root).args(args).output()
            && out.status.success()
        {
            if args[0] == "status" {
                eprintln!("dirty={}", !out.stdout.is_empty());
            } else {
                eprint!("{}", String::from_utf8_lossy(&out.stdout));
            }
        }
    }
}

// Read Cargo's actual executable paths, including an explicit build.target triple.
#[cfg(target_os = "linux")]
pub(crate) fn build(root: &Path, release: bool) -> Result<PathBuf> {
    let mut cmd = cargo(root);
    cmd.arg("build");
    if release {
        cmd.arg("--release");
    }
    build_programs(cmd)
}

// Never install the deliberately aborting daemon over the developer binaries.
#[cfg(target_os = "linux")]
pub(crate) fn effect_programs(root: &Path, explicit: Option<PathBuf>) -> Result<PathBuf> {
    if explicit.is_some() {
        return binaries(root, explicit, false);
    }
    let mut cmd = cargo(root);
    cmd.args([
        "build",
        "--features",
        "mcbtodo/effect-crash-test",
        "--target-dir",
    ])
    .arg(target(root)?.join("effect-crash"));
    let dir = build_programs(cmd)?;
    fingerprints(&dir)?;
    Ok(dir)
}

#[cfg(target_os = "linux")]
fn build_programs(mut cmd: Command) -> Result<PathBuf> {
    cmd.args(["-p", "mcbtodo"]);
    build_named(cmd, &PROGRAMS)
}

/// Require the programs requested from Cargo in a single output directory.
/// Use Cargo's executable paths even with build.target or a custom target-dir.
#[cfg(target_os = "linux")]
pub(crate) fn build_named(cmd: Command, names: &[&str]) -> Result<PathBuf> {
    artifacts(cmd, names, |_| Ok(()))
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn artifacts(
    mut cmd: Command,
    names: &[&str],
    check: impl Fn(&Value) -> Result<()>,
) -> Result<PathBuf> {
    cmd.args(["--locked", "--message-format=json-render-diagnostics"]);
    for program in names {
        cmd.args(["--bin", program]);
    }
    eprintln!("+ {cmd:?}");
    let out = cmd.stderr(std::process::Stdio::inherit()).output()?;
    ensure!(out.status.success(), "building standard binaries failed");
    let mut programs = std::collections::BTreeMap::new();
    for line in out.stdout.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let msg: Value = serde_json::from_slice(line)?;
        check(&msg)?;
        if let (Some(name), Some(path)) =
            (msg["target"]["name"].as_str(), msg["executable"].as_str())
            && names.contains(&name)
        {
            eprintln!("{name} features={}", msg["features"]);
            programs.insert(name.to_owned(), PathBuf::from(path));
        }
    }
    ensure!(
        programs.len() == names.len(),
        "Cargo did not report all requested binaries {names:?}"
    );
    let dir = programs
        .values()
        .next()
        .context("no binaries requested")?
        .parent()
        .context("missing Cargo output directory")?;
    ensure!(
        programs
            .iter()
            .all(|(name, path)| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)) == *path),
        "inconsistent binary locations"
    );
    Ok(dir.to_owned())
}

#[cfg(target_os = "linux")]
pub(crate) fn binaries(root: &Path, path: Option<PathBuf>, release: bool) -> Result<PathBuf> {
    let dir = match path {
        Some(explicit) => {
            eprintln!("checking explicit artifacts; build provenance unknown");
            root.join(explicit).canonicalize()?
        }
        None => build(root, release)?,
    };
    fingerprints(&dir)?;
    Ok(dir)
}

const EXAMPLE: [&str; 5] = [
    "--vault",
    "tests/fixtures/vault",
    "--timezone",
    "Asia/Shanghai",
    "validate",
];

#[cfg(not(target_os = "linux"))]
fn validate_example(root: &Path) -> Result<()> {
    run(cargo(root)
        .args(["run", "--locked", "--bin", "mcbtodo", "--"])
        .args(EXAMPLE))
}

// Check the paired SDK with this exact core in CI and in portable archives.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub(crate) fn paired_core(root: &Path, dir: &Path) -> Result<()> {
    crate::recovery::check(dir)?;
    let bin = dir.canonicalize()?;
    // These attached-owner tests probe the login service on Linux. Its
    // isolated workspace and SDK journeys run separately on that platform.
    #[cfg(any(windows, target_os = "macos"))]
    run(sdk_tests(root, &bin).args(["--test", "desktop_host", "--", "--ignored"]))?;
    let name = "desk::workspace::migration::tests::restore_rejects_changes_after_review_and_keeps_the_original";
    exact_sdk_test(sdk_tests(root, &bin).arg("--lib"), name)
}

#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn sdk_tests(root: &Path, runtime: &Path) -> Command {
    let mut cmd = cargo(root);
    cmd.args(["test", "--locked", "-p", "mcbtodo-client", "--all-features"])
        .env("MCB_RUNTIME_DIR", runtime)
        .env_remove("MCB_VAULT")
        .env_remove("MCB_SESSION");
    cmd
}

// The replay endpoint is local, but these two tests execute installed clients.
// Check each path independently. A broken installation must fail its test.
#[cfg(target_os = "linux")]
fn installed_projects(root: &Path, runtime: &Path) -> Result<()> {
    for (path, name) in [
        ("/usr/bin/codex", "installed_codex"),
        ("/usr/bin/opencode", "installed_opencode"),
    ] {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("Not running {name}: missing {path}");
            }
            Err(e) => return Err(e).with_context(|| format!("checking {path}")),
            Ok(_) => {
                eprintln!("Found {path}: running {name}");
                exact_sdk_test(
                    sdk_tests(root, runtime).args(["--test", "installed_project"]),
                    name,
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn exact_sdk_test(test: &mut Command, name: &str) -> Result<()> {
    // An obsolete --exact filter exits successfully with zero tests.
    let result = test
        .args(["--", "--ignored", "--exact", name])
        .stderr(std::process::Stdio::inherit())
        .output()?;
    let report = String::from_utf8(result.stdout)?;
    print!("{report}");
    ensure!(
        result.status.success()
            && report
                .lines()
                .any(|l| l.starts_with("test result: ok. 1 passed;")),
        "expected {name} to run and pass"
    );
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn portable_clients(root: &Path) -> Result<()> {
    let mut build = cargo(root);
    #[cfg(target_os = "macos")]
    crate::macos::configure(&mut build)?;
    run(cargo(root).args([
        "check",
        "--locked",
        "--tests",
        "-p",
        "mcbtodo",
        "-p",
        "mcbtodo-daemon",
        "-p",
        "mcbtodo-worker",
    ]))?;
    let test = |package: &str, args: &[&str]| {
        run(cargo(root)
            .args(["test", "--locked", "-p", package])
            .args(args))
    };
    test("mcbtodo-xtask", &[])?;
    test("mcbtodo-platform", &["--lib", "--test", "workspace_paths"])?;
    test("mcbtodo-storage-sqlite", &["--lib", "workspace::"])?;
    test("mcbtodo-vault", &["--lib", "workspace::"])?;
    test("mcbtodo-vault", &["--test", "portable"])?;
    test("mcbtodo-application", &["--lib", "workspace::"])?;
    test(
        "mcbtodo-application",
        &[
            "--test",
            "concurrent_views",
            "dropped_runtime_reply_can_be_retried_across_owner_restart",
            "--",
            "--exact",
        ],
    )?;
    build.args(["build", "-p", "mcbtodo"]);
    let bin = artifacts(build, &["mcbtodo"], |_| Ok(()))?;
    #[cfg(target_os = "macos")]
    crate::macos::check_machine(&bin.join("mcbtodo"))?;
    paired_core(root, &bin)?;
    test(
        "mcbtodo-tui",
        &[
            "--lib",
            "--",
            "tui::render::tests::",
            "tui::screen_model::tests::",
            "tui::keymap::tests::",
            "settings",
            "session_palette_override",
        ],
    )?;
    #[cfg(windows)]
    {
        test("mcbtodo", &["--test", "daily"])?;
        test(
            "mcbtodo",
            &[
                "--test",
                "cli",
                "--",
                "windows_unsupported_workspace_operations",
                "portable_sqlite_transfer_uses_the_selected_root",
                "same_documents_drive_calendar_outline_and_dependencies",
                "doctor_reports_unsupported_linux_capabilities",
            ],
        )?;
        test("mcbtodo", &["--lib", "mcp::tests::"])?;
    }
    #[cfg(target_os = "macos")]
    test("mcbtodo", &["--test", "cli", "--test", "daily"])?;
    validate_example(root)?;
    ensure!(
        sources(root)?.is_empty(),
        "native checks modified source fixtures"
    );
    eprintln!("Linux sandbox and daemon scenarios are validated on Linux");
    Ok(())
}
