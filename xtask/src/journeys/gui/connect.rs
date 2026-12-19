//! First question through the real desktop, a real provider process and
//! a loopback reply. Use only the existing settings in a temporary home.
use super::*;

pub(crate) fn connect(bin_dir: &Path, gui: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let endpoint = native::replay()?;
    for name in ["codex", "opencode"] {
        let ws = Workspace::new(bin_dir, &scratch.path().join(name))?;
        let (profile, original) = native::fixture(&ws, name, &endpoint)?;
        ws.cli(&["workspace", "init", "我的工作"])?;
        let _daemon = ws.start()?;
        let head = ws.cli(&["workspace", "head"])?;
        let win = Window::open(&ws, gui, &["--timezone", "UTC"])?;
        win.title("工作台")?;
        win.viewport("1360", "860")?;
        // The connection link sits below the first-work action in the main pane.
        win.click("790", "592")?;
        win.title("会话")?;
        // The only configured provider is selected. No separate model setup.
        win.click("1290", "825")?;
        poll("device-only provider selection", || {
            Ok(fs::read_dir(ws.paths.state_dir())?.flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .ends_with(&format!("-{name}.json"))
            }))
        })?;
        win.title("会话")?;
        win.paste("personal-probe")?;
        win.key("Return")?;
        poll("first provider reply", || {
            for entry in fs::read_dir(ws.paths.state_dir())? {
                let path = entry?.path();
                if path
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with("chats-"))
                    && path.extension().is_some_and(|e| e == "json")
                {
                    let archive: Value = serde_json::from_slice(&fs::read(path)?)?;
                    if let Some(messages) = archive["entries"][0]["messages"].as_array()
                        && messages.iter().any(|m| {
                            m["user"] == false
                                && m["text"].as_str().is_some_and(|s| s.contains("仅限对话"))
                        })
                    {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })
        .with_context(|| format!("no reply from {name} in desktop conversation"))?;
        ensure!(
            ws.cli(&["workspace", "head"])? == head && fs::read_to_string(profile)? == original,
            "first question changed work or personal configuration"
        );
        win.quit_with("ctrl+q")?;
        println!("{name}: desktop connected from the empty agenda and received first reply");
    }
    Ok(())
}
