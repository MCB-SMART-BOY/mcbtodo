#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use std::{
    env,
    fs::File,
    io,
    mem::MaybeUninit,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use mcbtodo_application::workspace::Workspace;
use mcbtodo_client::desk::{
    Desk,
    workspace::{SetupIssue, Target},
};
use mcbtodo_platform::{WorkspacePaths, private_file::open_private_file};
use rustix::fs::{Mode, OFlags, fcntl_setfl, inotify};

const CORE: &str = env!("CARGO_BIN_EXE_mcbtodo");

fn serve(paths: &WorkspacePaths) -> Command {
    let mut cmd = Command::new(CORE);
    cmd.env_clear()
        .env("HOME", paths.home_dir())
        .args(["serve", "--vault"])
        .arg(paths.vault_root());
    cmd
}

#[test]
fn attached_requires_a_control_pipe_before_claiming_the_workspace() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    Workspace::create(&paths.vault_root(), "test")?;
    let (reader, writer) = io::pipe()?;
    fcntl_setfl(&reader, OFlags::NONBLOCK)?;
    let fifo = home.path().join("named");
    rustix::fs::mkfifoat(rustix::fs::CWD, &fifo, Mode::RUSR | Mode::WUSR)?;
    let named = rustix::fs::open(&fifo, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty())?;
    fcntl_setfl(&named, OFlags::RDONLY)?;
    for stdin in [
        Stdio::null(),
        tempfile::tempfile()?.into(),
        writer.into(),
        reader.into(),
        named.into(),
    ] {
        let out = serve(&paths).arg("--attached").stdin(stdin).output()?;
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        ensure!(String::from_utf8(out.stderr)?.contains("control pipe"));
        ensure!(!paths.state_dir().exists());
    }
    Ok(())
}

fn busy(paths: &WorkspacePaths) -> Result<File> {
    Workspace::create(&paths.vault_root(), "test")?;
    paths.prepare_state()?;
    let lock = open_private_file(&paths.daemon_lock_path())?;
    lock.try_lock()?;
    Ok(lock)
}

#[test]
fn only_an_attached_state_lock_loser_signals_contention() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let lock = busy(&paths)?;
    let attached = || {
        serve(&paths)
            .arg("--attached")
            .stdin(Stdio::piped())
            .output()
    };
    let out = attached()?;
    assert_eq!(out.status.code(), Some(75), "{out:?}");
    assert_eq!(serve(&paths).output()?.status.code(), Some(1));
    let fresh = home.path().join("fresh");
    let init = Command::new(CORE)
        .env_clear()
        .env("HOME", home.path())
        .arg("--vault")
        .arg(&fresh)
        .args(["workspace", "init", "Busy"])
        .output()?;
    assert_eq!(init.status.code(), Some(69), "{init:?}");
    assert!(!fresh.exists());
    drop(lock);
    // A local writer holds the root, but it will never publish a socket.
    let _offline_owner = Workspace::open(&paths.vault_root())?;
    assert_eq!(attached()?.status.code(), Some(69));
    ensure!(!paths.socket_path().exists());
    Ok(())
}

#[test]
fn an_offline_owner_is_reported_by_the_desktop_without_waiting_for_a_listener() -> Result<()> {
    const FIXTURE: &str = "MCBTODO_TEST_OFFLINE_OWNER";
    if env::var_os(FIXTURE).is_some() {
        let paths = WorkspacePaths::discover()?;
        let target = Target::discover(&paths, Some(&paths.vault_root()))?;
        let (_, result) = target.connect(&paths, Some(chrono_tz::UTC), None, "New workspace");
        let error = result
            .err()
            .ok_or_else(|| anyhow::anyhow!("unexpected connection"))?;
        ensure!(
            SetupIssue::classify(&error) == Some(SetupIssue::OwnerBusy),
            "{error:#}"
        );
        return Ok(());
    }

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let _owner = Workspace::create(&paths.vault_root(), "offline")?;
    let out = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "an_offline_owner_is_reported_by_the_desktop_without_waiting_for_a_listener",
        ])
        .env_clear()
        .env("HOME", home.path())
        .env("MCB_RUNTIME_DIR", Path::new(CORE).parent().unwrap())
        .env(FIXTURE, "1")
        .output()?;
    ensure!(out.status.success(), "{out:?}");
    ensure!(!paths.socket_path().exists());
    Ok(())
}

#[test]
fn selected_home_owns_initialization_and_attached_service() -> Result<()> {
    const FIXTURE: &str = "MCBTODO_TEST_EXPLICIT_HOME";
    if let Some(selected) = env::var_os(FIXTURE) {
        let parent = WorkspacePaths::discover()?;
        let paths = WorkspacePaths::from_home(selected.into());
        let unit = paths
            .home_dir()
            .join(".config/systemd/user/mcbtodo-daemon.service");
        std::fs::create_dir_all(unit.parent().unwrap())?;
        std::os::unix::fs::symlink("/dev/null", &unit)?;
        let target = Target::discover(&paths, None)?;
        let (target, blocked) = target.connect(&paths, Some(chrono_tz::UTC), None, "New workspace");
        ensure!(blocked.is_err() && !paths.data_dir().exists() && !parent.data_dir().exists());
        std::fs::remove_file(unit)?;
        let (ready, desk) = target.connect(&paths, Some(chrono_tz::UTC), None, "New workspace");
        let desk = desk?;
        ensure!(ready.root == paths.vault_root());
        ensure!(paths.socket_path().exists() && paths.daemon_lock_path().exists());
        ensure!(mcbtodo_platform::workspace::location::has_selection(
            &paths
        )?);
        ensure!(!parent.data_dir().exists());
        drop(desk);
        ensure!(!paths.socket_path().exists());
        return Ok(());
    }

    let parent = tempfile::tempdir()?;
    let selected = tempfile::tempdir()?;
    // A different HOME must not redirect either initialization or service
    // startup into the caller's runtime directory.
    let out = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "selected_home_owns_initialization_and_attached_service",
        ])
        .env_clear()
        .env("HOME", parent.path())
        .env("MCB_RUNTIME_DIR", Path::new(CORE).parent().unwrap())
        .env(FIXTURE, selected.path())
        .output()?;
    ensure!(out.status.success(), "{out:?}");
    ensure!(parent.path().read_dir()?.next().is_none());
    Ok(())
}

#[test]
fn interactive_loser_waits_for_a_slow_owner() -> Result<()> {
    const FIXTURE: &str = "MCBTODO_TEST_ATTACHMENT";
    if let Some(dir) = env::var_os(FIXTURE) {
        let paths = WorkspacePaths::from_home(dir.into());
        Desk::interactive(&paths, paths.vault_root(), chrono_tz::UTC, None, None)?;
        return Ok(());
    }

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let lock = busy(&paths)?;
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    inotify::add_watch(
        &watch,
        paths.daemon_lock_path(),
        inotify::WatchFlags::CLOSE_WRITE,
    )?;
    let mut client = Command::new(env::current_exe()?)
        .args(["--exact", "interactive_loser_waits_for_a_slow_owner"])
        .env_clear()
        .env("HOME", home.path())
        .env("MCB_RUNTIME_DIR", Path::new(CORE).parent().unwrap())
        .env(FIXTURE, home.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    // Wait for the losing service to close its lock descriptor. Keep the
    // listener unavailable across several client polls after that point.
    let mut buf = [MaybeUninit::uninit(); 128];
    let mut events = inotify::Reader::new(watch, &mut buf);
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Err(error) = events.next() {
        ensure!(error == rustix::io::Errno::WOULDBLOCK, "{error}");
        ensure!(
            client.try_wait()?.is_none() && Instant::now() < deadline,
            "no contender"
        );
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(200));
    drop(lock);
    let mut winner = serve(&paths)
        .arg("--attached")
        .stdin(Stdio::piped())
        .spawn()?;
    let out = client.wait_with_output()?;
    let still_serving = paths.socket_path().exists() && winner.try_wait()?.is_none();
    drop(winner.stdin.take());
    ensure!(winner.wait()?.success());
    ensure!(
        out.status.success(),
        "concurrent client gave up early: {out:?}"
    );
    ensure!(still_serving && !paths.socket_path().exists());
    Ok(())
}

#[test]
fn interactive_start_never_bypasses_a_service_conflict() -> Result<()> {
    const EXPECTED: &str = "MCBTODO_TEST_UNIT_CONFLICT";
    if let Ok(expected) = env::var(EXPECTED) {
        let paths = WorkspacePaths::discover()?;
        let error = Desk::interactive(&paths, paths.vault_root(), chrono_tz::UTC, None, None)
            .err()
            .ok_or_else(|| anyhow::anyhow!("unexpected attached service"))?;
        ensure!(format!("{error:#}").contains(&expected), "{error:#}");
        return Ok(());
    }
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    Workspace::create(&paths.vault_root(), "test")?;
    let directory = home.path().join(".config/systemd/user");
    let unit = directory.join("mcbtodo-daemon.service");
    let drop_in = directory.join("mcbtodo-daemon.service.d/override.conf");
    std::fs::create_dir_all(drop_in.parent().unwrap())?;
    let check = |expected: &str| -> Result<()> {
        let out = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "interactive_start_never_bypasses_a_service_conflict",
            ])
            .env_clear()
            .env("HOME", home.path())
            .env("MCB_RUNTIME_DIR", Path::new(CORE).parent().unwrap())
            .env(EXPECTED, expected)
            .output()?;
        ensure!(out.status.success(), "{out:?}");
        ensure!(!paths.socket_path().exists() && !paths.daemon_lock_path().exists());
        Ok(())
    };
    std::fs::write(&drop_in, "[Service]\nExecStart=/bin/false\n")?;
    check("drop-in")?;
    std::fs::remove_file(drop_in)?;
    std::os::unix::fs::symlink("/dev/null", &unit)?;
    check("masked")?;
    std::fs::remove_file(&unit)?;
    std::fs::write(&unit, "[Service]\nExecStart=/custom/mcbtodo serve\n")?;
    check("already exists")
}
