#![cfg(target_os = "linux")]

use std::{fs, process::Command};

const CORE: &str = env!("CARGO_BIN_EXE_mcbtodo");

#[test]
fn only_the_core_is_needed_for_public_roles() {
    let dir = tempfile::tempdir().unwrap();
    let core = dir.path().join("mcbtodo");
    fs::copy(CORE, &core).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(&core)
            .args(args)
            .env_clear()
            .env("PATH", dir.path())
            .env("HOME", dir.path())
            .output()
            .unwrap()
    };
    for args in [
        &["serve", "--help"][..],
        &["mcp", "serve", "--help"],
        &["service", "install", "--help"],
    ] {
        let result = invoke(args);
        assert!(result.status.success(), "{args:?} {result:?}");
        assert!(
            String::from_utf8_lossy(&result.stdout).contains(&args[..args.len() - 1].join(" "))
        );
    }
    assert!(!invoke(&["serve", "--attached"]).status.success());
    assert!(!invoke(&["serve", "--worker-slots", "0"]).status.success());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn relay_errors_do_not_write_on_the_private_stream() {
    for args in [
        &["--internal-codex-session"][..],
        &["--internal-codex-session", "invalid"],
        &["--internal-codex-session", "1", "--help"],
    ] {
        let result = Command::new(CORE).env_clear().args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(
            result.stdout.is_empty() && result.stderr.is_empty(),
            "{result:?}"
        );
    }
}

#[test]
fn internal_roles_require_an_exact_first_argument() {
    for args in [
        &["--internal-worker", "--help"][..],
        &["--internal-worker-extra"],
        &["--no-input", "--internal-worker"],
    ] {
        let result = Command::new(CORE).env_clear().args(args).output().unwrap();
        assert!(
            !result.status.success() && result.stdout.is_empty(),
            "{result:?}"
        );
    }
    let help = Command::new(CORE).args(["help", "all"]).output().unwrap();
    assert!(help.status.success());
    assert!(!String::from_utf8_lossy(&help.stdout).contains("--internal-"));
}

#[test]
fn delegated_session_cannot_launch_or_install_the_owners_service() {
    let home = tempfile::tempdir().unwrap();
    for args in [&["serve"][..], &["service", "install"]] {
        let result = Command::new(CORE)
            .args(args)
            .env_clear()
            .env("HOME", home.path())
            .env("MCB_SESSION", home.path().join("untrusted"))
            .output()
            .unwrap();
        assert!(!result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("owner"));
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn worker_requires_a_live_supervisor_before_reading_frames() {
    for parent in [None, Some("0")] {
        let mut cmd = Command::new(CORE);
        cmd.env_clear().arg("--internal-worker");
        if let Some(pid) = parent {
            cmd.env("MCBTODO_PARENT_PID", pid);
        }
        let result = cmd.output().unwrap();
        assert!(!result.status.success() && result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("parent"),
            "{result:?}"
        );
    }
}
