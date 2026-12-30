//! Explicit local destinations. A terminal is a separate, human-operated
//! application. Its stdout is never a response or evidence of a work result.
use super::{AgentProgram, Desk, Profile, Profiles, Protocol};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_platform::WorkspacePaths;
use std::{
    collections::BTreeMap,
    io::IsTerminal,
    path::PathBuf,
    process::{Command, Stdio},
};

const TERMINALS: &[(&str, &[&str])] = &[
    ("codex", &[]),
    ("opencode", &[]),
    ("claude", &[]),
    ("gemini", &[]),
    ("copilot", &[]),
    ("cursor-agent", &[]),
    ("qwen", &[]),
    ("kimi", &[]),
    ("pi", &[]),
    ("omp", &[]),
    ("crush", &[]),
    ("kiro-cli", &["chat"]),
    ("goose", &["session"]),
    ("aider", &[]),
    ("amp", &[]),
    ("agy", &[]),
    ("grok", &[]),
    ("kilo", &[]),
    ("droid", &[]),
    ("vibe", &[]),
    ("auggie", &[]),
    ("cline", &[]),
    ("hermes", &["chat"]),
    ("openhands", &[]),
    ("codebuddy", &[]),
];

// Templates are previews only. In particular, discovery never forwards an
// environment variable just because a package has a recognizable name.
struct Template {
    name: &'static str,
    binary: &'static str,
    protocol: Protocol,
    args: &'static [&'static str],
    key: Option<&'static str>,
}
const PRESETS: &[Template] = &[
    Template {
        protocol: Protocol::Cli,
        name: "claude",
        binary: "claude",
        args: &[
            "-p",
            "--bare",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "",
            "--output-format",
            "text",
        ],
        key: Some("ANTHROPIC_API_KEY"),
    },
    Template {
        protocol: Protocol::Acp,
        name: "gemini",
        binary: "gemini",
        args: &["--acp"],
        key: Some("GEMINI_API_KEY"),
    },
    Template {
        protocol: Protocol::Acp,
        name: "copilot",
        binary: "copilot",
        args: &["--acp"],
        key: Some("COPILOT_GITHUB_TOKEN"),
    },
    Template {
        protocol: Protocol::Acp,
        name: "qwen",
        binary: "qwen",
        args: &[
            "--acp",
            "--safe-mode",
            "--approval-mode",
            "default",
            "--auth-type",
            "openai",
            "--openai-base-url",
            "http://127.0.0.1:1234/v1",
            "--model",
            "local-model",
            "--openai-api-key",
            "local",
        ],
        key: None,
    },
    Template {
        protocol: Protocol::Acp,
        name: "cursor",
        binary: "cursor-agent",
        args: &["acp"],
        key: Some("CURSOR_API_KEY"),
    },
    Template {
        protocol: Protocol::Acp,
        name: "kimi",
        binary: "kimi",
        args: &["acp"],
        key: Some("KIMI_API_KEY"),
    },
    Template {
        protocol: Protocol::Acp,
        name: "kiro",
        binary: "kiro-cli",
        args: &["acp"],
        key: None,
    },
    Template {
        protocol: Protocol::Acp,
        name: "goose",
        binary: "goose",
        args: &["acp"],
        key: None,
    },
    Template {
        protocol: Protocol::Acp,
        name: "kilo",
        binary: "kilo",
        args: &["acp"],
        key: None,
    },
    Template {
        protocol: Protocol::Acp,
        name: "crush",
        binary: "crush",
        args: &["acp"],
        key: None,
    },
    Template {
        protocol: Protocol::Acp,
        name: "agy",
        binary: "agy",
        args: &["acp"],
        key: None,
    },
];

fn locate(paths: &WorkspacePaths, binary: &str) -> Option<PathBuf> {
    [
        PathBuf::from("/usr/bin"),
        PathBuf::from("/usr/local/bin"),
        paths.home_dir().join(".local/bin"),
        paths.home_dir().join(".cargo/bin"),
    ]
    .into_iter()
    .map(|dir| dir.join(binary))
    .find(|p| p.is_file())
}

fn profile(program: PathBuf, protocol: Protocol, args: &[&str]) -> Profile {
    Profile {
        program,
        protocol,
        args: args.iter().copied().map(String::from).collect(),
        env: vec![],
        tools: false,
        timeout_ms: None,
        model: None,
        endpoint: None,
    }
}

pub(super) fn discover(
    paths: &WorkspacePaths,
    mut profiles: BTreeMap<String, Profile>,
) -> BTreeMap<String, Profile> {
    for (name, mode) in [
        ("codex", Protocol::Codex),
        ("opencode", Protocol::OpenCode),
        ("pi", Protocol::Pi),
        ("omp", Protocol::Omp),
    ] {
        let program = PathBuf::from("/usr/bin").join(name);
        if program.is_file() {
            profiles
                .entry(name.into())
                .or_insert_with(|| profile(program, mode, &[]));
        }
    }
    for &(binary, args) in TERMINALS {
        if let Some(program) = locate(paths, binary) {
            profiles
                .entry(format!("{binary}-tui"))
                .or_insert_with(|| profile(program, Protocol::Tui, args));
        }
    }
    profiles
}

impl AgentProgram {
    /// Names of opt-in examples. A template is not an installed program.
    pub fn templates() -> impl Iterator<Item = &'static str> {
        PRESETS.iter().map(|t| t.name)
    }

    /// Produce a fragment for user review without reading the user's login.
    pub fn template(paths: &WorkspacePaths, name: &str) -> Result<String> {
        let preset = PRESETS
            .iter()
            .find(|p| p.name == name)
            .context("未知模板，请运行 mcbtodo agents --templates")?;
        let path = locate(paths, preset.binary)
            .unwrap_or_else(|| PathBuf::from("/usr/bin").join(preset.binary));
        let mut entry = profile(path, preset.protocol, preset.args);
        entry.env.extend(preset.key.map(String::from));
        Ok(format!("[agents.{name}]\n{}", toml::to_string(&entry)?))
    }

    /// Discover executable programs without starting a process or reading login data.
    pub fn installed(paths: &WorkspacePaths) -> Result<Vec<Self>> {
        let mut programs = vec![];
        for (name, p) in Profiles::read(paths)? {
            let Ok(image) = p.executable() else { continue };
            if (p.protocol.local_rpc().is_some()
                && p.rpc_settings().is_err()
                && !(p.protocol.local_rpc() == Some(name.as_str())
                    && p.model.is_none()
                    && p.endpoint.is_none()
                    && p.check_rpc_program().is_ok()))
                || (p.protocol.managed() && (!image.starts_with("/usr") || !p.args.is_empty()))
                || (!matches!(p.protocol, Protocol::Json | Protocol::Tui)
                    && !std::path::Path::new("/usr/bin/bwrap").is_file())
            {
                continue;
            }
            programs.push(Self {
                name,
                protocol: p.protocol.label().into(),
                program: p.program,
            });
        }
        Ok(programs)
    }

    /// Run in the caller's real terminal. Only trusted local configuration
    /// supplies argv. Neither the input buffer nor the workspace is forwarded.
    pub fn run_terminal(paths: &WorkspacePaths, name: &str) -> Result<()> {
        ensure!(
            std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
            "需要交互式终端"
        );
        let status = terminal_command(paths, name, false, None)?
            .status()
            .context("无法启动 Agent 终端")?;
        ensure!(status.success(), "Agent 终端退出，状态 {status}");
        Ok(())
    }
}

fn terminal_command(
    paths: &WorkspacePaths,
    name: &str,
    window: bool,
    expected: Option<&AgentProgram>,
) -> Result<Command> {
    let p = Profiles::read(paths)?
        .remove(name)
        .context("请先用 mcbtodo agents 核对终端名称")?;
    ensure!(p.protocol == Protocol::Tui, "请选择标有 tui 的程序");
    ensure!(
        expected.is_none_or(|selected| selected.protocol == "tui" && p.program == selected.program),
        "终端程序已变化，请重新选择"
    );
    let program = p.executable()?;
    paths.prepare_state()?;
    let work = paths.state_dir().join(format!("terminal-{name}"));
    super::native::private(&work)?;
    let mut command = if window {
        let Some((terminal, flag)) = [
            ("/usr/bin/xdg-terminal-exec", "--"),
            ("/usr/bin/kitty", "--"),
            ("/usr/bin/alacritty", "-e"),
            ("/usr/bin/foot", "--"),
            ("/usr/bin/xterm", "-e"),
        ]
        .into_iter()
        .find(|(path, _)| std::path::Path::new(path).is_file()) else {
            bail!("找不到终端，请运行 mcbtodo agent-tui {name}");
        };
        let mut command = Command::new(terminal);
        command.arg(flag).arg(program);
        command
    } else {
        Command::new(program)
    };
    command.args(p.args).current_dir(work).env_clear();
    // Interactive login is owned by the terminal program. Do not inherit
    // session tickets, model keys, shell startup overrides or the old cwd.
    for key in [
        "PATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TERM",
        "COLORTERM",
        "TERM_PROGRAM",
        "XDG_RUNTIME_DIR",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_CURRENT_DESKTOP",
        "XDG_DATA_DIRS",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.env("HOME", paths.home_dir());
    Ok(command)
}

impl Desk {
    /// Suspend the host TUI before calling. No command, chat or focus data
    /// is written to the subprocess. Recheck the reviewed program first.
    pub fn run_agent_terminal(&self, selected: &AgentProgram) -> Result<()> {
        ensure!(!self.agent_running(), "请先停止当前回复");
        let paths = self.paths.as_ref().context("缺少设备目录")?;
        let status = terminal_command(paths, &selected.name, false, Some(selected))?
            .status()
            .context("无法启动 Agent 终端")?;
        ensure!(status.success(), "Agent 终端退出，状态 {status}");
        Ok(())
    }

    pub(in crate::desk) fn terminal_command(&mut self, name: &str) -> Result<()> {
        if name.is_empty() {
            let list = self
                .agent_programs()?
                .into_iter()
                .filter(|p| p.protocol == "tui")
                .map(|p| format!("{} · {}", p.name, p.program.display()))
                .collect::<Vec<_>>()
                .join("\n");
            self.say(format!("独立终端使用本机账号和个人设置，可能联网计费。不自动发送工作或对话。/agent-tui 名称 打开。\n{list}"));
            return Ok(());
        }
        ensure!(!self.agent_running(), "请先停止当前回复");
        let mut child = terminal_command(
            self.paths.as_ref().context("缺少设备目录")?,
            name,
            true,
            None,
        )?
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("无法打开终端，请运行 mcbtodo agent-tui 名称")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        self.say(format!(
            "已请求打开 {name}。独立终端以本机账号运行，不会把输出写回工作区。"
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::DirBuilderExt};

    #[test]
    fn presets_round_trip_without_discovery_reading_credentials() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let file = paths.config_path().with_file_name(super::super::FILE);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(file.parent().unwrap())?;
        for name in AgentProgram::templates() {
            fs::write(&file, AgentProgram::template(&paths, name)?)?;
            let profile = Profiles::read(&paths)?.remove(name).unwrap();
            assert!(matches!(profile.protocol, Protocol::Acp | Protocol::Cli));
            assert!(!profile.tools);
            if name == "qwen" {
                assert!(
                    profile.env.is_empty(),
                    "loopback example must not forward a personal key"
                );
            }
        }
        assert!(AgentProgram::template(&paths, "unregistered").is_err());
        assert!(!paths.data_dir().exists());
        Ok(())
    }

    #[test]
    fn credentials_and_permissions_require_the_right_transport() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let file = paths.config_path().with_file_name(super::super::FILE);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(file.parent().unwrap())?;
        for fields in [
            "protocol='tui'\ntools=true",
            "protocol='cli'\ntools=true",
            "protocol='cli'\nenv=['MCB_SESSION']",
            "protocol='acp'\nenv=['LD_PRELOAD']",
            "protocol='acp'\nendpoint='http://127.0.0.1:1234/v1'",
            "protocol='tui'\nenv=['OPENAI_API_KEY']",
            "protocol='acp'\nmodel=\"bad\\u0000\"",
        ] {
            fs::write(
                &file,
                format!("[agents.helper]\nprogram='/usr/bin/cat'\n{fields}"),
            )?;
            assert!(Profiles::read(&paths).is_err(), "{fields}");
        }
        Ok(())
    }

    #[test]
    fn terminal_uses_only_reviewed_program_and_fixed_arguments() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let file = paths.config_path().with_file_name(super::super::FILE);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(file.parent().unwrap())?;
        fs::write(
            &file,
            "[agents.demo]\nprogram='/usr/bin/cat'\nprotocol='tui'\nargs=['one two', '$HOME']",
        )?;
        let selected = AgentProgram::installed(&paths)?
            .into_iter()
            .find(|p| p.name == "demo")
            .unwrap();
        let command = terminal_command(&paths, "demo", false, Some(&selected))?;
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["one two", "$HOME"]);
        assert!(
            command
                .get_current_dir()
                .unwrap()
                .starts_with(paths.state_dir())
        );
        assert!(
            !command
                .get_envs()
                .any(|(key, _)| key == "MCB_SESSION" || key == "OPENAI_API_KEY")
        );
        fs::write(
            &file,
            "[agents.demo]\nprogram='/usr/bin/true'\nprotocol='tui'",
        )?;
        assert!(terminal_command(&paths, "demo", false, Some(&selected)).is_err());
        fs::write(
            &file,
            "[agents.demo]\nprogram='/usr/bin/cat'\nprotocol='text'",
        )?;
        assert!(terminal_command(&paths, "demo", false, None).is_err());
        Ok(())
    }
}
