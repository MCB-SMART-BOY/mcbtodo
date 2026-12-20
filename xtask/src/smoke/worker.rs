use super::*;
use std::os::unix::fs::MetadataExt;

pub(super) fn exercise_packaged_worker_rejects_malformed_prepare(bin_dir: &Path) -> Result<()> {
    let home = tempfile::tempdir()?;
    let core = bin_dir.join("mcbtodo");
    let mut child = Command::new(&core)
        .arg("--internal-worker")
        .env_clear()
        .env("HOME", home.path())
        .env("MCBTODO_PARENT_PID", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting packaged Worker at {}", core.display()))?;
    child
        .stdin
        .as_mut()
        .context("packaged Worker stdin is unavailable")?
        .write_all(&[0, 0, 0, 1, b'x'])
        .context("sending malformed Prepare frame to packaged Worker")?;
    drop(child.stdin.take());

    let output = child
        .wait_with_output()
        .context("waiting for packaged Worker to reject malformed Prepare")?;
    ensure!(
        !output.status.success() && output.stdout.is_empty(),
        "packaged Worker accepted malformed Prepare or emitted readiness"
    );
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("reading worker preparation"),
        "packaged Worker rejection did not identify the preparation stage: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

pub(super) fn exercise_worker_failure(temp: &Path, smoke: &Smoke<'_>) -> Result<()> {
    let graph_dir = temp.join("worker-failure");
    fs::create_dir_all(&graph_dir)?;
    // The expected status is only reached inside the minimal Bash namespace.
    // A Nix interpreter must not expose the store (or even its glibc output).
    fs::write(
        graph_dir.join("fail.sh"),
        br#"
        [[ ! -e /home && ! -e /run && ! -e /etc && ! -e /proc && ! -e /usr/bin/env ]] || exit 24
        [[ ! -e /runtime/libsqlite3.so && ! -e /bin/mcbtodo ]] || exit 25
        if [[ -d /nix/store ]]; then
            shopt -s nullglob dotglob
            outputs=(/nix/store/*)
            (( ${#outputs[@]} == 1 )) || exit 26
            children=("${outputs[0]}"/*)
            [[ ${#children[@]} == 1 && ${children[0]} == "${outputs[0]}/lib" ]] || exit 27
            files=("${children[0]}"/*)
            [[ ${#files[@]} == 1 && ${files[0]##*/} == ld-linux-*.so.* && -x ${files[0]} ]] || exit 28
        fi
        exit 23
        "#,
    )?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: packaged-worker-failure
name: Packaged Worker failure
entry: fail
nodes:
  fail: {kind: script, runner: bash, source: fail.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;

    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "fail"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("packaged Worker failure run has no ID")?;
    let failed = smoke.await_run(id, "failed")?;
    ensure!(
        failed["step_count"] == 1,
        "packaged Worker failure was not durably recorded: {failed}"
    );
    let trace = smoke.json(&["workflow", "trace", id, "0"])?;
    ensure!(
        trace["trace"]["node"] == "fail"
            && trace["trace"]["status"] == "failed"
            && trace["trace"]["reason"]
                .as_str()
                .is_some_and(packaged_worker_failure_reason_is_valid),
        "packaged Worker failure trace did not preserve the process failure: {trace}"
    );
    Ok(())
}

pub(super) fn packaged_worker_failure_reason_is_valid(reason: &str) -> bool {
    reason.lines().next() == Some("script exited with exit status: 23")
}

pub(super) fn exercise_supervisor_rejects_malformed_worker(
    temp: &Path,
    bin_dir: &Path,
    root: &Path,
) -> Result<()> {
    let fixture_dir = temp.join("malformed-worker-fixture");
    let home = fixture_dir.join("home");
    fs::create_dir_all(&home)?;
    let pid_file = home.join("worker.pid");
    let smoke = Smoke { bin_dir, home };
    smoke.cli(&["init"])?;
    copy_fixture(
        &root.join("tests/fixtures/vault"),
        &smoke.paths().vault_root(),
    )?;

    let graph_dir = fixture_dir.join("graph");
    fs::create_dir(&graph_dir)?;
    fs::write(graph_dir.join("noop.sh"), b"exit 0\n")?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: malformed-worker-supervision
name: Malformed Worker supervision
entry: run
nodes:
  run: {kind: script, runner: bash, source: noop.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    fs::write(smoke.home.join("delay-ready"), b"")?;
    let mut daemon = start_fixture_daemon(&fixture_dir, &smoke)?;
    smoke.cli(&["workflow", "authorize-script", revision, "run"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("malformed Worker run has no ID")?;
    let pid = wait_for_worker_pid(&pid_file)?;
    // Hold Ready until the CLI completes a timer round trip. A synchronous
    // handshake cannot process those IPC messages before its startup deadline.
    smoke.cli(&["timer", "start"])?;
    smoke.cli(&["timer", "pause"])?;
    let paused = smoke.json(&["timer", "status", "--json"])?;
    ensure!(
        paused["state"] == "paused"
            && smoke.json(&["workflow", "inspect", id])?["state"] == "running",
        "Daemon did not service timer IPC while awaiting Worker Ready"
    );
    fs::write(smoke.home.join("send-readiness"), b"")?;
    let failed = smoke.await_run(id, "failed")?;
    ensure!(
        failed["step_count"] == 0
            && failed["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("Worker failed readiness handshake")),
        "supervisor accepted a malformed Worker readiness frame: {failed}"
    );
    let proc_entry = Path::new("/proc").join(pid.to_string());
    ensure!(
        !proc_entry.exists(),
        "supervisor did not terminate and reap malformed Worker {pid}"
    );
    daemon.stop()?;
    exercise_replaced_core(&fixture_dir, &smoke, revision)
}

// Run an isolated copy of the shipped service. A package upgrade while it
// owns the workspace must fail the next attempt before executing any script.
fn exercise_replaced_core(dir: &Path, smoke: &Smoke<'_>, revision: &str) -> Result<()> {
    let core = dir.join("mcbtodo");
    fs::copy(smoke.bin_dir.join("mcbtodo"), &core)?;
    let mut service = smoke.start_daemon_command(
        Command::new(&core)
            .env_clear()
            .env("HOME", &smoke.home)
            .arg("serve"),
    )?;
    let replacement = dir.join("upgrade");
    fs::copy(&core, &replacement)?;
    fs::rename(replacement, &core)?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"].as_str().context("upgrade run has no ID")?;
    let failed = smoke.await_run(id, "failed")?;
    ensure!(
        failed["step_count"] == 0
            && failed["detail"]
                .as_str()
                .is_some_and(|s| s.contains("cannot verify the running mcbtodo executable")),
        "replaced core should require service restart before a new attempt: {failed}"
    );
    service.stop()
}

pub(super) fn wait_for_worker_pid(pid_file: &Path) -> Result<u32> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match fs::read_to_string(pid_file) {
            Ok(contents) if contents.ends_with('\n') => {
                return contents.trim().parse().context("parsing Worker pid");
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("reading Worker pid"),
        }
        ensure!(Instant::now() < deadline, "Worker did not write its pid");
        thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn exercise_supervisor_rejects_malformed_result(
    temp: &Path,
    bin_dir: &Path,
    root: &Path,
) -> Result<()> {
    let fixture_dir = temp.join("malformed-result-fixture");
    let home = fixture_dir.join("home");
    fs::create_dir_all(&home)?;
    let pid_file = home.join("worker.pid");
    let smoke = Smoke { bin_dir, home };
    smoke.cli(&["init"])?;
    copy_fixture(
        &root.join("tests/fixtures/vault"),
        &smoke.paths().vault_root(),
    )?;

    let graph_dir = fixture_dir.join("graph");
    fs::create_dir(&graph_dir)?;
    fs::write(graph_dir.join("noop.sh"), b"exit 0\n")?;
    let graph = graph_dir.join("workflow.yaml");
    fs::write(
        &graph,
        r#"schema: mcbtodo.workflow/v1
id: malformed-worker-result
name: Malformed Worker result
entry: run
nodes:
  run: {kind: script, runner: bash, source: noop.sh, timeout_seconds: 5, capabilities: [], outputs: {}}
"#,
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    let mut daemon = start_fixture_daemon(&fixture_dir, &smoke)?;
    smoke.cli(&["workflow", "authorize-script", revision, "run"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("malformed Result run has no ID")?;
    let uncertain = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        uncertain["step_count"] == 0
            && uncertain["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("Worker protocol failed")),
        "supervisor accepted a malformed post-start Worker Result: {uncertain}"
    );
    let trace = smoke
        .command("mcbtodo")
        .args(["workflow", "trace", id, "0"])
        .output()
        .context("querying the step after malformed Worker Result")?;
    ensure!(
        !trace.status.success()
            && String::from_utf8_lossy(&trace.stderr).contains("No recorded step at index 0"),
        "malformed Worker Result produced or exposed a step trace: {}",
        String::from_utf8_lossy(&trace.stderr)
    );
    ensure!(pid_file.exists(), "malformed Result Worker did not start");
    let pid: u32 = wait_for_worker_pid(&pid_file)?;
    ensure!(
        !Path::new("/proc").join(pid.to_string()).exists(),
        "supervisor did not terminate and reap malformed Result Worker {pid}"
    );
    daemon.stop()?;
    Ok(())
}

// A private xtask image hosts the production supervisor and re-execs itself
// into a faulty protocol peer. The shipped core has no fixture switches.
const FIXTURE: &str = "supervisor-fixture";

// Only the private copy made below can act as a fault-injection service.
// Never consult a developer's workspace or process configuration.
pub(crate) fn ensure_fixture_home() -> Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("missing fixture directory")?;
    let home = dir.join("home");
    ensure!(
        exe.file_name().is_some_and(|name| name == FIXTURE)
            && std::env::var_os("HOME").as_deref() == Some(home.as_os_str())
            && home.canonicalize()? == home
            && dir.join("fixture-only").is_file(),
        "private worker fixture requires its isolated test directory"
    );
    Ok(())
}

fn start_fixture_daemon(dir: &Path, smoke: &Smoke<'_>) -> Result<Daemon> {
    let service = dir.join(FIXTURE);
    fs::File::create_new(dir.join("fixture-only"))?;
    fs::copy("/proc/self/exe", &service)?;
    fs::set_permissions(&service, fs::Permissions::from_mode(0o700))?;
    smoke.start_daemon_command(
        Command::new(service)
            .env_clear()
            .env("HOME", &smoke.home)
            .arg("--fixture-daemon"),
    )
}

pub(crate) fn worker_fixture() -> Result<()> {
    let parent = std::env::var("MCBTODO_PARENT_PID")?.parse()?;
    mcbtodo_platform::process::arm_parent_death_signal(parent)?;
    let home = PathBuf::from(std::env::var_os("HOME").context("missing worker HOME")?);
    fs::write(home.join("worker.pid"), format!("{}\n", std::process::id()))?;
    if home.join("delay-ready").exists() {
        poll("test supervisor to release readiness", || {
            Ok(home.join("send-readiness").exists())
        })?;
        let mut output = stdout().lock();
        output.write_all(&[0, 0, 0, 1, b'x'])?;
        output.flush()?;
        thread::sleep(Duration::from_secs(30));
        bail!("supervisor did not stop the malformed worker");
    }
    let mut input = stdin().lock();
    let DaemonMessage::Prepare { identity, .. } = worker::read(&mut input)? else {
        bail!("fixture expected a Prepare message");
    };
    worker::write(
        &mut stdout().lock(),
        &WorkerMessage::Ready {
            identity: identity.clone(),
        },
    )?;
    let DaemonMessage::Start {
        identity: started_identity,
    } = worker::read(&mut input)?
    else {
        bail!("fixture expected a Start message");
    };
    ensure!(
        started_identity == identity,
        "fixture Start identity did not match Prepare"
    );
    let mut output = stdout().lock();
    output.write_all(&[0, 0, 0, 1, b'x'])?;
    output.flush()?;
    Ok(())
}

pub(super) fn exercise_interrupted_worker(
    temp: &Path,
    smoke: &Smoke<'_>,
    daemon: &mut Daemon,
) -> Result<()> {
    let graph = temp.join("interrupted.yaml");
    fs::write(
        &graph,
        "\
schema: mcbtodo.workflow/v1
id: interrupted
name: Interrupted worker
entry: test
nodes:
  test: {kind: script, runner: bash, source: slow.sh, timeout_seconds: 30, capabilities: []}
",
    )?;
    fs::write(
        temp.join("slow.sh"),
        "(printf '{}' > \"$PROD_OUTPUT_JSON\"; kill -STOP \"$BASHPID\") &\nwait\n",
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;
    let run = smoke.json(&["workflow", "run", revision])?;
    let id = run["id"].as_str().context("interrupted run has no ID")?;
    smoke.await_run(id, "running")?;
    let state = smoke.paths().state_dir();
    poll("script side effect in sandbox", || {
        let run = smoke.json(&["workflow", "inspect", id])?;
        ensure!(
            run["state"] == "running",
            "worker stopped before interruption: {run}"
        );
        for entry in fs::read_dir(&state)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("script-sandbox-")
                && fs::read(entry.path().join("output.json")).is_ok_and(|bytes| bytes == b"{}")
            {
                return Ok(true);
            }
        }
        Ok(false)
    })?;
    let descendants = process_tree(daemon.0.id())?;
    ensure!(
        !descendants.is_empty(),
        "daemon had no observable Worker process tree at interruption"
    );
    daemon.stop()?;
    poll("orphaned Worker process tree to exit", || {
        Ok(descendants.iter().all(|pid| !process_is_running(*pid)))
    })?;
    *daemon = smoke.start_daemon()?;
    let recovered = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        recovered["step_count"] == 0,
        "interrupted script was recorded as complete"
    );
    let retry = smoke.json(&["workflow", "run", revision, "--run-id", id])?;
    ensure!(
        retry == recovered && smoke.await_run(id, "outcome_unknown")? == recovered,
        "resubmitting the interrupted run changed its recovery state: {retry}"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn exercise_packaged_worker_crash_after_effect(
    temp: &Path,
    smoke: &Smoke<'_>,
    daemon: &mut Daemon,
) -> Result<()> {
    const MARKER: &[u8] = br#"{"marker":"worker-crash-after-effect"}"#;

    let graph = temp.join("worker-crash-after-effect.yaml");
    fs::write(
        &graph,
        "\
schema: mcbtodo.workflow/v1
id: worker-crash-after-effect
name: Worker crash after external effect
entry: test
nodes:
  test: {kind: script, runner: bash, source: worker-crash-after-effect.sh, timeout_seconds: 30, capabilities: []}
",
    )?;
    fs::write(
        temp.join("worker-crash-after-effect.sh"),
        b"(printf '{\"marker\":\"worker-crash-after-effect\"}' > \"$PROD_OUTPUT_JSON\" && kill -STOP \"$BASHPID\") &\nwait\n",
    )?;
    let revision = smoke.cli(&["workflow", "publish", path_arg(&graph)?])?;
    let revision = revision.trim();
    smoke.cli(&["workflow", "authorize-script", revision, "test"])?;
    let queued = smoke.json(&["workflow", "run", revision])?;
    let id = queued["id"]
        .as_str()
        .context("packaged Worker crash run has no ID")?;
    smoke.await_run(id, "running")?;

    let state = smoke.paths().state_dir();
    let find_markers = || -> Result<Vec<PathBuf>> {
        let mut markers = Vec::new();
        for entry in fs::read_dir(&state)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("script-sandbox-")
                && fs::read(entry.path().join("output.json")).is_ok_and(|bytes| bytes == MARKER)
            {
                markers.push(entry.path().join("output.json"));
            }
        }
        Ok(markers)
    };
    let mut marker_paths = Vec::new();
    poll("packaged Worker script side effect", || {
        marker_paths = find_markers()?;
        ensure!(
            marker_paths.len() <= 1,
            "packaged Worker repeated its external marker before fault injection"
        );
        Ok(marker_paths.len() == 1)
    })?;

    let service = fs::metadata(format!("/proc/{}/exe", daemon.0.id()))?;
    let worker_pid = process_tree(daemon.0.id())?
        .into_iter()
        .find(|pid| {
            let dir = Path::new("/proc").join(pid.to_string());
            fs::metadata(dir.join("exe"))
                .is_ok_and(|image| image.dev() == service.dev() && image.ino() == service.ino())
                && fs::read(dir.join("cmdline")).is_ok_and(|args| {
                    args.split(|b| *b == 0)
                        .skip(1)
                        .eq([&b"--internal-worker"[..], &b""[..]])
                })
        })
        .context("could not identify the packaged Worker in the Daemon process tree")?;
    let worker_pid_number = worker_pid;
    let worker_descendants = process_tree(worker_pid_number)?;
    ensure!(
        !worker_descendants.is_empty(),
        "packaged Worker had no observable sandbox process tree after the marker"
    );
    let worker_pid =
        Pid::from_raw(worker_pid_number as i32).context("invalid packaged Worker PID")?;
    kill_process(worker_pid, Signal::KILL)
        .context("killing packaged Worker after its side effect")?;

    ensure!(
        daemon.0.try_wait()?.is_none(),
        "Daemon exited when only the packaged Worker was killed"
    );
    let unknown = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        unknown["step_count"] == 0,
        "packaged Worker crash committed a step after its external side effect: {unknown}"
    );
    ensure!(
        marker_paths
            .iter()
            .all(|path| fs::read(path).is_ok_and(|bytes| bytes == MARKER)),
        "the external marker disappeared after the Worker crash"
    );

    poll("packaged Worker process tree to be reaped", || {
        Ok(!process_is_running(worker_pid_number)
            && worker_descendants
                .iter()
                .all(|pid| !process_is_running(*pid)))
    })?;
    daemon.stop()?;
    *daemon = smoke
        .start_daemon()
        .context("restarting daemon after packaged Worker crash")?;
    let recovered = smoke.await_run(id, "outcome_unknown")?;
    ensure!(
        recovered["step_count"] == 0,
        "restart recovery committed a step for the uncertain Worker attempt: {recovered}"
    );
    let retry = smoke.json(&["workflow", "run", revision, "--run-id", id])?;
    ensure!(
        retry == recovered && smoke.await_run(id, "outcome_unknown")? == recovered,
        "resubmitting the uncertain packaged Worker run changed its state: {retry}"
    );
    let markers_after_restart = find_markers()?;
    ensure!(
        markers_after_restart.len() == 1
            && markers_after_restart
                .iter()
                .all(|path| fs::read(path).is_ok_and(|bytes| bytes == MARKER)),
        "the packaged Worker side effect was replayed after Daemon restart"
    );
    Ok(())
}
