//! Opt-in benchmark of the release TUI binary. See benchmarks/tui-latency.

use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

use mcbtodo_protocol::{Request, wire};
use rustix::event::{PollFd, PollFlags, Timespec, poll as poll_fd};

use super::*;

const WARMUP: usize = 3;
const INPUT_BUDGET: Duration = Duration::from_secs(1);
const SETUP_BUDGET: Duration = Duration::from_secs(5);

const FIRST: Focus = Focus("Phase 0 Project 001");
const SECOND: Focus = Focus("Phase 0 Task 00080");
const LOADING: Focus = Focus("Loading Outline…");
const MENU: Focus = Focus("Actions menu");

#[derive(Clone, Copy)]
struct Focus(&'static str);

impl Focus {
    fn matches(self, screen: &vt100::Screen, size: TerminalSize) -> bool {
        if !screen.alternate_screen() {
            return false;
        }
        let mut rows = screen.rows(0, size.columns.get());
        let header = rows.next().unwrap_or_default();
        if !header.starts_with("Outline ") {
            return false;
        }
        if self.0 == MENU.0 {
            return header.ends_with("MENU")
                && rows.any(|line| line.contains("c create"))
                && screen
                    .rows(0, size.columns.get())
                    .last()
                    .is_some_and(|line| line.contains("Esc back"));
        }
        if header.ends_with("MENU") {
            return false;
        }
        if self.0 == LOADING.0 {
            return rows.any(|line| line.contains(self.0));
        }
        rows.any(|line| {
            line.split_once('›')
                .is_some_and(|(_, focused)| focused.trim_start().starts_with(self.0))
        })
    }
}

struct Pty {
    child: Daemon,
    master: fs::File,
    parser: vt100::Parser,
    size: TerminalSize,
    bytes: usize,
}

impl Pty {
    fn new(bin: &Path, home: &Path, size: TerminalSize) -> Result<Self> {
        let mut command = Command::new(bin.join("mcbtodo"));
        command
            .env_clear()
            .env("HOME", home)
            .env("LANG", "C.UTF-8")
            .env("TZ", "Asia/Shanghai")
            .args(["--timezone", "Asia/Shanghai", "tui", "--date", "2022-06-15"]);
        let (child, master) = Smoke::terminal(command, size)?;
        Ok(Self {
            child,
            master,
            parser: size.parser(),
            size,
            bytes: 0,
        })
    }

    fn seen(&self, focus: Focus) -> bool {
        focus.matches(self.parser.screen(), self.size)
    }

    fn read_until(&mut self, deadline: Instant) -> Result<bool> {
        if !readable(
            &self.master,
            deadline.saturating_duration_since(Instant::now()),
        )? {
            return Ok(false);
        }
        let mut chunk = [0; 8192];
        let n = self.master.read(&mut chunk).with_context(|| {
            format!("reading PTY, TUI exit status {:?}", self.child.0.try_wait())
        })?;
        ensure!(n > 0, "PTY closed");
        self.bytes += n;
        self.parser.process(&chunk[..n]);
        Ok(true)
    }

    fn wait(&mut self, focus: Focus, deadline: Instant) -> Result<Option<Instant>> {
        loop {
            let now = Instant::now();
            if now > deadline {
                return Ok(None);
            }
            if self.seen(focus) {
                let observed = Instant::now();
                return Ok((observed <= deadline).then_some(observed));
            }
            if !self.read_until(deadline)? {
                return Ok(None);
            }
        }
    }

    fn require(&mut self, focus: Focus) -> Result<()> {
        ensure!(
            self.wait(focus, Instant::now() + SETUP_BUDGET)?.is_some(),
            "expected {:?}, got:\n{}",
            focus.0,
            self.parser.screen().contents()
        );
        Ok(())
    }

    fn quiet(&mut self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline && self.read_until(deadline)? {}
        Ok(())
    }
}

fn readable(fd: &impl std::os::fd::AsFd, duration: Duration) -> Result<bool> {
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    Ok(poll_fd(&mut fds, Some(&Timespec::try_from(duration)?))? != 0)
}

struct Gate {
    forwarded: Instant,
    upstream: UnixStream,
    // Dropping the sender opens the response path, including on test failure.
    release: Sender<()>,
}

struct Relay {
    arm: std::sync::Arc<AtomicBool>,
    gates: Receiver<Gate>,
}

impl Relay {
    fn start(socket: &Path, upstream: PathBuf) -> Result<Self> {
        let listener = UnixListener::bind(socket)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
        let arm = std::sync::Arc::new(AtomicBool::new(false));
        let relay_arm = arm.clone();
        let (send, gates) = mpsc::channel();
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(client) = conn else { break };
                let (upstream, send, arm) = (upstream.clone(), send.clone(), relay_arm.clone());
                thread::spawn(move || {
                    if let Err(error) = relay(client, &upstream, &send, &arm) {
                        eprintln!("latency relay: {error:#}");
                    }
                });
            }
        });
        Ok(Self { arm, gates })
    }
}

fn relay(
    mut client: UnixStream,
    upstream: &Path,
    gates: &Sender<Gate>,
    arm: &AtomicBool,
) -> Result<()> {
    let request = wire::read::<Request>(&mut client)?;
    let gated = matches!(request, Request::Outline { .. }) && arm.swap(false, Ordering::SeqCst);
    let mut upstream = UnixStream::connect(upstream)?;
    wire::write(&mut upstream, &request)?;
    if gated {
        let (release, wait) = mpsc::channel();
        gates.send(Gate {
            forwarded: Instant::now(),
            upstream: upstream.try_clone()?,
            release,
        })?;
        let _ = wait.recv_timeout(SETUP_BUDGET);
    }
    io::copy(&mut upstream, &mut client)?;
    Ok(())
}

struct Operation {
    name: &'static str,
    key: u8,
    before: Focus,
    after: Focus,
}

const READY: [Operation; 4] = [
    Operation {
        name: "row_down",
        key: b'j',
        before: FIRST,
        after: SECOND,
    },
    Operation {
        name: "row_up",
        key: b'k',
        before: SECOND,
        after: FIRST,
    },
    Operation {
        name: "open_actions",
        key: b' ',
        before: FIRST,
        after: MENU,
    },
    Operation {
        name: "close_actions",
        key: 27,
        before: MENU,
        after: FIRST,
    },
];
const PENDING: Operation = Operation {
    name: "open_actions",
    key: b' ',
    before: LOADING,
    after: MENU,
};

fn load1() -> Result<f64> {
    Ok(fs::read_to_string("/proc/loadavg")?
        .split_whitespace()
        .next()
        .context("load average unavailable")?
        .parse()?)
}

fn sample(
    log: &mut fs::File,
    pty: &mut Pty,
    trial: (usize, usize),
    operation: &Operation,
    gate: Option<&Gate>,
    setup_error: Option<String>,
) -> Result<bool> {
    let (session, index) = trial;
    let load = load1()?;
    let original_bytes = pty.bytes;
    let before = pty.parser.screen().contents();
    let upstream_ready_before = gate
        .map(|gate| readable(&gate.upstream, Duration::ZERO))
        .transpose()?;
    let (status, elapsed, gate_age, error) = if let Some(error) = setup_error {
        ("setup_failed", None, None, Some(error))
    } else if pty.seen(operation.before) && !pty.seen(operation.after) {
        let start = Instant::now();
        let outcome = pty
            .master
            .write_all(&[operation.key])
            .map_err(anyhow::Error::from)
            .and_then(|()| pty.wait(operation.after, start + INPUT_BUDGET));
        let gate_age = gate.map(|gate| start.duration_since(gate.forwarded).as_nanos());
        match outcome {
            Ok(Some(observed)) => ("ok", Some((observed - start).as_nanos()), gate_age, None),
            Ok(None) => ("timeout", Some(start.elapsed().as_nanos()), gate_age, None),
            Err(err) => (
                "io_error",
                Some(start.elapsed().as_nanos()),
                gate_age,
                Some(err.to_string()),
            ),
        }
    } else {
        ("precondition_failed", None, None, None)
    };
    let upstream_ready_after = gate
        .map(|gate| readable(&gate.upstream, Duration::ZERO))
        .transpose()?;
    writeln!(
        log,
        "{}",
        json!({
            "session": session, "trial": index, "warmup": index < WARMUP,
            "condition": if operation.before.0 == LOADING.0 { "outline_pending" } else { "outline_ready" },
            "operation": operation.name, "key_hex": format!("{:02x}", operation.key),
            "columns": pty.size.columns.get(), "rows": pty.size.rows.get(),
            "expected_before": operation.before.0, "expected_after": operation.after.0,
            "status": status, "error": error, "elapsed_ns": elapsed,
            "timeout_ns": INPUT_BUDGET.as_nanos(), "output_bytes": pty.bytes - original_bytes,
            "upstream_ready_before": upstream_ready_before, "upstream_ready_after": upstream_ready_after,
            "gate_age_at_write_ns": gate_age, "load1": load,
            "before": before, "after": pty.parser.screen().contents(),
        })
    )?;
    Ok(status == "ok")
}

fn peak_rss_kib(pty: &Pty) -> Result<u64> {
    let status = fs::read_to_string(format!("/proc/{}/status", pty.child.0.id()))?;
    Ok(status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|value| value.split_whitespace().next())
        .context("TUI VmHWM unavailable")?
        .parse()?)
}

fn observe_ready(
    log: &mut fs::File,
    pty: &mut Pty,
    session: usize,
    trial: Option<usize>,
    kind: &str,
    start: Instant,
) -> Result<bool> {
    let outcome = pty.wait(FIRST, start + SETUP_BUDGET);
    let (status, elapsed, error) = match outcome {
        Ok(Some(observed)) => ("ok", (observed - start).as_nanos(), None),
        Ok(None) => ("timeout", start.elapsed().as_nanos(), None),
        Err(error) => (
            "io_error",
            start.elapsed().as_nanos(),
            Some(error.to_string()),
        ),
    };
    writeln!(
        log,
        "{}",
        json!({
            "operation": kind, "session": session, "trial": trial,
            "columns": pty.size.columns.get(), "rows": pty.size.rows.get(),
            "elapsed_ns": elapsed, "timeout_ns": SETUP_BUDGET.as_nanos(),
            "status": status, "error": error, "load1": load1()?,
            "peak_rss_kib": peak_rss_kib(pty).ok(),
            "after": pty.parser.screen().contents(),
        })
    )?;
    Ok(status == "ok")
}

#[test]
#[ignore = "opt-in release PTY latency benchmark; see benchmarks/tui-latency"]
fn release_pty_latency() -> Result<()> {
    ensure!(!cfg!(debug_assertions), "run this benchmark with --release");
    let setting = |name| std::env::var_os(name).with_context(|| format!("missing {name}"));
    let bin = PathBuf::from(setting("MCBTODO_BENCH_BIN")?);
    let direct = PathBuf::from(setting("MCBTODO_BENCH_DAEMON_HOME")?);
    let via = PathBuf::from(setting("MCBTODO_BENCH_RELAY_HOME")?);
    let mut log = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(setting("MCBTODO_BENCH_PTY_LOG")?)?;
    let mut extra = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(setting("MCBTODO_BENCH_EXTRA_LOG")?)?;
    let per_session = setting("MCBTODO_BENCH_PTY_REPS")?
        .to_string_lossy()
        .parse::<usize>()?;
    let sessions = setting("MCBTODO_BENCH_SESSIONS")?
        .to_string_lossy()
        .parse::<usize>()?;
    let upstream = WorkspacePaths::from_home(direct.clone()).socket_path();
    let relay = Relay::start(
        &WorkspacePaths::from_home(via.clone()).socket_path(),
        upstream,
    )?;
    let short = TerminalSize {
        rows: NonZeroU16::new(6).unwrap(),
        columns: NonZeroU16::new(28).unwrap(),
    };
    for session in 1..=sessions {
        for size in [TERMINAL_SIZE, short] {
            let start = Instant::now();
            let mut pty = Pty::new(&bin, &direct, size)?;
            ensure!(
                observe_ready(&mut extra, &mut pty, session, None, "fresh_tui", start)?,
                "fresh direct TUI did not become ready"
            );
            pty.quiet(Duration::from_millis(150))?;
            for trial in 0..WARMUP + per_session {
                for operation in &READY {
                    pty.quiet(Duration::from_millis(13 + trial as u64 % 17))?;
                    let setup = (|| -> Result<()> {
                        if pty.seen(operation.before) {
                            return Ok(());
                        }
                        pty = Pty::new(&bin, &direct, size)?;
                        pty.require(FIRST)?;
                        if operation.before.0 == SECOND.0 {
                            pty.master.write_all(b"j")?;
                        } else if operation.before.0 == MENU.0 {
                            pty.master.write_all(b" ")?;
                        }
                        pty.require(operation.before)?;
                        pty.quiet(Duration::from_millis(150))
                    })();
                    sample(
                        &mut log,
                        &mut pty,
                        (session, trial),
                        operation,
                        None,
                        setup.err().map(|error| error.to_string()),
                    )?;
                }
            }
            writeln!(
                extra,
                "{}",
                json!({
                    "operation": "ready_tui_peak_rss", "session": session,
                    "columns": size.columns.get(), "rows": size.rows.get(),
                    "peak_rss_kib": peak_rss_kib(&pty)?,
                })
            )?;
            drop(pty);
            let mut pty = Pty::new(&bin, &via, size)?;
            pty.require(FIRST)?;
            pty.quiet(Duration::from_millis(150))?;
            for trial in 0..WARMUP + per_session {
                relay.arm.store(true, Ordering::SeqCst);
                let setup = (|| -> Result<Gate> {
                    pty.master.write_all(b"r")?;
                    pty.require(LOADING)?;
                    Ok(relay.gates.recv_timeout(SETUP_BUDGET)?)
                })();
                let (gate, error) = match setup {
                    Ok(gate) => (Some(gate), None),
                    Err(error) => (None, Some(error.to_string())),
                };
                let opened = sample(
                    &mut log,
                    &mut pty,
                    (session, trial),
                    &PENDING,
                    gate.as_ref(),
                    error,
                )?;
                let mut refreshed = false;
                if let Some(gate) = gate.filter(|_| opened) {
                    pty.master.write_all(b"\x1b")?;
                    pty.require(LOADING)?;
                    let start = Instant::now();
                    drop(gate.release);
                    refreshed = observe_ready(
                        &mut extra,
                        &mut pty,
                        session,
                        Some(trial),
                        "release_to_outline",
                        start,
                    )?;
                }
                if !refreshed {
                    relay.arm.store(false, Ordering::SeqCst);
                    while relay.gates.try_recv().is_ok() {}
                    pty = Pty::new(&bin, &via, size)?;
                    pty.require(FIRST)?;
                }
            }
        }
    }
    Ok(())
}
