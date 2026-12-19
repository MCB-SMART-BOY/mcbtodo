//! Native programs have their own persistent home. The Vault, tickets,
//! default provider credentials and the user's dotfiles are never mounted.
use super::Adapter;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::{Child, Command, Stdio},
};

pub(super) fn private(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let m = path.symlink_metadata()?;
            ensure!(
                m.is_dir()
                    && m.uid() == rustix::process::geteuid().as_raw()
                    && m.mode() & 0o077 == 0,
                "Agent 目录权限异常"
            );
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) struct Running(pub(super) Child);

impl Drop for Running {
    fn drop(&mut self) {
        // bwrap's pid namespace and die-with-parent cover its descendants.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn start(
    base: &Path,
    adapter: &Adapter,
    endpoint: &str,
    model: &str,
) -> Result<Running> {
    let program = adapter.profile.executable()?;
    ensure!(
        program.starts_with("/usr") && adapter.profile.args.is_empty(),
        "原生 Agent 必须安装到 /usr 下，启动参数由 mcbtodo 管理"
    );
    let home = base.join("home");
    let work = base.join("work");
    private(&home)?;
    private(&work)?;
    let mut command = Command::new("/usr/bin/bwrap");
    command
        .env_clear()
        .args([
            "--unshare-all",
            "--share-net",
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
            "--bind",
        ])
        .arg(&home)
        .args(["/home", "--bind"])
        .arg(work)
        .args([
            "/work",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--chdir",
            "/work",
            "--setenv",
            "HOME",
            "/home",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--setenv",
            "LANG",
            "C.UTF-8",
        ]);
    if adapter.name == "codex" {
        let dir = home.join(".codex");
        private(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        writeln!(
            file,
            r#"model="{model}"
model_provider="local"
[model_providers.local]
name="Local"
base_url="{endpoint}"
wire_api="responses"
request_max_retries=0
stream_max_retries=0"#
        )?;
        file.persist(dir.join("config.toml"))?;
        command
            .args(["--setenv", "CODEX_HOME", "/home/.codex", "--"])
            .arg(program)
            .arg("app-server");
    } else {
        let config = json!({
            "model":"local/probe",
            "providers":{"local":{"package":"@opencode/ai/providers/openai-compatible",
                "settings":{"baseURL":endpoint},"models":{"probe":{"modelID":model}}}},
            "default_agent":"mcbtodo","agents":{"mcbtodo":{"mode":"primary",
                "system":"You are a concise planning assistant. Only use a tool when explicitly requested. Keep user decisions separate from suggestions.",
                "permissions":[{"action":"*","resource":"*","effect":"deny"},{"action":"shell","resource":"*","effect":"ask"}]
            }}
        });
        command
            .args([
                "--setenv",
                "OPENCODE_DISABLE_MODELS_FETCH",
                "1",
                "--setenv",
                "OPENCODE_DISABLE_AUTOUPDATE",
                "1",
                "--setenv",
                "OPENCODE_CONFIG_CONTENT",
                &config.to_string(),
                "--",
            ])
            .arg(program)
            .args(["acp", "--log-level", "error"]);
    }
    Ok(Running(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("请安装 bubblewrap 以启动独立的会话环境")?,
    ))
}
