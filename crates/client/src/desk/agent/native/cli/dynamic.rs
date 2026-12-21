//! Codex's read-only Linux sandbox forbids connecting to Unix sockets. Keep
//! that sandbox intact. Run just one approved native command in a fresh PID,
//! filesystem and network namespace without the model, its home, or /work.
use super::Bridge;
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Seek, Write},
    process::{Child, Command},
    thread::sleep,
};
use tempfile::tempfile;

const OUTPUT_LIMIT: u64 = 256 * 1024;

fn validate(argv: &[String], stdin: Option<&str>) -> Result<()> {
    ensure!(
        matches!(
            argv.first().map(String::as_str),
            Some(
                "calendar"
                    | "review"
                    | "today"
                    | "next"
                    | "show"
                    | "why"
                    | "plan"
                    | "inbox"
                    | "add"
                    | "edit"
                    | "move"
                    | "schedule"
                    | "unschedule"
                    | "due"
                    | "done"
                    | "reopen"
                    | "undo"
                    | "depend"
                    | "undepend"
            )
        ),
        "请使用日常工作命令"
    );
    ensure!(
        argv.len() <= 64
            && argv.iter().all(|arg| {
                !arg.contains('\0')
                    && !matches!(
                        arg.split('=').next(),
                        Some("--vault" | "--scope" | "--timezone" | "--session" | "--local")
                    )
            }),
        "禁止更改当前库、范围、时区或身份"
    );
    ensure!(
        argv.iter().any(|s| s == "--stdin") == stdin.is_some()
            && stdin.is_none_or(|s| !s.contains('\0')),
        "请同时提供 --stdin 和对应内容"
    );
    Ok(())
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Bridge<'_> {
    pub(in crate::desk::agent) fn has_cli(&self) -> bool {
        self.cli.is_some()
    }

    pub(in crate::desk::agent) fn codex_cli(
        &mut self,
        argv: Vec<String>,
        stdin: Option<String>,
    ) -> Result<(bool, String)> {
        validate(&argv, stdin.as_deref())?;
        self.check()?;
        let cli = self.cli.as_ref().context("当前会话未启用 CLI")?;
        ensure!(
            self.name == "codex" && cli.dispatched && !self.denied,
            "本轮未授权"
        );
        let mut input = tempfile()?;
        if let Some(body) = stdin {
            input.write_all(body.as_bytes())?;
            input.rewind()?;
        }
        let mut output = tempfile()?;
        let mut command = Command::new("/usr/bin/bwrap");
        command.env_clear().args([
            "--unshare-all",
            "--unshare-user",
            "--cap-drop",
            "ALL",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--chdir",
            "/tmp",
        ]);
        cli.mount(&mut command)?;
        let mut running = Running(
            command
                .args(["--", "/run/mcbtodo/bin/mcbtodo"])
                .args(argv)
                .stdin(input)
                .stdout(output.try_clone()?)
                .stderr(output.try_clone()?)
                .spawn()?,
        );
        let status = loop {
            self.check()?;
            self.poll_cli()?;
            if let Some(status) = running.0.try_wait()? {
                break status;
            }
            sleep(super::super::TICK);
        };
        output.rewind()?;
        let mut bytes = Vec::new();
        output.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > OUTPUT_LIMIT {
            return Ok((
                false,
                "结果过长，请缩小日期范围后再查询。若已申请写入，请先读回核对。".into(),
            ));
        }
        Ok((
            status.success(),
            String::from_utf8_lossy(&bytes).into_owned(),
        ))
    }
}

#[test]
fn only_daily_argv_and_explicit_stdin_are_accepted() {
    let check = |cmd: &str, body| {
        validate(
            &cmd.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            body,
        )
        .is_ok()
    };
    assert!(check("inbox --json", None));
    assert!(check("plan draft --stdin --json", Some("[]")));
    assert!(!check("plan draft --stdin --json", None));
    assert!(!check("calendar --json", Some("x")));
    for cmd in [
        "",
        "serve",
        "sh -c",
        "backup",
        "calendar --scope=other",
        "inbox --vault /tmp",
        "show --timezone UTC",
        "service install",
    ] {
        assert!(!check(cmd, None));
    }
}
