//! Real desktop and provider processes, disposable settings and loopback replies.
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
        connect_existing(&win)?;
        let default_saved = || -> Result<bool> {
            Ok(fs::read_dir(ws.paths.state_dir())?.flatten().any(|e| {
                let file = e.file_name();
                let path = file.to_string_lossy();
                path.starts_with("services-") && path.ends_with(&format!("-{name}.json"))
            }))
        };
        ensure!(!default_saved()?, "one-off connection changed the default");
        win.paste("personal-probe")?;
        let model = native::primary(name);
        send_draft(&win, "personal-probe", model)?;
        if name == "opencode" {
            let original_chat = chat(&ws)?;
            // Selection changes the next destination, never the draft or the archive.
            win.paste("personal-probe 继续")?;
            win.key("ctrl+comma")?;
            win.title("设置")?;
            win.key("Escape")?;
            win.title("会话")?;
            win.key("ctrl+shift+m")?;
            win.paste("27b")?;
            win.key("Return")?;
            win.title("会话")?;
            ensure!(
                chat(&ws)? == original_chat,
                "model selection wrote a message"
            );
            send_draft(&win, "personal-probe 继续", native::SECONDARY)?;

            // A new conversation starts disconnected. Reconnecting takes
            // the configured default, while the first keeps its own choice.
            win.key("ctrl+n")?;
            win.title("会话")?;
            win.key("ctrl+shift+m")?;
            connect_existing(&win)?;
            win.paste("personal-probe 新会话")?;
            send_draft(&win, "personal-probe 新会话", model)?;
            ensure!(chat(&ws)?["id"] != original_chat["id"]);
            // A non-default row in Settings also binds only this conversation.
            win.paste("personal-probe 设置")?;
            win.key("ctrl+comma")?;
            win.title("设置")?;
            win.key("ctrl+f")?;
            win.paste("27b")?;
            win.key("Return")?; // locate the model without sending or activating
            ensure!(!default_saved()?, "a settings search changed the default");
            win.click("477", "813")?;
            poll("explicitly saved default", default_saved)?;
            connect_existing(&win)?;
            send_draft(&win, "personal-probe 设置", native::SECONDARY)?;
            win.click("80", "195")?;
            win.title("会话")?;
            win.paste("personal-probe 切回")?;
            send_draft(&win, "personal-probe 切回", native::SECONDARY)?;
            ensure!(chat(&ws)?["id"] == original_chat["id"]);
            println!(
                "OpenCode: draft survived model selection, conversations kept independent models"
            );
        }
        ensure!(
            ws.cli(&["workspace", "head"])? == head && fs::read_to_string(profile)? == original,
            "chat changed work or personal configuration"
        );
        win.quit_with("ctrl+q")?;
        println!("{name}: desktop connected from the empty agenda and received first reply");
    }
    Ok(())
}

fn connect_existing(win: &Window) -> Result<()> {
    win.title("设置")?;
    // The only configured provider is selected. No separate model setup.
    win.click("1090", "815")?;
    win.title("会话")
}

pub(super) fn chat(ws: &Workspace) -> Result<Value> {
    for entry in fs::read_dir(ws.paths.state_dir())? {
        let path = entry?.path();
        if path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("chats-"))
            && path.extension().is_some_and(|e| e == "json")
        {
            let mut archive: Value = serde_json::from_slice(&fs::read(path)?)?;
            return Ok(archive["entries"][0].take());
        }
    }
    Ok(Value::Null)
}

// The replay server echoes the model from the actual request. Match the
// question and its answer together so an earlier reply cannot pass the test.
fn send_draft(win: &Window, prompt: &str, model: &str) -> Result<()> {
    win.key("Return")?;
    let question = format!("/ask {prompt}");
    let answer = format!("仅限对话 · {model}");
    poll(&format!("desktop reply from {model}"), || {
        let current = chat(win.ws)?;
        let Some(messages) = current["messages"].as_array() else {
            return Ok(false);
        };
        let [.., ask, reply] = messages.as_slice() else {
            return Ok(false);
        };
        if ask["text"] != question || !current["pending"].is_null() {
            return Ok(false);
        }
        ensure!(
            ask["user"] == true
                && reply["user"] == false
                && reply["text"].as_str().is_some_and(|s| s.ends_with(&answer))
                && reply["model"] == model
                && current["last_model"]["label"] == format!("sample/{model}"),
            "expected confirmed model {model} in reply and conversation hint"
        );
        Ok(true)
    })?;
    win.title("会话")
}
