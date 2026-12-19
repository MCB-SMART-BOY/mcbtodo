//! Drive two native windows in the same process. Xvfb has no window manager,
//! so target focus explicitly and observe page changes by X ID, not stacking.
use super::*;

pub(super) fn run(ws: &Workspace, binary: &Path) -> Result<()> {
    ws.cli(&["workspace", "init", "工作室"])?;
    let _daemon = ws.start()?;
    let created: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "设计"])?)?;
    let scope = text(&created["created"][0])?;
    let work = ws.cli(&["--scope", scope, "add", "复核原型", "--ids"])?;
    let work = work.trim();
    let head = || ws.cli(&["workspace", "head"]);
    let cursor = head()?;
    let win = Window::open(ws, binary, &[])?;
    let first = win.window.as_str();
    let windows = || visible_windows(ws, &win.display, win.client.0.id());
    let key = |id: &str, key: &str| win.xdo(&["windowfocus", id, "key", "--delay", "30", key]);
    let title = |id: &str, state: &str| win.window_title(id, state, Some("工作室 / 设计"));

    // Opening the default Scope twice would hide a failure to inherit location.
    win.window_title(first, "工作台", Some("工作室"))?;
    win.key("ctrl+shift+s")?;
    win.key("Down")?;
    win.key("Return")?;
    title(first, "工作台")?;
    key(first, "ctrl+shift+n")?;
    let mut second = String::new();
    poll("second desktop window", || {
        let ids = windows()?;
        if ids.len() != 2 || !ids.iter().any(|id| id == first) {
            return Ok(false);
        }
        second = ids
            .into_iter()
            .find(|id| id != first)
            .context("distinct window IDs")?;
        Ok(true)
    })?;
    title(&second, "工作台")?;
    key(&second, "ctrl+l")?;
    title(&second, "会话")?;
    title(first, "工作台")?;
    key(first, "ctrl+s")?;
    title(first, "选择范围")?;
    title(&second, "会话")?;
    key(first, "Escape")?;
    title(first, "工作台")?;
    ensure!(head()? == cursor, "window navigation committed work");

    // Both windows must discover an external draft without navigation. Review
    // is local to the first window, while the decision must reach both.
    let plan = ws.cli(&[
        "--scope",
        scope,
        "plan",
        "draft",
        "--due",
        work,
        mcp::DATE,
        "--ids",
    ])?;
    let draft = head()?;
    title(first, "工作台 · 草案")?;
    title(&second, "会话 · 草案")?;
    key(first, "ctrl+p")?;
    title(first, "共享计划 · 草案")?;
    key(first, "Return")?;
    title(first, "共享计划 · 待提交")?;
    title(&second, "会话 · 草案")?;
    // Even a new window opened during confirmation sees the existing draft.
    // It must not inherit the first window's permission to finish this review.
    key(first, "ctrl+shift+n")?;
    let mut late = String::new();
    poll("additional window during review", || {
        let ids = windows()?;
        if let Some(id) = ids.into_iter().find(|id| id != first && id != &second) {
            late = id;
            Ok(true)
        } else {
            Ok(false)
        }
    })?;
    title(&late, "工作台 · 草案")?;
    key(&late, "ctrl+w")?;
    poll("additional window closed", || Ok(windows()?.len() == 2))?;
    title(first, "共享计划 · 待提交")?;
    ensure!(head()? == draft, "preview committed work");
    key(first, "ctrl+Return")?;
    title(first, "工作台 · 已提交")?;
    title(&second, "会话 · 已提交")?;
    ensure!(
        ws.json(&["--scope", scope, "plan", "show", plan.trim()])?["status"] == "applied"
            && ws.json(&["--scope", scope, "show", work])?["rows"][0]["item"]["due"] == mcp::DATE,
        "the committed plan did not update the selected work"
    );
    let committed = head()?;

    // Close the original window and continue from the same committed state.
    key(first, "ctrl+w")?;
    poll("only the second desktop window remains", || {
        Ok(windows()? == [second.as_str()])
    })?;
    title(&second, "会话 · 已提交")?;
    key(&second, "Escape")?;
    title(&second, "工作台 · 已提交")?;
    ensure!(
        head()? == committed,
        "closing the first window or navigating the second committed work"
    );
    win.quit_with("ctrl+q")
}
