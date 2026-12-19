//! Use the same calendar date across scopes and scales. Only the public CLI
//! observes saved pages, older revisions and links created by the desktop.
use super::*;

pub(super) fn run(ws: &Workspace, binary: &Path) -> Result<()> {
    ws.cli(&["workspace", "init", "工作室"])?;
    let _daemon = ws.start()?;
    let scope: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "阅读"])?)?;
    let child = text(&scope["created"][0])?;
    let snapshot =
        || -> Result<Value> { Ok(serde_json::from_str(&ws.cli(&["workspace", "show"])?)?) };
    let read = |id: &str| ws.cli(&["workspace", "resource", "read", id]);
    let win = Window::open(ws, binary, &["--timezone", "UTC"])?;
    let select = |key: &str| -> Result<()> {
        win.key(key)?;
        // The room can paint its controls before the requested page arrives.
        thread::sleep(Duration::from_millis(150));
        win.title(if key == "ctrl+s" {
            "选择范围"
        } else {
            "手账"
        })
    };
    let save = |key: &str, content: &str, seq: u64| -> Result<()> {
        win.key(key)?;
        win.paste(content)?;
        win.key("ctrl+Return")?;
        poll("single journal commit", || {
            Ok(snapshot()?["cursor"]["seq"] == seq)
        })
        .with_context(|| format!("saving {content:?} at {seq}"))?;
        win.title("手账")?;
        thread::sleep(Duration::from_millis(150));
        Ok(())
    };
    select("ctrl+s")?;
    select("b")?;
    let root_note = "# 随手记\n\n先收集问题。";
    save("i", root_note, 2)?;
    let root = snapshot()?;
    let root_id = text(&root["resources"][0]["id"])?;
    ensure!(
        root["resources"][0]["home"] == root["cursor"]["root"] && read(root_id)? == root_note,
        "wrong root journal"
    );
    select("Down")?;
    win.window_title(&win.window, "手账", Some("工作室 / 阅读"))?;
    win.key("alt+Left")?;
    win.window_title(&win.window, "手账", Some("工作室"))?;
    win.key("alt+Right")?;
    win.window_title(&win.window, "手账", Some("工作室 / 阅读"))?;
    // The logo is a navigation target, including when reading a child.
    // Opening Home or going Back must not publish a Markdown revision.
    win.click("26", "22")?;
    win.window_title(&win.window, "手账", Some("工作室"))?;
    win.key("alt+Left")?;
    win.window_title(&win.window, "手账", Some("工作室 / 阅读"))?;
    ensure!(
        snapshot()?["cursor"] == root["cursor"],
        "opening Home changed the workspace"
    );
    let idea = "# 两本书的分歧\n\n- 对照原文\n- 整理出处";
    save("i", idea, 3)?;
    let notes = snapshot()?;
    let source = list(&notes["resources"])?
        .iter()
        .find(|r| r["home"] == child)
        .context("missing child journal")?;
    let id = text(&source["id"])?;
    ensure!(
        id != root_id && read(id)? == idea && list(&notes["relations"])?.is_empty(),
        "private journal replaced the root page or became a Scope description"
    );
    let title = "核对两书的引文";
    save("w", title, 4)?;
    let linked = snapshot()?;
    let item = &linked["items"][0];
    let link = &linked["relations"][0];
    ensure!(
        list(&linked["items"])?.len() == 1
            && item["home"] == child
            && item["title"] == title
            && list(&linked["relations"])?.len() == 1
            && link["kind"] == "describes"
            && link["source"] == item["id"]
            && link["target"] == id
            && linked["resources"] == notes["resources"]
            && read(id)? == idea,
        "creating work must preserve its source and commit the link with the work"
    );

    // Write the same kind of page at every scale so a missing scale in the
    // page identity cannot pass just because plan and review are distinct.
    let plans = [
        ("5", "本周通读"),
        ("6", "本月整理"),
        ("7", "全年选书"),
        ("4", "今天摘录"),
    ];
    for (seq, (key, plan)) in (5..).zip(plans) {
        select(key)?;
        save("p", plan, seq)?;
    }
    let review = "出处已补齐，明天比较译本。";
    save("r", review, 9)?;
    let revised = "# 两本书的分歧\n\n补充版本信息。";
    save("i", revised, 10)?;
    select("Up")?;
    win.window_title(&win.window, "手账", Some("工作室"))?;
    win.quit_with("ctrl+q")?;

    let state = snapshot()?;
    let mut pages = Vec::new();
    for doc in list(&state["resources"])? {
        let page = text(&doc["id"])?;
        ensure!(doc["media"] == "text/markdown", "non-Markdown journal page");
        if page == root_id {
            ensure!(doc == &root["resources"][0], "root page changed");
            continue;
        }
        ensure!(doc["home"] == child, "page escaped the child Scope");
        if page == id {
            ensure!(
                doc["rev"] == 2 && doc["revision"] != source["revision"],
                "missing second revision"
            );
        }
        pages.push(read(page)?);
    }
    let mut expected: Vec<_> = plans.into_iter().map(|(_, plan)| plan.to_owned()).collect();
    expected.extend([review.to_owned(), revised.to_owned()]);
    pages.sort();
    expected.sort();
    ensure!(
        pages == expected
            && state["cursor"]["seq"] == 10
            && state["relations"] == linked["relations"]
            && read(root_id)? == root_note
            && read(id)? == revised
            && ws.cli(&[
                "workspace",
                "resource",
                "read",
                id,
                "--revision",
                text(&source["revision"])?
            ])? == idea,
        "scale, page kind, scope or source revision lost: {pages:?}"
    );
    Ok(())
}
