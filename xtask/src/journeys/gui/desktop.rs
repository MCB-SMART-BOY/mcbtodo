//! Exercise the installed desktop entry without a user bus or a prepared Vault.
use super::*;

pub(super) fn run(scratch: &Path, bin_dir: &Path, gui: &Path) -> Result<()> {
    // The GUI locates its siblings via current_exe. Symlinks would resolve
    // back to the build tree, or potentially to the host's installation.
    let bin = scratch.join("bin");
    fs::create_dir(&bin)?;
    for (name, source) in [
        ("mcbtodo-gui", gui.to_owned()),
        ("mcbtodo-daemon", bin_dir.join("mcbtodo-daemon")),
        ("mcb", bin_dir.join("mcb")),
    ] {
        let source = source.canonicalize()?;
        let target = bin.join(name);
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(source, target)?;
        }
    }
    let ws = Workspace::new(&bin, &scratch.join("desktop"))?;
    let binary = bin.join("mcbtodo-gui");
    let open = || Window::launch(&ws, &binary, &["--setup"]);
    let head = || -> Result<Value> { Ok(serde_json::from_str(&ws.cli(&["workspace", "head"])?)?) };
    let stopped = || {
        poll("attached daemon exit", || {
            Ok(!ws.paths.socket_path().try_exists()?)
        })
    };
    let win = open()?;
    win.title("首次启动")?;
    ensure!(
        !ws.paths.vault_root().join(".mcb").try_exists()?
            && !ws.paths.socket_path().try_exists()?,
        "created a workspace or started a service before consent"
    );
    win.viewport("1360", "860")?;
    // The temporary path can wrap on another line. Activate the primary
    // action via its default key, independent of the size of the path.
    win.key("Return")?;
    win.title("工作台")?;
    let initial = head()?;
    ensure!(
        initial["seq"] == 0 && ws.paths.socket_path().exists(),
        "expected an empty live workspace"
    );
    win.click("790", "516")?;
    win.paste("准备首次评审")?;
    win.click("958", "573")?;
    win.title("工作台")?;
    let id = ws.cli(&["show", "准备首次评审", "--ids"])?;
    let id = id.trim();
    let show = || ws.json(&["show", id]);
    let added = show()?;
    ensure!(
        added["cursor"]["seq"] == 1 && added["rows"][0]["item"]["block"].is_null(),
        "new work unexpectedly scheduled"
    );

    // No --date for the desktop command. The isolated session uses TZ=UTC.
    let date = text(&added["date"])?;
    win.click("1152", "192")?;
    // Presets edit locally. Cancel must not consume a workspace version.
    win.click("1238", "406")?;
    win.click("1307", "468")?;
    // The bottom controls only change the layout. Reopening the editor
    // restores its local time and duration until the user cancels.
    for x in ["1338", "22", "22", "1338"] {
        win.click(x, "840")?;
    }
    win.click("1250", "514")?;
    ensure!(
        head()?["seq"] == 1,
        "cancelled a draft but wrote a time block"
    );
    win.key("t")?;
    win.paste_at_cursor("09:30")?;
    win.xdo(&["key", "Tab"])?;
    win.paste_at_cursor("11:15")?;
    win.key("Return")?;
    win.title("工作台")?;
    poll("direct schedule", || Ok(head()?["seq"] == 2))?;
    let scheduled = show()?;
    let item = &scheduled["rows"][0]["item"];
    ensure!(
        scheduled["cursor"]["seq"] == 2
            && item["status"] == "todo"
            && item["block"]["start"] == format!("{date}T09:30:00Z")
            && item["block"]["end"] == format!("{date}T11:15:00Z"),
        "unexpected schedule {scheduled}"
    );
    win.quit_with("ctrl+q")?;
    stopped()?;

    // Only interrupt a child we explicitly started. The GUI must recover
    // from a stale endpoint without changing the root or replaying a write.
    let mut service = ws.start()?;
    let win = open()?;
    win.title("工作台")?;
    service.stop()?;
    win.title("工作台 · 重连中")?;
    // The settings route owns its key bindings. Reconnect here without
    // leaving the page, then check the original work and cursor.
    win.viewport("1360", "860")?;
    win.key("ctrl+comma")?;
    win.title("设置 · 重连中")?;
    win.click("70", "210")?;
    win.xdo(&["key", "F5"])?;
    win.title("设置")?;
    win.key("Escape")?;
    win.title("工作台")?;
    ensure!(
        head()? == scheduled["cursor"],
        "reconnect changed workspace or cursor"
    );
    win.key("e")?;
    win.paste("后续评审")?;
    win.key("Return")?;
    poll("renamed", || {
        Ok(show()?["rows"][0]["item"]["title"] == "后续评审")
    })?;
    win.key("u")?;
    poll("undid rename", || {
        Ok(show()?["rows"][0]["item"]["title"] == "准备首次评审")
    })?;
    win.key("Page_Down")?;
    win.key("m")?;
    win.paste("14:00")?;
    win.xdo(&["key", "Tab"])?;
    win.paste_at_cursor("15:30")?;
    win.key("Return")?;
    let tomorrow = date.parse::<chrono::NaiveDate>()?.succ_opt().unwrap();
    poll("carry forward to tomorrow", || {
        Ok(show()?["rows"][0]["item"]["block"]["start"] == format!("{tomorrow}T14:00:00Z"))
    })?;
    win.key("u")?;
    poll("restore yesterday's schedule", || {
        Ok(show()?["rows"][0]["item"]["block"] == item["block"])
    })?;
    win.xdo(&["key", "g"])?;
    win.key("g")?;
    for key in ["F6", "F7", "F8", "F9", "F10", "F5", "F4", "F4"] {
        win.key(key)?;
    }
    win.key("x")?;
    poll("desktop completion", || {
        Ok(show()?["rows"][0]["item"]["status"] == "completed")
    })?;
    let completed = show()?;
    let cursor = &completed["cursor"];
    ensure!(
        cursor["root"] == initial["root"]
            && cursor["epoch"] == initial["epoch"]
            && cursor["seq"] == 7
            && completed["rows"][0]["item"]["block"] == item["block"],
        "completion lost the original schedule or workspace"
    );
    win.quit_with("ctrl+q")?;
    stopped()?;
    let win = open()?;
    win.title("工作台")?;
    let reopened = show()?;
    ensure!(
        reopened["cursor"] == *cursor
            && reopened["rows"][0]["item"] == completed["rows"][0]["item"],
        "reopening the desktop changed committed work"
    );
    win.quit_with("ctrl+q")?;
    stopped()?;

    // After restore, both directories have the same root identity. Their
    // different epochs let the CLI prove which copy the desktop selected.
    let backup = scratch.join("backup");
    let backup = backup.to_str().context("backup path")?;
    let archive = ws.cli(&["backup", backup])?;
    let win = Window::launch(&ws, &binary, &["--choose", "--vault", backup])?;
    win.title("恢复工作区")?;
    ensure!(head()? == *cursor, "switched before confirming restore");
    win.key("Return")?;
    win.title("工作台")?;
    let restored = head()?;
    ensure!(
        restored["root"] == cursor["root"]
            && restored["epoch"] != cursor["epoch"]
            && restored["seq"] == 8
            && show()?["rows"][0]["item"] == completed["rows"][0]["item"],
        "restore did not retain the work in a new epoch"
    );
    // Change the send key in settings. Exercise it after a full process restart.
    win.viewport("1360", "860")?;
    win.key("ctrl+comma")?;
    win.title("设置")?;
    win.key("ctrl+f")?;
    win.paste("换行")?;
    win.key("Return")?;
    win.click("1099", "282")?; // Ctrl Enter at device level
    win.click("610", "158")?; // Scope
    win.click("1019", "282")?; // override with Enter
    win.click("669", "158")?; // Conversation inherits the scope
    win.click("610", "158")?;
    win.click("944", "282")?; // remove the scope override
    win.key("ctrl+f")?;
    win.paste("工具审批")?;
    win.key("Return")?;
    win.click("1125", "343")?; // restrict work attachments for this User + Scope
    let attachments_blocked = || -> Result<bool> {
        for entry in fs::read_dir(ws.paths.state_dir())? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("agent-access-")
            {
                let rules: Value = serde_json::from_slice(&fs::read(entry.path())?)?;
                if rules["block_focus"] == true {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    };
    poll("work attachment restriction saved", attachments_blocked)?;
    win.key("ctrl+f")?;
    win.paste("没有这项设置")?;
    win.key("Escape")?; // close only the settings search
    win.title("设置")?;
    win.key("Escape")?;
    win.title("工作台")?;
    ensure!(head()? == restored, "settings changed the workspace");
    win.quit_with("ctrl+q")?;
    stopped()?;
    let original = ws.paths.vault_root();
    let source = ws.cli(&[
        "--vault",
        original.to_str().context("original path")?,
        "workspace",
        "head",
    ])?;
    ensure!(
        serde_json::from_str::<Value>(&source)? == *cursor
            && ws.cli(&["backup", "--verify", backup])? == archive,
        "restore modified the source or the archive"
    );
    let win = open()?;
    win.title("工作台")?;
    ensure!(head()? == restored, "reopened the wrong copy after restore");
    ensure!(
        attachments_blocked()?,
        "lost local restriction after restart"
    );
    win.key("ctrl+l")?;
    win.title("会话")?;
    win.viewport("1360", "860")?;
    win.paste("完成评审")?;
    // Interrupt an in-progress title edit. Enter should save the name,
    // with the unfinished multiline note still in the composer.
    win.click("453", "83")?;
    win.paste("评审记录")?;
    win.key("ctrl+comma")?;
    win.title("设置")?;
    win.key("Escape")?;
    win.title("会话")?;
    win.key("Return")?;
    poll("restored chat title editor", || {
        Ok(connect::chat(&ws)?["title"] == "评审记录")
    })?;
    let before = connect::chat(&ws)?;
    win.xdo(&["key", "Return"])?;
    win.paste_at_cursor("明天跟进")?;
    ensure!(connect::chat(&ws)? == before, "Enter submitted a draft");
    win.key("ctrl+Return")?;
    poll("Ctrl Enter sent one multiline note after restart", || {
        let chat = connect::chat(&ws)?;
        Ok(chat["messages"][0]["user"] == true
            && chat["messages"][0]["text"] == "完成评审\n明天跟进")
    })?;
    ensure!(head()? == restored, "a local note changed the workspace");
    win.quit_with("ctrl+q")?;
    stopped()
}

pub(super) fn decisions(ws: &Workspace, gui: &Path) -> Result<()> {
    ws.cli(&["workspace", "init", "排期"])?;
    let _daemon = ws.start()?;
    ws.cli(&["workspace", "scope", "Review"])?;
    let a = ws.cli(&["add", "Alpha", "--ids"])?;
    let b = ws.cli(&["add", "Bravo", "--ids"])?;
    let item = |id: &str| -> Result<Value> {
        Ok(ws.json(&["show", id.trim()])?["rows"][0]["item"].take())
    };
    let both_empty =
        || -> Result<bool> { Ok(item(&a)?["block"].is_null() && item(&b)?["block"].is_null()) };
    let win = Window::open(ws, gui, &["--timezone", "UTC"])?;
    win.title("工作台")?;
    // Scope navigation and a round trip through every representation must
    // never publish anything or silently change the target of the next edit.
    let original = ws.cli(&["workspace", "head"])?;
    for key in ["Down", "F8", "F9", "F10", "ctrl+shift+s", "Down", "Return"] {
        win.key(key)?;
    }
    win.title("工作台")?;
    win.key("alt+Left")?;
    win.title("工作台")?;
    for key in ["F8", "F5"] {
        win.key(key)?;
    }
    ensure!(
        ws.cli(&["workspace", "head"])? == original,
        "navigation wrote to the workspace"
    );
    // An unfinished form is bound to its scope and item, even when a
    // different scope has no work. The next Enter must still target Bravo.
    win.key("e")?;
    win.paste("Bravo updated")?;
    for key in [
        "ctrl+s", "Down", "Return", "ctrl+s", "Up", "Return", "Escape", "Return",
    ] {
        win.key(key)?;
    }
    poll("scoped edit preserved", || {
        Ok(item(&b)?["title"] == "Bravo updated" && item(&a)?["title"] == "Alpha")
    })?;
    win.key("u")?;
    poll("undo scoped edit", || Ok(item(&b)?["title"] == "Bravo"))?;
    // Restoring a location or closing an overlay never writes to the Vault.
    let unchanged = ws.cli(&["workspace", "head"])?;
    for k in [
        "space", "Down", "Escape", "F1", "Escape", "ctrl+h", "Escape", "ctrl+l",
    ] {
        win.key(k)?;
    }
    win.title("会话")?;
    win.key("alt+Left")?;
    win.title("工作台")?;
    win.key("ctrl+i")?;
    win.title("会话")?;
    win.key("ctrl+o")?;
    win.title("工作台")?;
    ensure!(
        ws.cli(&["workspace", "head"])? == unchanged,
        "browsing committed an edit"
    );
    win.key("ctrl+shift+z")?;
    poll("redo scoped edit", || {
        Ok(item(&b)?["title"] == "Bravo updated")
    })?;
    win.key("ctrl+z")?;
    poll("undo after redo", || Ok(item(&b)?["title"] == "Bravo"))?;
    win.key("Up")?;
    // Choose B first. Order must survive the preview and publish together.
    for key in [
        "Down", "v", "Up", "space", "F9", "F10", "F8", "F5", "Return", "Return",
    ] {
        win.key(key)?;
    }
    win.title("共享计划 · 草案")?;
    for key in ["F8", "F10", "F5"] {
        win.key(key)?;
        win.title("共享计划 · 草案")?;
    }
    ensure!(both_empty()?, "draft leaked into the schedule");
    win.key("Return")?;
    win.title("共享计划 · 待提交")?;
    ensure!(both_empty()?, "review leaked into the schedule");
    win.key("ctrl+Return")?;
    win.title("工作台 · 已提交")?;
    ensure!(
        item(&b)?["block"]["start"] == format!("{}T09:00:00Z", mcp::DATE)
            && item(&a)?["block"]["start"] == format!("{}T10:00:00Z", mcp::DATE),
        "batch schedule out of selection order"
    );
    win.key("ctrl+p")?;
    win.key("Return")?;
    win.title("共享计划 · 待撤回")?;
    win.key("ctrl+Return")?;
    win.title("工作台 · 已撤回")?;
    ensure!(both_empty()?, "batch undo left one of the two blocks");
    // Resolve focus by search, not by depending on the order after undo.
    let select = |name: &str| -> Result<()> {
        win.key("ctrl+k")?;
        win.paste(name)?;
        win.key("Return")?;
        win.key("F5")
    };
    select("Alpha")?;
    win.key("t")?;
    win.key("Return")?;
    poll("first reservation", || Ok(!item(&a)?["block"].is_null()))?;
    select("Bravo")?;
    win.key("t")?;
    win.key("Return")?;
    win.title("共享计划 · 待提交")?;
    ensure!(
        item(&b)?["block"].is_null(),
        "conflicting schedule published before approval"
    );
    win.key("ctrl+Return")?;
    win.title("工作台 · 已提交")?;
    ensure!(
        item(&a)?["block"] == item(&b)?["block"],
        "overlap not honored after approval"
    );
    // A local date preview is disposable. Moving and undoing the entire group
    // must never depend on which row happens to be focused the next morning.
    select("Alpha")?;
    for key in ["v", "j", "m", "Right", "Escape", "m", "Return"] {
        win.key(key)?;
    }
    win.title("共享计划 · 草案")?;
    let original = item(&a)?["block"].clone();
    ensure!(
        original == item(&b)?["block"] && original["start"] == format!("{}T09:00:00Z", mcp::DATE),
        "shift applied before review"
    );
    win.key("Return")?;
    win.key("ctrl+Return")?;
    win.title("工作台 · 已提交")?;
    let moved = item(&a)?["block"].clone();
    let next = chrono::NaiveDate::parse_from_str(mcp::DATE, "%F")?
        .succ_opt()
        .unwrap();
    ensure!(
        moved["start"] == format!("{next}T09:00:00Z") && moved == item(&b)?["block"],
        "time gap changed on shift"
    );
    win.key("Page_Down")?;
    win.key("u")?;
    win.title("共享计划 · 待撤回")?;
    ensure!(item(&b)?["block"] == moved, "undo skipped review");
    win.key("ctrl+Return")?;
    win.title("工作台 · 已撤回")?;
    ensure!(
        item(&a)?["block"] == original && item(&b)?["block"] == original,
        "undo did not restore both blocks"
    );
    win.key("ctrl+shift+z")?;
    win.title("共享计划 · 待重做")?;
    ensure!(item(&a)?["block"] == original, "redo skipped review");
    win.key("Escape")?;
    win.title("共享计划 · 草案")?;
    ensure!(item(&b)?["block"] == original, "cancel published a redo");
    win.key("Escape")?;
    win.key("ctrl+shift+z")?;
    win.title("共享计划 · 待重做")?;
    win.key("ctrl+Return")?;
    win.title("工作台 · 已提交")?;
    ensure!(
        item(&a)?["block"] == moved && item(&b)?["block"] == moved,
        "incomplete redo"
    );
    // A clock-only replacement in a populated form uses the target date.
    select("Alpha")?;
    win.key("ctrl+shift+p")?;
    win.paste("plan +2d")?;
    win.key("Return")?;
    win.paste("12:00")?;
    win.xdo(&["key", "Tab"])?;
    win.paste_at_cursor("13:00")?;
    win.key("Return")?;
    let target = next + chrono::Days::new(2);
    poll("relative move keeps target date", || {
        Ok(item(&a)?["block"]["start"] == format!("{target}T12:00:00Z"))
    })?;
    ensure!(item(&b)?["block"] == moved, "command changed another row");
    win.quit_with("ctrl+q")
}
