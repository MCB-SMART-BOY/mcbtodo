//! The launcher must remain alive while bwrap --die-with-parent is in use.
//! It owns process cleanup, not conversation data. Closing a UI view must
//! never block on process exit, I/O or recursive scratch-directory cleanup.
use super::super::*;
use std::{
    io::BufReader,
    process::{ChildStdin, ChildStdout},
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
};

const IDLE: Duration = Duration::from_secs(15 * 60);
const LIMIT: usize = 8;
static RUNNING: AtomicUsize = AtomicUsize::new(0);

struct Permit;
impl Permit {
    fn take() -> Result<Self> {
        RUNNING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .map_err(|_| anyhow::anyhow!("请先关闭一个已保留的程序对话"))?;
        Ok(Self)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) struct Life {
    renew: Sender<()>,
    present: Weak<()>,
}

impl Life {
    pub(super) fn live(&self) -> bool {
        self.present.strong_count() != 0
    }
    pub(super) fn renew(&self) -> Result<()> {
        self.renew.send(()).map_err(|_| super::expired())
    }
}

pub(super) struct Channels {
    pub(super) input: ChildStdin,
    pub(super) output: BufReader<ChildStdout>,
    pub(super) life: Life,
}

pub(super) fn start(profile: Profile) -> Result<Channels> {
    let permit = Permit::take()?;
    let (ready, wait) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("local-agent".into())
        .spawn(move || {
            let _permit = permit;
            let live = Arc::new(());
            let (renew, clock) = mpsc::channel();
            let launch = || -> Result<_> {
                let home = tempfile::tempdir()?;
                let program = profile.executable()?;
                let mut child = profile
                    .isolated(program, home.path())?
                    .current_dir(home.path())
                    .process_group(0)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .context("无法启动本机对话程序")?;
                let pid = Pid::from_child(&child);
                let pipes = (|| -> Result<_> {
                    let input = child.stdin.take().context("缺少程序输入")?;
                    let output = child.stdout.take().context("缺少程序输出")?;
                    fcntl_setfl(&input, OFlags::NONBLOCK)?;
                    fcntl_setfl(&output, OFlags::NONBLOCK)?;
                    let f = pidfd_open(pid, PidfdFlags::empty())?;
                    let io = Channels {
                        input,
                        output: BufReader::new(output),
                        life: Life {
                            renew,
                            present: Arc::downgrade(&live),
                        },
                    };
                    Ok((f, io))
                })();
                Ok((home, child, pid, pipes))
            };
            let (_home, mut child, pid, io) = match launch() {
                Ok(entry) => entry,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    return;
                }
            };
            match io {
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
                Ok((exit, io)) => {
                    if ready.send(Ok(io)).is_ok() {
                        let mut age = Instant::now();
                        let zero = Timespec::default();
                        loop {
                            match clock.recv_timeout(Duration::from_millis(500)) {
                                Ok(()) => age = Instant::now(),
                                Err(RecvTimeoutError::Disconnected) => break,
                                Err(RecvTimeoutError::Timeout) if age.elapsed() >= IDLE => break,
                                Err(RecvTimeoutError::Timeout) => {}
                            }
                            let mut p = [PollFd::new(&exit, PollFlags::IN)];
                            match poll(&mut p, Some(&zero)) {
                                Ok(0) | Err(Errno::INTR) => (),
                                _ => break,
                            }
                        }
                    }
                }
            }
            drop(live);
            // Reap only after signalling this child's process group.
            let _ = kill_process_group(pid, Signal::KILL);
            let _ = child.wait();
        })?;
    wait.recv_timeout(Duration::from_secs(5))
        .context("启动本机对话程序超时")?
}
