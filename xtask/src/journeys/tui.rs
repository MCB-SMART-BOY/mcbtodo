use super::*;
use crate::smoke::{Terminal, TerminalSize};
use std::num::NonZeroU16;

// First launch, choosing a root, and reconnecting can start an attached
// service. Hide any system installation from these disposable sessions
// without altering service discovery or the Worker's runtime checks.
fn attached_command(ws: &Workspace) -> Result<Command> {
    let units = "/usr/lib/systemd/user";
    if !Path::new(units)
        .join("mcbtodo-daemon.service")
        .try_exists()?
    {
        return Ok(ws.command("mcbtodo"));
    }
    let mut command = ws.configure(Command::new("/usr/bin/bwrap"));
    command.args(["--die-with-parent", "--dev", "/dev", "--proc", "/proc"]);
    for path in ["/usr", "/bin", "/lib", "/lib64", "/etc", "/nix/store"] {
        command.args(["--ro-bind-try", path, path]);
    }
    let home = ws.paths.home_dir();
    command
        .args(["--tmpfs", units, "--tmpfs", "/tmp", "--ro-bind"])
        .arg(&ws.bin)
        .arg(&ws.bin)
        .arg("--bind")
        .arg(home)
        .arg(home)
        .arg("--chdir")
        .arg(home)
        .arg("--")
        .arg(ws.bin.join("mcbtodo"));
    Ok(command)
}

fn open(ws: &Workspace, args: &[&str], cols: u16, rows: u16) -> Result<Terminal> {
    terminal(ws.command("mcbtodo"), args, cols, rows)
}

fn terminal(mut command: Command, args: &[&str], cols: u16, rows: u16) -> Result<Terminal> {
    let size = TerminalSize {
        columns: NonZeroU16::new(cols).context("columns")?,
        rows: NonZeroU16::new(rows).context("rows")?,
    };
    command.arg("tui").args(args).env("NO_COLOR", "1");
    Terminal::start(command, size)
}

fn edits(ws: &Workspace) -> Result<()> {
    let _service = ws.init_ui()?;
    let mut narrow = open(ws, &["--date", "2026-12-18"], 28, 6)?;
    narrow.step("", ":add")?;
    narrow.step(" n", "Work title")?;
    narrow.step("开始写草稿：跨部门研究论文请审阅", "请审阅")?;
    narrow.step("\x1b", ":add")?;
    narrow.quit()?;
    ensure!(
        ws.cli(&["next", "--ids"])?.is_empty(),
        "cancelled narrow edit persisted"
    );

    let mut t = open(ws, &["--date", "2026-12-18"], 104, 15)?;
    t.step("", ":add")?;
    t.step(":add 设计草稿\ry", "Added")?;
    t.step(":after 发布说明\ry", "[blocked]")?;
    t.step(":done\r", "Blocked")?;
    t.step("\r", "s schedule row")?;
    t.step("s", "HH:MM")?;
    t.step("\x1b", "› ! 设计草稿")?;
    t.step("s09:00 10:00\r", "Conflicts  0")?;
    t.step("y", "› 09:00–10:00")?;
    t.step(":due 2026-12-20\ry", "Due 2026-12-20")?;
    t.step(":move 11:00 12:00\r", "Conflicts  0")?;
    ws.cli(&["due", "设计草稿", "2026-12-21"])?;
    t.step("y", "Revision changed")?;
    t.step("\x1b", "09:00–10:00")?;
    t.step(":move 11:00 12:00\r", "Due  2026-12-21")?;
    t.step("y", "› 11:00–12:00")?;
    t.step(":schedule 11:15 12:15\r", "Conflicts  1")?;
    t.step("\x1b", "11:00–12:00")?;
    let a = ws.cli(&["show", "设计草稿", "--ids"])?;
    ensure!(
        list(&ws.show(a.trim())?["blocks"])?.len() == 1,
        "conflicting preview published"
    );
    // A time alone also appears in the preview. Wait for focus to return
    // to the committed calendar row before issuing another command.
    t.step(":schedule 17:00 18:00\ry", "› 17:00–18:00")?;
    t.step(":move 08:00 08:30\ry", "› 08:00–08:30")?;
    t.step(":done\ry", "Unlocked  1")?;
    t.step("", "→ 发布说明")?;
    t.step("\r", "[done]")?;
    ensure!(
        ws.cli(&["next", "--ids"])? == ws.cli(&["show", "发布说明", "--ids"])?,
        "dependent missing after completion"
    );
    t.step(":inbox 回访\ry", "Captured")?;
    t.step(":inbox file\ry", "Added")?;
    t.step(":due 2026-12-22\ry", "Due 2026-12-22")?;
    t.step(":due clear\ry", "Due date cleared")?;
    t.quit()?;

    let mut utc = open(ws, &["--date", "2026-12-18", "--timezone", "UTC"], 104, 15)?;
    utc.step("", ":add")?;
    utc.step(":add 工作区时间\ry", "Added")?;
    utc.step(
        ":schedule 10:00 10:30\r",
        "Workspace Asia/Shanghai · Calendar UTC",
    )?;
    utc.step("y", "02:00–02:30")?;
    utc.quit()?;
    ensure!(
        ws.cli(&["show", "工作区时间"])?.contains("10:00:00+08:00"),
        "workspace time changed with display override"
    );
    Ok(())
}

fn resume(ws: &Workspace) -> Result<()> {
    let mut service = ws.init_ui()?;
    let id = ws.cli(&["add", "编写手册", "--ids"])?;
    let id = id.trim();
    ws.cli(&["schedule", id, "2026-12-18T09:00", "10:00"])?;
    ws.cli(&["due", id, "2026-12-18"])?;
    let other = ws.cli(&["add", "准备插图", "--ids"])?;
    ws.cli(&["add", "递交手册", "--after", id])?;
    ws.cli(&["add", "已办事项"])?;
    ws.cli(&["done", "已办事项"])?;
    service.stop()?;
    service = ws.start()?;
    let mut t = open(ws, &["--date", mcp::DATE], 112, 15)?;
    t.step("", ":review")?;
    let screen = t.step(
        " b",
        "编写手册 · overdue 2026-12-18 · yesterday 09:00 · unscheduled",
    )?;
    ensure!(!screen.contains("已办事项"), "completed item on review");
    t.step("", "递交手册 · blocked · unscheduled")?;
    t.step("m10:00 11:00\r", "New  2026-12-19 10:00")?;
    t.step("", "Old  2026-12-18 09:00")?;
    let file = ws.unit(id)?;
    mcp::append(&file, "Extra details from another editor.")?;
    t.step("y", "Revision changed")?;
    t.step("r", "› 编写手册")?;
    t.step("m10:00 11:00\r", "New  2026-12-19 10:00")?;
    t.step("y", "10:00–11:00")?;
    t.step(":unschedule\r", "Remove only this time block")?;
    t.step("y", "Time block removed")?;
    ensure!(
        list(&ws.show(id)?["blocks"])?.is_empty(),
        "unschedule failed"
    );
    service.stop()?;
    let _restarted = ws.start()?;
    t.step(":undo\r", "History and external effects remain.")?;
    t.step("y", "Edit undone")?;
    t.step(":edit 修订手册\ry", "Renamed · 修订手册")?;
    ensure!(
        ws.show(id)?["item"]["title"] == "修订手册",
        "rename lost identity"
    );
    t.step(":depend 准备插图\r", "准备插图 → 修订手册")?;
    t.step("y", "Prerequisite added")?;
    ensure!(ws.cli(&["why", id, "--ids"])? == other, "wrong blocker");
    t.step(":undepend 准备插图\ry", "Prerequisite removed")?;
    t.step(":done\ry", "→ 递交手册")?;
    t.step("\x1b", "Graph  2026-12-19")?;
    t.step(":reopen\r", "Dependents can become blocked")?;
    t.step("y", "Reopened")?;
    ensure!(
        ws.cli(&["why", "递交手册", "--ids"])?.trim() == id,
        "reopen did not reblock"
    );
    t.step(":due --clear\ry", "Due date cleared")?;
    t.step(":review\r", "准备插图 · unscheduled")?;
    t.step("\x1b", "Graph  2026-12-19")?;
    t.quit()?;
    ensure!(
        fs::read_to_string(file)?.contains("Extra details from another editor."),
        "external edit lost"
    );
    Ok(())
}

fn plans(ws: &Workspace) -> Result<()> {
    let mut service = ws.init_ui()?;
    let board = Board::seed(ws)?;
    let meeting = ws.cli(&["add", "周会", "--ids"])?;
    let meeting = meeting.trim();
    ws.cli(&["schedule", meeting, "2026-12-19T08:00", "08:30"])?;
    let mut narrow = open(ws, &["--workbench", "--date", mcp::DATE], 24, 5)?;
    narrow.step("", "整理报告")?;
    narrow.step("p", "Draft")?;
    narrow.step("\r", "Plan !")?;
    narrow.step("\x1b[6~", "10:00")?;
    drop(narrow);
    let mut t = open(ws, &["--workbench", "--date", mcp::DATE], 118, 21)?;
    t.step("", "Timeline")?;
    t.step("p", "Draft  MCP")?;
    t.step("\r", "! Conflict")?;
    t.step("e10:30 11:15\r", "0 conflicts")?;
    t.step("\x1b[F ", "2/3 included")?;
    let shown = t.step("\r", "Apply selected changes?")?;
    ensure!(
        !shown.contains("发送报告") && board.check(ws, "draft")?,
        "skipped item in preview"
    );
    let shown = ws.json(&["plan", "show", &board.plan])?;
    ws.cli(&[
        "plan",
        "revise",
        &board.plan,
        "--proof",
        text(&shown["proof"])?,
        "--time",
        "2",
        "2026-12-19T11:15",
        "11:55",
    ])?;
    t.step("y", "CHECK")?;
    ensure!(board.check(ws, "draft")?, "stale draft applied");
    t.step("r", "Enter review")?;
    t.step("\r", "11:55")?;
    t.step("y", "Batch applied")?;
    ensure!(board.check(ws, "applied")?, "plan failed");
    t.step("b", "11:15–11:55")?;
    service.stop()?;
    let _restarted = ws.start()?;
    t.step("p\ru", "Undo batch?")?;
    t.step("y", "Batch undone")?;
    ensure!(board.check(ws, "undone")?, "undo failed");
    t.step("b", "Timeline")?;
    t.step("\x1b[Hm15:00 16:00\r", "Draft saved")?;
    t.step("+\x1b[D\x1b[Hd2026-12-21\r", "2/2 included")?;
    t.step("\r", "Apply selected changes?")?;
    t.step("\x1b", "Enter review")?;
    t.step("\x1b", "Draft  TUI")?;
    t.step("\x1b", "Timeline")?;
    let plans = ws.json(&["plan", "list"])?;
    let plan = list(&plans["plans"])?
        .iter()
        .find(|p| p["source"] == "TUI")
        .context("TUI draft")?;
    let id = text(&plan["id"])?;
    let read = || ws.json(&["plan", "show", id]);
    ensure!(
        read()?["status"] == "draft" && read()?["rows"][1]["id"] == meeting,
        "wrong draft after escape"
    );
    t.step("p\x1b[H\r\r", "Apply selected changes?")?;
    let file = ws.unit(&board.report)?;
    mcp::append(&file, "Edited elsewhere.")?;
    let expected = fs::read(&file)?;
    t.step("y", "CHECK")?;
    ensure!(
        read()?["status"] == "draft" && !list(&read()?["issues"])?.is_empty(),
        "missed external edit"
    );
    t.step("r", "! Issue")?;
    t.step("\x1b[H ", "1/2 included")?;
    t.step("\r", "Apply selected changes?")?;
    t.step("y", "Batch applied")?;
    ensure!(
        ws.show(meeting)?["item"]["deadline"]["value"] == "2026-12-21",
        "user-edited deadline"
    );
    t.step("u", "Undo batch?")?;
    t.step("y", "Batch undone")?;
    ensure!(
        read()?["status"] == "undone"
            && fs::read(file)? == expected
            && ws.show(meeting)?["item"].get("deadline") == Some(&Value::Null),
        "undo did not preserve external edit"
    );
    t.step("b", "Timeline")?;
    t.step("\x1b", "Day  2026-12-19")?;
    t.quit()
}

fn single_items(ws: &Workspace) -> Result<()> {
    ws.cli(&["workspace", "init", "工作安排"])?;
    let mut service = ws.start()?;
    let mut t = terminal(attached_command(ws)?, &["--date", mcp::DATE], 108, 24)?;
    t.step("", "按 a 添加第一项工作")?;
    t.step("a核对清单\r", "已添加工作")?;
    let first = ws.cli(&["show", "核对清单", "--ids"])?;
    let first = first.trim();
    let show = |id| ws.json(&["show", id]);
    t.step("e校对报告\r", "已更新标题")?;
    t.step("d2026-12-19\r", "已设置截止日期")?;
    t.step("t09:00 10:00\r", "已更新安排")?;
    let record = show(first)?;
    let item = &record["rows"][0]["item"];
    ensure!(
        item["title"] == "校对报告"
            && item["due"] == mcp::DATE
            && item["block"]["start"] == "2026-12-19T09:00:00Z",
        "direct edits lost the selected item"
    );
    t.step("m11:00 12:00\r", "11:00–12:00")?;
    t.step("\x1b[6~", "昨日未完")?;
    t.step("m09:00 10:00\r", "已更新安排")?;
    ensure!(
        show(first)?["rows"][0]["item"]["block"]["start"] == "2026-12-20T09:00:00Z",
        "move did not use the displayed date"
    );
    t.step("n", "已取消排期")?;
    ensure!(show(first)?["rows"][0]["item"]["block"].is_null());
    t.step("u", "已撤回")?;
    t.step("x", "已完成")?;
    ensure!(show(first)?["rows"][0]["item"]["status"] == "completed");
    t.step("u", "已撤回")?;
    ensure!(show(first)?["rows"][0]["item"]["block"]["start"] == "2026-12-20T09:00:00Z");

    t.step("a回访\r", "已添加工作")?;
    let second = ws.cli(&["show", "回访", "--ids"])?;
    let second = second.trim();
    t.step("t09:30 10:30\r", "已更新安排")?;
    ensure!(
        show(first)?["rows"][0]["item"]["block"]["start"] == "2026-12-20T09:00:00Z"
            && show(second)?["rows"][0]["item"]["block"]["start"] == "2026-12-20T09:30:00Z",
        "parallel schedules should both be saved"
    );

    t.step("a记录反馈", "记录反馈")?;
    service.stop()?;
    t.step("", "离线")?;
    t.step("\x1b[15~", "Enter 添加")?;
    ensure!(
        ws.cli(&["next", "--ids"])?.lines().count() == 2,
        "reconnect replayed input"
    );
    t.step("\r", "已添加工作")?;
    ensure!(
        ws.cli(&["next", "--ids"])?.lines().count() == 3,
        "reconnected write missing"
    );
    t.quit()
}

fn segments(ws: &Workspace) -> Result<()> {
    ws.cli(&["workspace", "init", "跨日排期"])?;
    let _daemon = ws.start()?;
    let id = ws.cli(&["add", "分段报告", "--ids"])?;
    let id = id.trim();
    ws.cli(&["schedule", id, "2026-12-15T09:00", "10:00"])?;
    ws.cli(&["schedule", id, "2026-12-17T13:00", "14:00", "--append"])?;
    ws.cli(&["due", id, "2026-12-18"])?;
    let read = || -> Result<Value> { Ok(ws.json(&["show", id])?["rows"][0]["item"].take()) };
    let original = read()?;
    ensure!(original["extra_blocks"][0]["start"] == "2026-12-17T13:00:00Z");

    // Start on the second day. Selecting an item by itself cannot identify
    // the appointment, and a plain cancellation must never clear the set.
    let mut t = open(ws, &["--week", "--date", "2026-12-17"], 152, 37)?;
    t.step("", "周四 17")?;
    t.step("\x1b[19~", "第2/2段")?;
    t.step("n", "多段排期")?;
    ensure!(read()? == original, "implicit segment deletion");
    t.step(",", "第1/2段")?;
    t.step(".", "第2/2段")?;
    t.step("t15:00 15:30\r", "已更新分段排期")?;
    let moved = read()?;
    ensure!(
        moved["id"] == id
            && moved["block"] == original["block"]
            && moved["due"] == original["due"]
            && moved["extra_blocks"][0]["start"] == "2026-12-17T15:00:00Z"
            && moved["extra_blocks"][0]["end"] == "2026-12-17T15:30:00Z",
        "wrong interval moved"
    );
    t.step("u", "已撤回")?;
    let undone = read()?;
    ensure!(
        undone["block"] == original["block"] && undone["extra_blocks"] == original["extra_blocks"],
        "undo did not restore the observed interval set"
    );
    t.step(":append 13:15 14:15\r", "追加时段")?;
    t.step("\r", "其他时段重叠")?;
    ensure!(read()? == undone, "overlapping append wrote a change");
    // The interval label remains visible under the prompt. Wait until Esc
    // restores the work controls before typing the next command.
    ensure!(
        t.step("\x1b", "Tab 换组")?.contains("第2/2段"),
        "closing the overlap prompt changed the selected interval"
    );
    t.step(":append 14:00 14:45\r", "追加时段")?;
    t.step("\r", "第2/3段")?;
    let appended = read()?;
    ensure!(
        appended["block"] == original["block"]
            && appended["extra_blocks"][0] == original["extra_blocks"][0]
            && appended["extra_blocks"][1]["start"] == "2026-12-17T14:00:00Z"
            && appended["due"] == original["due"],
        "append replaced an existing interval"
    );
    t.step(".", "第3/3段")?;
    t.step("n", "第2/2段")?;
    let restored = read()?;
    ensure!(
        restored["block"] == original["block"]
            && restored["extra_blocks"] == original["extra_blocks"]
            && restored["due"] == original["due"],
        "removing one segment altered siblings"
    );
    t.step("vm", "第2/2段")?;
    t.step("\r", "共享计划 · 草稿 2/2")?;
    ensure!(read()? == restored, "draft changed live intervals");
    t.step("\r", "y 确认提交")?;
    t.step("y", "共享计划 · 已提交")?;
    let shifted = read()?;
    ensure!(
        shifted["block"]["start"] == "2026-12-16T09:00:00Z"
            && shifted["extra_blocks"][0]["start"] == "2026-12-18T13:00:00Z"
            && shifted["due"] == original["due"],
        "incomplete group move"
    );
    t.quit()
}

fn workstation(ws: &Workspace) -> Result<()> {
    ws.cli(&["workspace", "init", "校园影展"])?;
    let _daemon = ws.start()?;
    let test = ws.cli(&["add", "联调", "--ids"])?;
    let review = ws.cli(&["add", "校字幕", "--ids"])?;
    let (test, review) = (test.trim(), review.trim());
    ws.cli(&["schedule", test, "2026-12-18T23:30", "2026-12-19T00:30"])?;
    ws.cli(&["due", test, mcp::DATE])?;
    ws.cli(&["add", "送审", "--after", test, "--after", review])?;
    let before = ws.cli(&["workspace", "head"])?;
    let mut week = open(ws, &["--week", "--date", "2026-12-26"], 148, 34)?;
    week.step("", "周六 26")?;
    week.step("/联调\r", "1/1  / 联调")?;
    week.step("\x1b[17~", "周历 2026-12-18")?;
    week.step("\x0f", "1/1  / 联调")?;
    week.step("", "工作项 2026-12-26")?;
    week.quit()?;
    let mut t = open(ws, &["--date", mcp::DATE], 148, 34)?;
    t.step("", "今日工作台")?;
    // Wait for page-specific content. A label in the rail alone would let
    // this test pass even when the binding did not change the active page.
    let week = t.step("\x1b[17~", "周六 19")?;
    ensure!(
        week.contains("联调") && week.contains("截止"),
        "missing overnight work"
    );
    t.step("\x1b[18~", "›19!")?;
    t.step("\x1b[19~", "排期 / 截止")?;
    t.step("/送审\r", "1/1  / 送审")?;
    let graph = t.step("\x1b[20~", "前置 1/2")?;
    ensure!(
        ["联调", "校字幕", "送审"]
            .into_iter()
            .all(|title| graph.contains(title)),
        "graph dropped the scheduled or unscheduled prerequisite"
    );
    t.step("V", "依赖分层 · 3 项")?;
    t.step("i", "关系清单 · 3 项")?;
    t.step("i", "前置 1/2")?;
    t.step("\x0f", "1/1  / 送审")?;
    ensure!(
        ws.cli(&["workspace", "head"])? == before,
        "navigation wrote to the workspace"
    );
    t.step("/联调\r", "1/1  / 联调")?;
    t.step("x", "已完成")?;
    let item = &ws.json(&["show", test])?["rows"][0]["item"];
    ensure!(
        item["status"] == "completed"
            && item["block"]["start"] == "2026-12-18T23:30:00Z"
            && item["block"]["end"] == "2026-12-19T00:30:00Z"
            && ws.cli(&["why", "送审", "--ids"])?.trim() == review,
        "completion changed the interval or unblocked the wrong work"
    );
    t.step("\x1b[17~", "周六 19")?;
    t.step("\t", "✓联调")?;
    t.step("B", "待整理  0")?;
    t.step("a邀请嘉宾\r", "已收进收件箱")?;
    let captured = ws.cli(&["inbox", "--ids"])?;
    ensure!(captured.lines().count() == 1, "wrong inbox after capture");
    t.step("f", "转为工作 · 邀请嘉宾")?;
    ensure!(
        ws.cli(&["inbox", "--ids"])? == captured,
        "filed before confirmation"
    );
    t.step("\r", "已转为工作")?;
    ensure!(
        ws.cli(&["inbox", "--ids"])?.is_empty()
            && ws.cli(&["show", "邀请嘉宾", "--ids"])? == captured,
        "filing did not preserve the captured work ID"
    );
    t.step("J", "按 e 开始书写")?;
    t.step("e场地已确认", "Ctrl+S 保存")?;
    t.step("\x13", "已保存。")?;
    let inventory = shell::cli(ws, &["workspace", "show"])?;
    let resources = list(&inventory["resources"])?;
    ensure!(resources.len() == 1, "journal did not create one document");
    let id = text(&resources[0]["id"])?;
    ensure!(ws.cli(&["workspace", "resource", "read", id])? == "场地已确认");
    t.step("L", "1 文档 1")?;
    t.step("\r", "文档 1/1")?;
    t.step("", "场地已确认")?;
    t.step("0", "今日工作台")?;
    t.quit()
}

fn selection_and_windows(ws: &Workspace) -> Result<()> {
    ws.cli(&["workspace", "init", "批量安排"])?;
    let _daemon = ws.start()?;
    ws.cli(&["add", "试映"])?;
    ws.cli(&["add", "撤场"])?;
    let mut t = open(ws, &["--date", mcp::DATE], 148, 34)?;
    t.step("", "今日工作台")?;
    t.step("\x0e", "窗口 2/2")?;
    t.step("\x1b[19~", "排期 / 截止")?;
    t.step("\x17", "今日工作台 2026-12-19")?;
    t.step("\x1bOQ", "本机库主")?;
    t.step("n灯光\r", "不会自动获得任何项目权限")?;
    t.step("y", "已创建账号")?;
    t.step("\x1b", "今日工作台 2026-12-19")?;
    t.step("\x0b试映", "› 工作")?;
    t.step("\x1b", "今日工作台 2026-12-19")?;
    t.step("\x1b[19~", "排期 / 截止")?;
    t.step("%", "已选 2 项")?;
    t.step("\r09:00 09:30", "10:00")?;
    let before = ws.json(&["show", "试映"])?["rows"][0]["item"].clone();
    t.step("\r", "共享计划 · 草稿 2/2")?;
    ensure!(
        ws.json(&["show", "试映"])?["rows"][0]["item"] == before,
        "draft modified the live schedule"
    );
    t.step("\r", "y 确认提交")?;
    t.step("y", "共享计划 · 已提交")?;
    let mut starts = Vec::new();
    for title in ["试映", "撤场"] {
        let work = ws.json(&["show", title])?;
        starts.push(text(&work["rows"][0]["item"]["block"]["start"])?.to_owned());
    }
    starts.sort();
    ensure!(
        starts == ["2026-12-19T09:00:00Z", "2026-12-19T09:30:00Z"],
        "unexpected batch slots {starts:?}"
    );
    t.quit()
}

fn scoped_chat(ws: &Workspace) -> Result<()> {
    use serde_json::json;

    ws.cli(&["workspace", "init", "一周计划"])?;
    let _daemon = ws.start()?;
    let created: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "评审"])?)?;
    let scope = text(&created["created"][0])?;
    ws.cli(&["add", "写周报"])?;
    let mut t = open(
        ws,
        &["--chat", "--scope", scope, "--date", mcp::DATE],
        108,
        24,
    )?;
    t.step("", "会话  一周计划 / 评审")?;
    t.step("/add 邀请评委\r", "已添加工作")?;
    let item = ws.json(&["--scope", scope, "show", "邀请评委"])?;
    let work = &item["rows"][0]["item"];
    ensure!(work["home"] == scope, "TUI added to the wrong scope");
    let id = text(&work["id"])?;
    let next = ws.cli(&["--scope", scope, "add", "确认会议", "--after", id, "--ids"])?;
    let next = next.trim();

    // Ctrl+S and the board picker must restore the right draft and thread.
    t.step("保留输入\x13", "选择范围")?;
    let root = t.step("\x1b[H\r", "当前工作 · 写周报")?;
    ensure!(
        !root.contains("保留输入") && !root.contains("邀请评委"),
        "scope leaked chat"
    );
    t.step("\x02", "今日工作台")?;
    t.step("s", "选择范围")?;
    let child = t.step("\x1b[F\r", "保留输入")?;
    ensure!(
        child.contains("邀请评委") && !child.contains("写周报"),
        "lost scope context"
    );
    t.step("\x15", "试试「下一步」")?;

    let mut agent = session::Session::scoped(ws, scope, false)?;
    let board = agent.call("daily_workbench", json!({"date":mcp::DATE}))?;
    let rev = &board["view"]["cursor"]["digest"];
    let draft = agent.call("daily_plan_draft", json!({"edits":[
        {"action":"schedule","id":id,"expected_revision":rev,"start":"2026-12-19T09:00","end":"10:00"},
        {"action":"due","id":next,"expected_revision":rev,"date":mcp::DATE}
    ]}))?;
    agent.finish()?;
    let read = || ws.json(&["--scope", scope, "plan", "show", text(&draft["id"])?]);
    t.step("", "草稿 · 已选 2/2")?;
    t.step("\x10", "共享计划 · 草稿 2/2")?;
    t.step("\x1b[F ", "草稿 1/2")?;
    t.step("\x1b[He10:00 11:00\r", "10:00–11:00")?;
    let review = t.step("\r", "y 确认提交")?;
    ensure!(
        !review.contains("确认会议") && read()?["status"] == "draft",
        "bad selection"
    );
    t.step("y", "共享计划 · 已提交")?;
    let show = |id| ws.json(&["--scope", scope, "show", id]);
    ensure!(
        show(id)?["rows"][0]["item"]["block"]["start"] == "2026-12-19T10:00:00Z"
            && show(next)?["rows"][0]["item"]["due"].is_null(),
        "TUI applied the wrong edits"
    );
    t.step("u", "y 确认整批撤回")?;
    t.step("y", "共享计划 · 已撤回")?;
    ensure!(
        read()?["status"] == "undone" && show(id)?["rows"][0]["item"]["block"].is_null(),
        "undo failed"
    );
    t.step("c", "当前工作 · 邀请评委")?;
    t.step("/done\r", "解锁 1 项工作 · 确认会议")?;
    t.step("\x02", "今日工作台")?;
    t.quit()?;
    ensure!(
        show(id)?["rows"][0]["item"]["status"] == "completed"
            && ws.cli(&["--scope", scope, "next", "--ids"])?.trim() == next,
        "CLI missed TUI completion or unlock"
    );
    Ok(())
}

pub(crate) fn first_tui(bin_dir: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let first = Workspace::new(bin_dir, &scratch.path().join("first"))?;
    let mut terminal = terminal(attached_command(&first)?, &[], 100, 28)?;
    terminal.step("", "[y/N]")?;
    ensure!(!first.paths.vault_root().exists());
    terminal.step("y\r", "今日工作台")?;
    terminal.quit()?;
    ensure!(first.paths.vault_root().join(".mcb").is_dir());
    ensure!(!first.paths.config_path().exists());
    println!("TUI first launch passed");
    Ok(())
}

fn chooser_and_materials(ws: &Workspace) -> Result<()> {
    let root = ws.paths.home_dir().join("studio");
    let backup = ws.paths.home_dir().join("backup");
    let selection = ws.paths.state_dir().join("workspace.json");
    let mut t = terminal(
        attached_command(ws)?,
        &[
            "--choose",
            "--vault",
            root.to_str().unwrap(),
            "--timezone",
            "UTC",
        ],
        132,
        26,
    )?;
    t.step("", "创建「我的工作」")?;
    ensure!(!root.exists() && !selection.exists());
    t.step("\r", "今日工作台")?;
    t.step("a核对排片\r", "未排期")?;
    t.step("O", "另开工作区")?;
    t.step(&format!("{}\r", root.display()), "仅在新窗口打开")?;
    t.step("\r", "窗口 2/2")?;
    t.step("\x17", "核对排片")?;
    t.step("c", "当前工作 · 核对排片")?;
    t.step("@", "0 项材料")?;
    t.step(" ", "1 项材料")?;
    t.step("\r", "Ctrl+X 移除全部")?;
    t.step("这是本机记录\x0f", "发送预览与权限")?;
    t.step("\x1b", "Ctrl+X 移除全部")?;
    t.step("\r", "已记在本次会话")?;
    t.step("", "【工作 · 核对排片】")?;
    t.step("\x02", "今日工作台")?;
    t.quit()?;
    let old = fs::read(&selection)?;
    let from = serde_json::from_str::<Value>(&ws.cli(&["workspace", "head"])?)?;
    ws.cli(&["backup", backup.to_str().unwrap()])?;
    let mut t = terminal(
        attached_command(ws)?,
        &["--vault", backup.to_str().unwrap(), "--timezone", "UTC"],
        132,
        26,
    )?;
    t.step("", "验证并恢复到新目录")?;
    t.step("\r", "已生成新副本")?;
    ensure!(
        old == fs::read(&selection)?,
        "preparation switched the selected root"
    );
    t.step("\r", "核对排片")?;
    t.quit()?;
    let to = serde_json::from_str::<Value>(&ws.cli(&["workspace", "head"])?)?;
    ensure!(
        old != fs::read(&selection)?
            && to["root"] == from["root"]
            && to["epoch"] != from["epoch"]
            && to["seq"].as_u64() == from["seq"].as_u64().map(|n| n + 1),
        "restored workspace identity or generation mismatch"
    );
    Ok(())
}

pub(crate) fn tui(bin_dir: &Path) -> Result<()> {
    first_tui(bin_dir)?;
    let scratch = private_dir(Path::new("/tmp"))?;
    chooser_and_materials(&Workspace::new(bin_dir, &scratch.path().join("choose"))?)
        .context("SQLite TUI setup, secondary window, attachments and verified restore")?;
    println!("SQLite TUI setup, materials and two-step restore passed");
    single_items(&Workspace::new(bin_dir, &scratch.path().join("single"))?)
        .context("SQLite TUI direct edits, parallel schedules and reconnect")?;
    println!("SQLite TUI single-item day and restart passed");
    segments(&Workspace::new(bin_dir, &scratch.path().join("segments"))?)
        .context("SQLite TUI exact interval, undo and atomic schedule shift")?;
    println!("SQLite TUI segment selection, undo and grouped plan passed");
    workstation(&Workspace::new(
        bin_dir,
        &scratch.path().join("workstation"),
    )?)
    .context("SQLite TUI calendar, graph, inbox and journal")?;
    println!("SQLite TUI calendar, graph, inbox and journal passed");
    selection_and_windows(&Workspace::new(bin_dir, &scratch.path().join("selection"))?)
        .context("SQLite TUI windows, members, search and scheduling")?;
    println!("SQLite TUI windows, members, search and scheduling passed");
    shell::interactive(
        &Workspace::new(bin_dir, &scratch.path().join("user"))?,
        |peer| {
            let mut ui = open(peer, &["--chat", "--date", mcp::DATE], 116, 26)?;
            ui.step("", "当前工作 · 校对报告")?;
            ui.step("/to", "Tab 补全 /today")?;
            ui.step("\t", "/today")?;
            ui.step("\x15", "输入消息或 / 命令")?;
            // The reader fixture rejects anything beyond the typed question.
            // Its slash-prefixed answer must stay a message.
            ui.step("/agent reader\r", "已选择 reader")?;
            ui.step("read\r", "/done")?;
            ui.step("/agent writer\r", "已选择 writer")?;
            let proposal = ui.step("/ask --focus rewrite\r", "校对报告 → 校对月报")?;
            ensure!(proposal.contains("共享草稿 · 尚未提交"));
            let board = ui.step("\x02", "无 write 权限")?;
            ensure!(board.contains("今日工作台") && !board.contains("x 完成"));
            ui.step("x", "不能直接创建或完成工作")?;
            ui.quit()
        },
    )
    .context("TUI named Shell")?;
    println!("TUI named User and adapter passed");
    scoped_chat(&Workspace::new(bin_dir, &scratch.path().join("scoped"))?)
        .context("SQLite TUI scoped chat")?;
    println!("SQLite TUI scoped chat passed");
    for (name, scenario) in [
        ("edits", edits as fn(&Workspace) -> Result<()>),
        ("resume", resume),
        ("plans", plans),
    ] {
        let ws = Workspace::new(bin_dir, &scratch.path().join(name))?;
        scenario(&ws).with_context(|| format!("TUI {name}"))?;
        ws.cli(&["validate"])?;
        println!("TUI {name} passed");
    }
    Ok(())
}
