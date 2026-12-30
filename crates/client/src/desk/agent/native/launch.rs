//! The desktop project path starts the user's native client in place.
//! Restricted connections keep their private home and provider projection.
mod projection;
#[cfg(test)]
mod tests;
use super::{Adapter, existing::Selection};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Seek, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::{Child, Command, Stdio},
};

pub(in crate::desk::agent) fn private(path: &Path) -> Result<()> {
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

pub(super) struct Running {
    pub(super) child: Child,
    project_group: bool,
    // Keep the source directory alive until bwrap and its descendants exit.
    _projection: Option<tempfile::TempDir>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.project_group {
            // Keep the leader unreaped until its group has been stopped.
            use rustix::process::{Pid, Signal, kill_process_group};
            let _ = kill_process_group(Pid::from_child(&self.child), Signal::KILL);
        }
        // bwrap's pid namespace and die-with-parent cover its descendants.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// Preserve the person's normal tools, native login and provider settings.
// Parent application control channels are never a child login mechanism.
fn inherit(key: &std::ffi::OsStr) -> bool {
    let key = key.as_encoded_bytes();
    !key.starts_with(b"MCB")
        && !key.starts_with(b"MSGVAULT_")
        && (!key.starts_with(b"CODEX_") || key == b"CODEX_HOME")
        && !key.starts_with(b"OPENCODE_SERVER_")
        && !key.starts_with(b"OPENAI_CODEX_")
        && !matches!(
            key,
            b"LISTEN_FDS" | b"LISTEN_PID" | b"LISTEN_FDNAMES" | b"NOTIFY_SOCKET"
        )
}

pub(super) fn project(project: &super::super::AgentProject) -> Result<Running> {
    use std::os::{fd::AsRawFd, unix::process::CommandExt};
    let directory = project.open_directory()?;
    let mut command = Command::new(project.program());
    command.arg(if project.agent() == "codex" {
        "app-server"
    } else {
        "acp"
    });
    let child = command
        .current_dir(format!("/proc/self/fd/{}", directory.as_raw_fd()))
        .env_clear()
        .envs(std::env::vars_os().filter(|(key, _)| inherit(key)))
        .env("PWD", project.path())
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动所选项目的本机 Agent")?;
    Ok(Running {
        child,
        project_group: true,
        _projection: None,
    })
}

pub(super) fn start(
    base: &Path,
    adapter: &Adapter,
    selection: Option<&Selection>,
    tools: bool,
    trusted_root: Option<&fs::File>,
    cli: Option<&super::cli::Channel>,
    before_spawn: impl FnOnce() -> Result<()>,
) -> Result<Running> {
    let Some(selection) = selection else {
        // Generic ACP gets a per-conversation home, an empty /work and no
        // implicit access to the Vault, the CLI socket or personal settings.
        ensure!(
            adapter.profile.protocol == super::Protocol::Acp
                && trusted_root.is_none()
                && cli.is_none(),
            "通用 ACP 不允许挂载工作区"
        );
        let home = base.join("home");
        private(&home)?;
        let mut command = adapter
            .profile
            .isolated(adapter.profile.executable()?, &home)?;
        command.stderr(Stdio::null());
        return spawn(command, None, before_spawn);
    };
    let endpoint = &selection.endpoint;
    let model = &selection.model;
    let personal = !selection.label.is_empty();
    let program = adapter.profile.executable()?;
    if personal {
        let trusted = Path::new("/usr/bin").join(&adapter.name);
        ensure!(
            adapter.profile.program == trusted
                && program == trusted.canonicalize()?
                && fs::metadata(&program)?.uid() == 0,
            "已有登录只支持系统安装的原生程序"
        );
    }
    ensure!(
        program.starts_with("/usr") && adapter.profile.args.is_empty(),
        "原生 Agent 必须安装到 /usr 下，启动参数由 mcbtodo 管理"
    );
    let home = base.join("home");
    private(&home)?;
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
        .arg("/home");
    let projection = mount_work(&mut command, base, trusted_root)?;
    command.args([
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
    if let Some(cli) = cli {
        cli.mount(&mut command)?;
        command.args(["--setenv", "SHELLOPTS", "pipefail"]);
    }
    command.stderr(Stdio::null());
    if personal && (endpoint.is_empty() || endpoint.starts_with("https://")) {
        for path in [
            "/etc/resolv.conf",
            "/etc/hosts",
            "/etc/ssl/certs/ca-certificates.crt",
        ] {
            command
                .arg("--ro-bind")
                .arg(
                    Path::new(path)
                        .canonicalize()
                        .context("请检查系统 DNS 和 CA 证书")?,
                )
                .arg(path);
        }
    }
    if adapter.name == "codex" {
        let dir = home.join(".codex");
        private(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        if let Some(auth) = &selection.auth {
            ephemeral(&mut command, "/home/.codex/auth.json", auth)?;
            writeln!(file, "cli_auth_credentials_store=\"file\"")?;
        } else {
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
        }
        file.persist(dir.join("config.toml"))?;
        command
            .args(["--setenv", "CODEX_HOME", "/home/.codex", "--"])
            .arg(program)
            .arg("app-server");
    } else {
        let mut config = opencode_config(endpoint, model, tools, trusted_root.is_some());
        if let Some(key) = &selection.auth {
            config["providers"]["local"]["settings"]["apiKey"] = json!(key);
            ephemeral(&mut command, "/tmp/opencode.json", &config.to_string())?;
            command.args(["--setenv", "OPENCODE_CONFIG", "/tmp/opencode.json"]);
        } else {
            command.args(["--setenv", "OPENCODE_CONFIG_CONTENT", &config.to_string()]);
        }
        command
            .args([
                "--setenv",
                "OPENCODE_DISABLE_MODELS_FETCH",
                "1",
                "--setenv",
                "OPENCODE_DISABLE_AUTOUPDATE",
                "1",
                "--",
            ])
            .arg(program)
            .args(["acp", "--log-level", "error"]);
    }
    spawn(command, projection, before_spawn)
}

// The workbench supplies its own titles. With OpenCode 2.7, leaving
// the built-in title agent enabled issues another model request containing
// the original prompt, even on session/load. Only change our private config.
fn opencode_config(
    endpoint: &str,
    model: &str,
    tools: bool,
    allow_skills: bool,
) -> serde_json::Value {
    let mut permissions = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    if tools {
        permissions.push(json!({"action":"shell","resource":"*","effect":"ask"}));
        if allow_skills {
            permissions.push(json!({"action":"skill","resource":"*","effect":"ask"}));
        }
    }
    json!({
        "model":format!("local/{model}"),
        "providers":{"local":{"package":"@opencode/ai/providers/openai-compatible",
            "settings":{"baseURL":endpoint},"models":{(model):{"modelID":model}}}},
        "default_agent":"mcbtodo","agents":{"title":{"disabled":true},"mcbtodo":{"mode":"primary",
            "system":"You are a concise planning assistant. Only use a tool when explicitly requested. Keep user decisions separate from suggestions.",
            "permissions":permissions
        }}
    })
}

fn spawn(
    mut command: Command,
    projection: Option<tempfile::TempDir>,
    before_spawn: impl FnOnce() -> Result<()>,
) -> Result<Running> {
    before_spawn()?;
    Ok(Running {
        child: command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("请安装 bubblewrap 以启动独立的会话环境")?,
        project_group: false,
        _projection: projection,
    })
}

fn mount_work(
    command: &mut Command,
    base: &Path,
    trusted_root: Option<&fs::File>,
) -> Result<Option<tempfile::TempDir>> {
    if let Some(root) = trusted_root {
        let snapshot = projection::snapshot(base, root)?;
        command.arg("--ro-bind").arg(snapshot.path()).arg("/work");
        Ok(Some(snapshot))
    } else {
        let work = base.join("work");
        private(&work)?;
        command.arg("--bind").arg(work).arg("/work");
        Ok(None)
    }
}

// Keep secrets out of argv, the environment and disk. Stdio fd 2 carries
// a sealed anonymous file into bwrap, consumed as a read-only tmpfs mount
// before exec. Standard input and output remain the protocol channels.
fn ephemeral(command: &mut Command, path: &str, contents: &str) -> Result<()> {
    use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
    let mut file = fs::File::from(memfd_create(
        "agent",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?);
    file.write_all(contents.as_bytes())?;
    file.rewind()?;
    fcntl_add_seals(
        &file,
        SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
    )?;
    command
        .stderr(Stdio::from(file))
        .args(["--perms", "0600", "--ro-bind-data", "2", path]);
    Ok(())
}
