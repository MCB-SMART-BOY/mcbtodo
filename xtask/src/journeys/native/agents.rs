//! Offline integration: two user-owned examples, a real PTY and a real
//! resident. No system agent, login, local model or GUI is required.
use super::*;
use crate::smoke::{Terminal, TerminalSize};
use std::num::NonZeroU16;

pub(crate) fn run(bin: &Path, acp: &Path, brief: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let ws = Workspace::new(bin, scratch.path())?;
    let config = ws.paths.config_path().with_file_name("shell-agents.toml");
    let dir = config.parent().context("config directory")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let program = brief.canonicalize()?;
    let data = json!({"agents":{
        "peer":{"program":acp.canonicalize()?,"protocol":"acp","tools":true,"model":"$runtime|openai|mcb-test(openai)"},
        "brief":{"program":program,"protocol":"cli","args":["--text"]},
        "zz-terminal":{"program":program,"protocol":"tui","args":["--tui"]}
    }});
    fs::write(&config, toml::to_string(&data)?)?;
    let installed: Value = serde_json::from_str(&ws.cli(&["agents", "--json"])?)?;
    for (name, protocol) in [("peer", "acp"), ("brief", "cli"), ("zz-terminal", "tui")] {
        ensure!(
            list(&installed)?
                .iter()
                .any(|v| v["name"] == name && v["protocol"] == protocol)
        );
    }
    ensure!(
        !ws.paths.vault_root().exists(),
        "inventory initialized a Vault"
    );
    ws.cli(&["workspace", "init", "新工作室"])?;
    let _service = ws.start()?;
    ws.cli(&["add", "校对报告"])?;
    let owner = shell::cli(&ws, &["whoami"])?;
    let root = text(&owner["scope"])?;
    let mut io = open(&ws, root, "brief")?;
    ensure!(io.turn("/agent zz-terminal")?["ok"] == false);
    let reply = ask(&mut io, "- [ ] 仅本轮", Action::Read)?;
    ensure!(reply["message"] == "brief · 仅本轮", "{reply}");
    ensure!(io.turn("/agent peer")?["ok"] == true);
    ensure!(text(&ask(&mut io, "hello", Action::Read)?["message"])?.contains("新会话"));
    io.finish()?;
    let mut io = open(&ws, root, "peer")?;
    ensure!(text(&ask(&mut io, "again", Action::Read)?["message"])?.contains("已恢复历史"));
    ask(&mut io, "ask-tool", Action::Allow)?;
    ask(&mut io, "ask-tool", Action::Deny)?;
    ask(&mut io, "slow", Action::Stop)?;
    ensure!(io.turn("/agent-access tools off")?["ok"] == true);
    ask(&mut io, "ask-tool", Action::Unauthorized)?;
    ensure!(io.turn("/agent-access tools on")?["ok"] == true);
    ensure!(text(&ask(&mut io, "fresh", Action::Read)?["message"])?.contains("新会话"));
    ensure!(io.turn("/focus 校对报告")?["ok"] == true);
    let draft = ask(&mut io, "--focus 明天截止", Action::Read)?;
    ensure!(text(&draft["message"])?.contains("尚未提交"), "{draft}");
    ensure!(text(&io.turn("/review")?["message"])?.contains("2026-12-19"));
    io.turn("/cancel")?;
    io.finish()?;
    let before = ws.cli(&["workspace", "head"])?;
    let mut command = ws.command("mcbtodo");
    command.args(["tui", "--chat"]).env("NO_COLOR", "1");
    let mut tty = Terminal::start(
        command,
        TerminalSize {
            columns: NonZeroU16::new(110).unwrap(),
            rows: NonZeroU16::new(26).unwrap(),
        },
    )?;
    tty.step("", "F2")?;
    tty.step("未发草稿", "未发草稿")?;
    tty.step("\x1bOQ", "选择输入方式")?;
    tty.step("\x1b[F", "本人身份")?;
    let screen = tty.step("\r", "原文 >")?;
    ensure!(
        !screen.contains("未发草稿"),
        "composer leaked into terminal"
    );
    tty.step("散步\r", "标题 > 散步")?;
    tty.step("/exit\r", "未发草稿")?;
    // The restored draft must remain editable. Clear it explicitly so closing
    // the window does not require discarding unsaved work.
    tty.step("\x15", "输入消息或 / 命令")?;
    tty.step("\x1b", "今日工作台")?;
    tty.quit()?;
    ensure!(before == ws.cli(&["workspace", "head"])?);
    println!(
        "Agent CLI, ACP history, permissions, cancellation, draft and native TUI handoff passed"
    );
    Ok(())
}
