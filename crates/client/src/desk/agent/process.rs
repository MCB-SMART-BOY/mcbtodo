//! A trusted program, not a sandbox. No shell, inherited environment, workspace
//! directory, implicit retry, or persistent connection to a previous scope.
use super::{LIMIT, Profile};
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_setfl},
    io::Errno,
    process::{Pid, PidfdFlags, Signal, geteuid, kill_process_group, pidfd_open},
};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    os::{
        fd::AsFd,
        unix::{fs::MetadataExt, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

impl Profile {
    pub(super) fn executable(&self) -> Result<PathBuf> {
        let program = self.program.canonicalize().context("找不到 Agent 程序")?;
        let user = geteuid().as_raw();
        for path in program.ancestors() {
            let meta = fs::symlink_metadata(path)?;
            let trusted = meta.uid() == user || meta.uid() == 0;
            let writable = meta.mode() & 0o022 != 0;
            let valid = if path == program {
                meta.is_file() && !writable && meta.mode() & 0o6000 == 0
            } else {
                meta.is_dir() && (!writable || meta.mode() & 0o1000 != 0)
            };
            ensure!(trusted && valid, "Agent 程序或目录权限不安全");
        }
        Ok(program)
    }

    pub(super) fn run(
        &self,
        payload: &[u8],
        mut chunk: impl FnMut(&[u8]) -> Result<()>,
        control: &super::Control,
    ) -> Result<()> {
        let scratch = tempfile::tempdir()?;
        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms.unwrap_or(5_000));
        let mut child = Command::new(self.executable()?)
            .args(&self.args)
            .env_clear()
            .current_dir(scratch.path())
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动 Agent")?;
        let pid = Pid::from_child(&child);
        let mut transfer = || -> Result<()> {
            let exit = pidfd_open(pid, PidfdFlags::empty())?;
            let mut input = child.stdin.take().expect("piped stdin");
            let mut output = child.stdout.take().expect("piped stdout");
            fcntl_setfl(&input, OFlags::NONBLOCK)?;
            fcntl_setfl(&output, OFlags::NONBLOCK)?;
            let mut remaining = payload;
            while !remaining.is_empty() {
                wait(&input, PollFlags::OUT, deadline, control)?;
                match input.write(remaining) {
                    Ok(0) => bail!("Agent 提前关闭输入"),
                    Ok(n) => remaining = &remaining[n..],
                    Err(e)
                        if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            drop(input);
            let mut total = 0;
            let mut buf = [0; 8192];
            loop {
                wait(&output, PollFlags::IN, deadline, control)?;
                match output.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        total += n;
                        ensure!(total <= LIMIT, "Agent 回复超过 64 KiB");
                        chunk(&buf[..n])?;
                    }
                    Err(e)
                        if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            wait(&exit, PollFlags::IN, deadline, control)?;
            Ok(())
        };
        let result = transfer();
        // Keep the leader unreaped until we have stopped this turn's group.
        let _ = kill_process_group(pid, Signal::KILL);
        let status = child.wait()?;
        result?;
        ensure!(status.success(), "Agent 异常退出，已丢弃回复");
        Ok(())
    }
}

fn wait(
    fd: &impl AsFd,
    flags: PollFlags,
    deadline: Instant,
    control: &super::Control,
) -> Result<()> {
    let mut interest = [PollFd::new(fd, flags)];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "Agent 响应超时");
        control.check()?;
        let timeout = Timespec::try_from(remaining.min(Duration::from_millis(70)))?;
        match poll(&mut interest, Some(&timeout)) {
            Ok(0) => continue,
            Ok(_) => return Ok(()),
            Err(Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}
