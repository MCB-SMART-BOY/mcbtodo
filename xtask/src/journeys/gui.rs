//! Run GPUI on a private X server. Screen changes only synchronize input.
//! Read durable state back through the CLI or the local conversation archive.
mod connect;
pub(crate) use connect::connect;
mod desktop;
mod drag;
mod install;
mod journal;
mod windows;

use super::*;
use crate::engineering::DESKTOP;
use crate::smoke::poll;
use std::io::{BufRead, BufReader};

struct Window<'a> {
    first_paint: Duration,
    ws: &'a Workspace,
    display: String,
    window: String,
    client: Daemon,
    _server: Daemon,
}

impl<'a> Window<'a> {
    fn open(ws: &'a Workspace, binary: &Path, args: &[&str]) -> Result<Self> {
        Self::launch(ws, binary, &[&["--date", mcp::DATE][..], args].concat())
    }

    fn launch(ws: &'a Workspace, binary: &Path, args: &[&str]) -> Result<Self> {
        Self::launch_with_runtime(ws, binary, args, None)
    }

    fn launch_with_runtime(
        ws: &'a Workspace,
        binary: &Path,
        args: &[&str],
        core_dir: Option<&Path>,
    ) -> Result<Self> {
        let runtime = ws.paths.home_dir().join("run");
        fs::create_dir_all(&runtime)?;
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700))?;
        let mut server = Daemon(
            ws.command("/usr/bin/Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    "1400x900x24",
                    "-nolisten",
                    "tcp",
                    "-noreset",
                ])
                .stdout(Stdio::piped())
                .spawn()
                .context("starting Xvfb")?,
        );
        let output = server.0.stdout.take().context("display pipe")?;
        let mut line = String::new();
        BufReader::new(output).read_line(&mut line)?;
        let display = format!(
            ":{}",
            line.trim().parse::<u32>().context("no Xvfb display")?
        );
        // Some Xvfb builds set the framebuffer but leave the virtual output
        // at 1280×1024. Windows render at full size while pointer warps clamp
        // to x=1279. Match the output before GPUI discovers its display.
        let geometry = ws
            .command("/usr/bin/xdotool")
            .env("DISPLAY", &display)
            .arg("getdisplaygeometry")
            .output()?;
        ensure!(geometry.status.success(), "cannot query Xvfb output");
        if geometry.stdout.trim_ascii() != b"1400 900" {
            for args in [
                &[
                    "--newmode",
                    "mcb",
                    "108",
                    "1400",
                    "1424",
                    "1472",
                    "1520",
                    "900",
                    "903",
                    "909",
                    "926",
                ][..],
                &["--addmode", "screen", "mcb"],
                &["--output", "screen", "--mode", "mcb"],
            ] {
                let status = ws
                    .command("/usr/bin/xrandr")
                    .env("DISPLAY", &display)
                    .args(args)
                    .status()
                    .context("setting private Xvfb output with xrandr")?;
                ensure!(status.success(), "cannot set Xvfb output: {args:?}");
            }
        }
        let mut command = ws.command(binary.to_str().context("GUI executable path")?);
        if let Some(dir) = core_dir {
            command.env("MCB_RUNTIME_DIR", dir);
        }
        let start = Instant::now();
        let mut client = Daemon(
            command
                .env("DISPLAY", &display)
                .env("XDG_SESSION_TYPE", "x11")
                .env("XDG_CACHE_HOME", ws.paths.cache_dir())
                .env("XDG_RUNTIME_DIR", runtime)
                .args(args)
                .spawn()
                .with_context(|| format!("starting {}", binary.display()))?,
        );
        let mut window = String::new();
        // A fresh Xvfb session can spend more than five seconds initializing
        // software rendering. A failed process must still fail immediately.
        crate::smoke::poll_for("GUI window", Duration::from_secs(30), || {
            ensure!(client.0.try_wait()?.is_none(), "GUI exited during startup");
            if let Some(id) = visible_windows(ws, &display, client.0.id())?
                .into_iter()
                .next()
            {
                window = id;
                return Ok(true);
            }
            Ok(false)
        })?;
        let mut gui = Self {
            first_paint: Duration::ZERO,
            ws,
            display,
            window,
            client,
            _server: server,
        };
        gui.xdo(&["windowfocus", &gui.window])?;
        poll("initial GUI paint", || {
            let pixels = gui.frame()?;
            Ok(pixels
                .iter()
                .copied()
                .max()
                .unwrap_or_default()
                .saturating_sub(pixels.iter().copied().min().unwrap_or_default())
                > 40)
        })?;
        gui.first_paint = start.elapsed();
        Ok(gui)
    }

    fn tool(&self, path: &str) -> Command {
        let mut c = self.ws.command(path);
        c.env("DISPLAY", &self.display);
        c
    }

    fn xdo(&self, args: &[&str]) -> Result<()> {
        let mut tool = self.tool("/usr/bin/xdotool");
        // Some XKB layouts repeat F2 at the Alt level. xdotool resolves the
        // name to Alt+F2 even with --clearmodifiers. Send the physical key
        // from this private Xvfb server's active map, without changing it.
        if let Some((last, prefix)) = args.split_last()
            && prefix.contains(&"key")
            && let Some(n @ 1..=12) = last.strip_prefix('F').and_then(|s| s.parse::<u8>().ok())
        {
            let map = self
                .tool("/usr/bin/xkbcomp")
                .args(["-xkb", &self.display, "-"])
                .output()?;
            ensure!(map.status.success(), "cannot read Xvfb keymap");
            let name = format!("<FK{n:02}>");
            let code = std::str::from_utf8(&map.stdout)?
                .lines()
                .filter_map(|line| line.split_once('='))
                .find(|(key, _)| key.trim() == name)
                .with_context(|| format!("missing {name} in Xvfb keymap"))?
                .1
                .trim()
                .trim_end_matches(';')
                .parse::<u8>()?;
            tool.args(prefix).arg(code.to_string());
        } else {
            tool.args(args);
        }
        let status = tool.status()?;
        ensure!(status.success(), "X input failed for {args:?}");
        Ok(())
    }

    fn viewport(&self, width: &str, height: &str) -> Result<()> {
        let before = self.frame()?;
        self.xdo(&[
            "windowmove",
            &self.window,
            "0",
            "0",
            "windowsize",
            &self.window,
            width,
            height,
        ])?;
        self.transition(&before, "fixed desktop viewport")
    }

    fn click(&self, x: &str, y: &str) -> Result<()> {
        let before = self.frame()?;
        self.xdo(&["mousemove", "--window", &self.window, x, y, "click", "1"])?;
        self.transition(&before, &format!("click at {x},{y}"))
    }

    fn frame(&self) -> Result<Vec<u8>> {
        // ImageMagick may wait for a pointer pick when a crashed window
        // disappears. Keep captures bounded, even during error reporting.
        let mut data = tempfile::tempfile()?;
        let mut capture = Daemon(
            self.tool("/usr/bin/import")
                .args([
                    "-window",
                    &self.window,
                    "-resize",
                    "240x156!",
                    "-depth",
                    "8",
                    "gray:-",
                ])
                .stdout(data.try_clone()?)
                .spawn()?,
        );
        poll("window capture", || {
            let Some(status) = capture.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "window capture failed: {status}");
            Ok(true)
        })?;
        std::io::Seek::rewind(&mut data)?;
        let mut pixels = Vec::new();
        std::io::Read::read_to_end(&mut data, &mut pixels)?;
        ensure!(pixels.len() == 240 * 156, "incomplete window capture");
        Ok(pixels)
    }

    fn key(&self, key: &str) -> Result<()> {
        let before = self.frame()?;
        self.xdo(&["key", "--delay", "30", key])?;
        self.transition(&before, key)
    }

    fn title(&self, state: &str) -> Result<()> {
        self.window_title(&self.window, state, None)
    }

    fn window_name(&self, window: &str) -> Result<String> {
        let out = self
            .tool("/usr/bin/xdotool")
            .args(["getwindowname", window])
            .output()?;
        ensure!(out.status.success(), "GUI window {window} disappeared");
        Ok(String::from_utf8(out.stdout)?)
    }

    fn window_title(&self, window: &str, state: &str, scope: Option<&str>) -> Result<()> {
        let mut actual = String::new();
        let expected = format!("mcbtodo · {state}");
        poll(&format!("window title {expected}"), || {
            actual = self.window_name(window)?;
            // Setup screens have no Scope. Never use a prefix match here:
            // a draft, busy or disconnected title must not pass as ready.
            Ok(match actual.trim().split_once(" — ") {
                Some((title, path)) => {
                    title == expected && !path.is_empty() && scope.is_none_or(|s| s == path)
                }
                None => scope.is_none() && actual.trim() == expected,
            })
        })
        .with_context(|| {
            format!(
                "window {window}: expected {expected} in {scope:?}, saw {}",
                actual.trim()
            )
        })
    }

    fn transition(&self, before: &[u8], cause: &str) -> Result<()> {
        // Demand a visible transition, then wait for any async UI redraw.
        // Ignore a blinking text caret. No reference bitmap is persisted.
        let mut last = None;
        poll(&format!("GPUI transition after {cause}"), || {
            let frame = self.frame()?;
            let changed = |a: &[u8], b: &[u8]| {
                a.iter()
                    .zip(b)
                    .filter(|(x, y)| x.abs_diff(**y) > 4)
                    .take(10)
                    .count()
                    >= 10
            };
            let done =
                changed(before, &frame) && last.as_deref().is_some_and(|old| !changed(old, &frame));
            last = Some(frame);
            Ok(done)
        })
    }

    fn paste(&self, value: &str) -> Result<()> {
        self.xdo(&["key", "ctrl+a"])?;
        self.paste_at_cursor(value)
    }

    fn paste_at_cursor(&self, value: &str) -> Result<()> {
        // Keep the clipboard owner in the foreground, scoped to our display.
        let mut owner = Daemon(
            self.tool("/usr/bin/xclip")
                .args(["-quiet", "-in", "-selection", "clipboard"])
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        );
        owner
            .0
            .stdin
            .take()
            .context("clipboard input")?
            .write_all(value.as_bytes())?;
        poll("private clipboard", || {
            let out = self
                .tool("/usr/bin/xclip")
                .args(["-out", "-selection", "clipboard"])
                .output()?;
            Ok(out.status.success() && out.stdout == value.as_bytes())
        })?;
        // The X11 selection owner must outlive the asynchronous paste request.
        // An xdotool success only means the key events were sent.
        let before = self.frame()?;
        self.xdo(&["key", "--delay", "45", "ctrl+v"])?;
        self.transition(&before, "paste")
            .with_context(|| format!("GUI input {value:?}"))
    }

    fn check_item(&self, id: &str, label: &str, check: impl Fn(&Value) -> bool) -> Result<()> {
        poll(label, || Ok(check(&self.ws.show(id)?)))
            .with_context(|| format!("expected {label}, got {:?}", self.ws.show(id)))
    }

    fn close(self) -> Result<()> {
        self.quit_with("q")
    }

    fn quit_with(mut self, key: &str) -> Result<()> {
        self.xdo(&["key", key])?;
        poll("GUI exit", || {
            let Some(status) = self.client.0.try_wait()? else {
                return Ok(false);
            };
            ensure!(status.success(), "desktop process {status}");
            Ok(true)
        })
    }
}

fn visible_windows(ws: &Workspace, display: &str, pid: u32) -> Result<Vec<String>> {
    // When a window closes between enumeration and PID lookup, xdotool can
    // abort with a partial list. Only retry that specific failure. An empty
    // list (no matching window) is handled by the caller's poll.
    let search = || {
        ws.command("/usr/bin/xdotool")
            .env("DISPLAY", display)
            .args(["search", "--onlyvisible", "--pid", &pid.to_string()])
            .output()
    };
    let mut out = search()?;
    for _ in 0..3 {
        if out.status.success()
            || out.stderr.is_empty()
            || !String::from_utf8_lossy(&out.stderr)
                .lines()
                .all(|l| l.trim() == "XGetWindowProperty failed!")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        out = search()?;
    }
    ensure!(
        out.status.success() || (out.status.code() == Some(1) && out.stderr.is_empty()),
        "X window search failed ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?
        .lines()
        .map(str::to_owned)
        .collect())
}

/// Use the same frame detector for both versions. Measurements include input
/// and capture overhead, excluding display startup and the final CLI checks.
pub(crate) fn compare(legacy: &Path, current: &Path, samples: usize) -> Result<()> {
    ensure!(samples > 0, "provide at least one pair");
    let mut pairs = [("legacy", legacy), ("current", current)];
    for sample in 1..=samples {
        for (release, dir) in pairs {
            let home = private_dir(&std::env::temp_dir())?;
            let ws = Workspace::new(dir, home.path())?;
            ws.cli(&["workspace", "init", "Demo"])?;
            let (mut daemon, desktop) = if release == "legacy" {
                (
                    ws.start_service(&mut ws.command("mcbtodo-daemon"))?,
                    "mcbtodo-gui",
                )
            } else {
                (ws.start()?, DESKTOP)
            };
            let a = ws.cli(&["add", "Draft", "--ids"])?;
            let b = ws.cli(&["add", "Check", "--after", a.trim(), "--ids"])?;
            let win = Window::open(&ws, Path::new(desktop), &["--timezone", "UTC"])?;
            win.title("工作台")?;
            win.key("x")?;
            let before = win.frame()?;
            let start = Instant::now();
            win.xdo(&["key", "--delay", "30", "Return"])?;
            win.transition(&before, "confirm completion")?;
            let update = start.elapsed();
            let done = ws.json(&["show", a.trim()])?;
            let next = ws.cli(&["next", "--ids"])?;
            ensure!(
                done["rows"][0]["item"]["id"] == a.trim()
                    && done["rows"][0]["item"]["status"] == "completed"
                    && next.trim() == b.trim(),
                "completion was not visible to the CLI: {done} / {next}"
            );
            let paint = win.first_paint;
            win.quit_with("ctrl+q")?;
            daemon.stop()?;
            println!(
                "{}",
                serde_json::json!({
                    "sample": sample, "release": release,
                    "first_paint_us": paint.as_micros(), "confirm_to_stable_frame_us": update.as_micros(),
                })
            );
        }
        pairs.reverse();
    }
    Ok(())
}

fn single_root(ws: &Workspace, gui_binary: &Path) -> Result<()> {
    ws.cli(&["workspace", "init", "排期"])?;
    let mut daemon = ws.start()?;
    let scope: Value = serde_json::from_str(&ws.cli(&["workspace", "scope", "设计"])?)?;
    let design = text(&scope["created"][0])?;
    let work = ws.cli(&["add", "撰写", "--ids"])?;
    let work = work.trim();
    let next = ws.cli(&["add", "发布", "--after", work, "--ids"])?;
    let next = next.trim();
    let win = Window::open(ws, gui_binary, &["--timezone", "UTC"])?;
    // A relationship jump must consume the whole chord. A stray D would
    // open the deadline field and prevent the return trip to the same work.
    win.key("F9")?;
    win.xdo(&["key", "g"])?;
    win.key("r")?;
    win.key("ctrl+o")?;
    win.key("F5")?;
    win.key("ctrl+l")?;
    win.paste("/to")?;
    win.key("Tab")?;
    win.key("Return")?;
    win.title("会话")?;
    win.key("Escape")?;
    win.title("工作台")?;
    let mut agent = session::Session::handshake(ws, false)?;
    let board = agent.call("daily_workbench", serde_json::json!({"date":mcp::DATE}))?;
    let revision = &board["view"]["cursor"]["digest"];
    let screen = win.frame()?;
    let draft = agent.call(
        "daily_plan_draft",
        serde_json::json!({"edits":[
            {"action":"schedule","id":work,"expected_revision":revision,"start":"2026-12-19T10:00","end":"11:00"},
            {"action":"due","id":next,"expected_revision":revision,"date":"2026-12-20"}
        ]}),
    )?;
    win.transition(&screen, "incoming MCP draft")?;
    win.title("工作台 · 草案")?;
    let plan = text(&draft["id"])?;
    let read = || ws.json(&["plan", "show", plan]);
    let send = |line: &str| {
        win.paste(line)?;
        win.key("Return")
            .with_context(|| format!("GUI command {line}"))
    };
    win.key("c")?;
    win.title("会话 · 草案")?;
    win.paste("/toggle 2")?;
    win.key("Escape")?;
    win.key("ctrl+l")?;
    win.key("Return")?;
    poll("partial selection", || {
        Ok(read()?["rows"][1]["selected"] == false)
    })?;
    // The daemon can expose the new revision before the window has consumed
    // the reply. Wait for both before editing the next row or asking for review.
    win.title("会话 · 草案")?;
    send("/set 1 2026-12-19T13:00 14:00")?;
    poll("new time in draft", || {
        Ok(read()?["rows"][0]["edit"]["start"] == "2026-12-19T13:00")
    })
    .with_context(|| format!("expected updated time, got {:?}", read()))?;
    win.title("会话 · 草案")?;
    send("/review")?;
    win.title("会话 · 待提交")?;
    win.key("ctrl+p")?;
    win.title("共享计划 · 待提交")?;
    win.key("ctrl+l")?;
    win.title("会话 · 待提交")?;
    ensure!(
        read()?["status"] == "draft"
            && ws.json(&["show", work])?["rows"][0]["item"]["block"].is_null(),
        "preview published a change"
    );
    ws.cli(&["edit", work, "复核"])?;
    // A caret blink or delayed scroll can change the frame while a review
    // still holds the old proof. Wait for the actual revocation.
    win.title("会话 · 草案")?;
    send("/confirm")?;
    win.title("会话 · 需处理")?;
    ensure!(read()?["status"] == "draft", "GUI used stale approval");
    send("/review")?;
    win.title("会话 · 待提交")?;
    send("/confirm")?;
    win.title("会话 · 已提交")?;
    poll("GUI published the selected change", || {
        Ok(read()?["status"] == "applied"
            && ws.json(&["show", work])?["rows"][0]["item"]["block"]["start"]
                == "2026-12-19T13:00:00Z"
            && ws.json(&["show", next])?["rows"][0]["item"]["due"].is_null())
    })?;
    daemon.stop()?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    let _restarted = ws.start()?;
    send("/review")?;
    win.title("会话 · 待撤回")?;
    send("/confirm")?;
    win.title("会话 · 已撤回")?;
    poll("GUI undid across daemon restart", || {
        Ok(read()?["status"] == "undone"
            && ws.json(&["show", work])?["rows"][0]["item"]["block"].is_null())
    })?;
    send("/done")?;
    poll("GUI completion unlocked the dependent", || {
        Ok(ws.cli(&["next", "--ids"])?.trim() == next)
    })?;
    let audit: Value = serde_json::from_str(&ws.cli(&["audit"])?)?;
    let receipt = list(&audit)?.last().context("chat completion receipt")?;
    ensure!(
        receipt["actor"]["input"] == "sdk"
            && receipt["completed"] == serde_json::json!([work])
            && receipt["unlocked"] == serde_json::json!([next]),
        "chat and button did not use the same SDK completion"
    );
    let current = agent.call("daily_workbench", serde_json::json!({"date":mcp::DATE}))?;
    ensure!(
        current["view"] == ws.json(&["workbench", "--date", mcp::DATE])?,
        "MCP and CLI did not converge after the GUI completed the work"
    );
    agent.finish()?;
    // Switching from the picker must not submit or overwrite an unfinished
    // line. Restore the original input only in the scope where it was typed.
    win.paste("/add 根范围草稿")?;
    win.key("ctrl+s")?;
    win.key("Down")?;
    win.key("Return")?;
    win.paste("/add 设计草稿")?;
    win.key("ctrl+s")?;
    win.key("Up")?;
    win.key("Return")?;
    win.key("Return")?;
    poll("root input restored", || {
        Ok(ws.json(&["workbench", "--date", mcp::DATE])?["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["item"]["title"] == "根范围草稿")))
    })?;
    win.key("ctrl+s")?;
    win.key("Down")?;
    win.key("Return")?;
    // The root write advanced the workspace, so the first Enter must
    // retain the old input and request a fresh acknowledgement.
    win.key("Return")?;
    let rows = ws.json(&["workbench", "--date", mcp::DATE])?;
    ensure!(
        !list(&rows["rows"])?
            .iter()
            .any(|r| r["item"]["title"] == "设计草稿"),
        "stale scope input published without review"
    );
    win.key("Return")?;
    poll("scoped input restored", || {
        let rows = ws.json(&["workbench", "--date", mcp::DATE])?;
        Ok(list(&rows["rows"])?
            .iter()
            .any(|r| r["item"]["title"] == "设计草稿" && r["item"]["home"] == design))
    })?;
    win.quit_with("ctrl+q")
}

fn edits(ws: &Workspace, gui_binary: &Path) -> Result<()> {
    let _daemon = ws.init_ui()?;
    let win = Window::open(ws, gui_binary, &["--agenda"])?;
    win.key("a")?;
    win.paste("测试编辑时取消")?;
    win.key("Escape")?;
    ensure!(
        ws.cli(&["next", "--ids"])?.is_empty(),
        "cancelled edit persisted"
    );
    win.key("a")?;
    win.paste("编写交付说明")?;
    win.key("Return")?;
    let first = ws.cli(&["show", "编写交付说明", "--ids"])?;
    let a = first.trim();
    win.check_item(a, "new work", |v| {
        v["item"]["status"] == "todo" && v["blocks"] == serde_json::json!([])
    })?;
    win.key("f")?;
    win.paste("提交复核")?;
    win.key("Return")?;
    let child = ws.cli(&["show", "提交复核", "--ids"])?;
    let b = child.trim();
    win.check_item(b, "blocked follow-up", |v| {
        v["item"]["blocked"] == true && v["prerequisites"][0]["id"] == a
    })?;
    win.key("Escape")?;
    win.key("d")?;
    win.paste("2026-12-20")?;
    win.key("Return")?;
    win.check_item(a, "due date", |v| {
        v["item"]["deadline"]["value"] == "2026-12-20"
    })?;
    win.key("s")?;
    win.key("Return")?;
    ensure!(
        list(&ws.show(a)?["blocks"])?.is_empty(),
        "preview changed the schedule"
    );
    win.key("Return")?;
    win.check_item(a, "new block", |v| {
        v["blocks"][0]["when"]["start"] == "2026-12-19T09:00:00+08:00"
    })?;
    win.key("m")?;
    win.paste("2026-12-19 09:30")?;
    win.key("Return")?;
    ensure!(
        ws.show(a)?["blocks"][0]["when"]["start"] == "2026-12-19T09:00:00+08:00",
        "move preview changed the block"
    );
    win.key("Return")?;
    win.check_item(a, "moved block", |v| {
        v["blocks"][0]["when"]["start"] == "2026-12-19T09:30:00+08:00"
    })?;
    win.key("x")?;
    win.key("Return")?;
    win.check_item(a, "completion", |v| v["item"]["status"] == "completed")?;
    win.check_item(b, "unlocked work", |v| v["item"]["blocked"] == false)?;
    win.key("o")?;
    win.key("Return")?;
    win.check_item(b, "reblocked work", |v| v["item"]["blocked"] == true)?;
    win.key("c")?;
    win.paste("整理发布记录")?;
    win.key("Return")?;
    poll("note in inbox", || {
        Ok(ws.json(&["inbox"])?["items"][0]["title"] == "整理发布记录")
    })?;
    win.key("Return")?;
    win.key("Return")?;
    poll("filed inbox item", || {
        Ok(list(&ws.json(&["inbox"])?["items"])?.is_empty())
    })?;
    ensure!(
        ws.json(&["show", "整理发布记录"])?["data"]["item"]["status"] == "todo",
        "inbox filing"
    );
    win.close()
}

fn resume(ws: &Workspace, gui_binary: &Path) -> Result<()> {
    let mut daemon = ws.init_ui()?;
    let id = ws.cli(&["add", "整理评审结论", "--ids"])?;
    let id = id.trim();
    let prerequisite = ws.cli(&["add", "核对会议记录", "--ids"])?;
    ws.cli(&["due", id, "2026-12-18"])?;
    ws.cli(&["schedule", id, "2026-12-18T09:30", "10:45"])?;
    let win = Window::open(ws, gui_binary, &["--review"])?;
    win.title("工作详情")?;
    win.key("m")?;
    win.key("Return")?;
    win.title("确认修改")?;
    ensure!(
        ws.show(id)?["blocks"][0]["when"]["start"] == "2026-12-18T09:30:00+08:00",
        "early publication"
    );
    win.key("Return")?;
    win.check_item(id, "carryover", |v| {
        v["blocks"][0]["when"]["start"] == "2026-12-19T09:30:00+08:00"
            && v["blocks"][0]["when"]["end"] == "2026-12-19T10:45:00+08:00"
            && v["item"]["deadline"]["value"] == "2026-12-18"
    })?;
    win.title("工作详情")?;
    win.key("n")?;
    win.title("编辑")?;
    win.key("Return")?;
    win.check_item(id, "removed schedule", |v| {
        v["blocks"] == serde_json::json!([])
    })?;
    // A separate client can already see the write while the desktop is
    // still fetching its new revision. Restart only after that read.
    win.title("工作详情")?;
    daemon.stop()?;
    let _restarted = ws.start()?;
    win.key("ctrl+z")?;
    win.title("确认撤回")?;
    win.key("Return")?;
    win.check_item(id, "restored schedule", |v| {
        v["blocks"][0]["when"]["start"] == "2026-12-19T09:30:00+08:00"
    })?;
    win.title("工作详情")?;
    win.key("b")?;
    win.paste("核对会议记录")?;
    win.key("Return")?;
    win.title("确认修改")?;
    ensure!(
        list(&ws.show(id)?["prerequisites"])?.is_empty(),
        "early dependency write"
    );
    win.key("Return")?;
    win.check_item(id, "blocked", |v| {
        v["item"]["blocked"] == true && v["prerequisites"][0]["id"] == prerequisite.trim()
    })?;
    win.key("F9")?;
    win.key("shift+b")?;
    win.key("Return")?;
    win.key("Return")?;
    win.check_item(id, "unblocked", |v| v["item"]["blocked"] == false)?;
    win.key("e")?;
    win.paste("已过期的标题")?;
    let file = ws.unit(id)?;
    mcp::append(&file, "An external addition.")?;
    let expected = fs::read(&file)?;
    win.key("Return")?;
    win.key("Escape")?;
    ensure!(
        fs::read(&file)? == expected,
        "stale GUI edit overwrote external addition"
    );
    win.close()
}

fn plans(ws: &Workspace, gui_binary: &Path) -> Result<()> {
    let mut daemon = ws.init_ui()?;
    let board = Board::seed(ws)?;
    let win = Window::open(ws, gui_binary, &[])?;
    win.key("Return")?;
    win.key("Escape")?;
    win.key("p")?;
    win.key("e")?;
    win.paste("10:30")?;
    win.xdo(&["key", "Tab"])?;
    win.paste("11:15")?;
    win.key("Return")?;
    let current = || ws.json(&["plan", "show", &board.plan]);
    poll("edited plan without conflict", || {
        Ok(list(&current()?["conflicts"])?.is_empty())
    })?;
    win.key("j")?;
    win.key("j")?;
    win.key("space")?;
    ensure!(
        current()?["rows"][2]["selected"] == false,
        "third row still selected"
    );
    win.key("Return")?;
    ensure!(board.check(ws, "draft")?, "preview committed changes");
    win.key("ctrl+Return")?;
    poll("GUI applied plan", || board.check(ws, "applied"))?;
    daemon.stop()?;
    let _restarted = ws.start()?;
    win.key("p")?;
    win.key("u")?;
    win.key("ctrl+Return")?;
    poll("GUI undid plan", || board.check(ws, "undone"))?;
    win.key("z")?;
    win.key("Return")?;
    let plans = ws.json(&["plan", "list"])?;
    let plan = list(&plans["plans"])?
        .iter()
        .find(|p| p["source"] == "GUI")
        .context("GUI-created draft")?;
    let id = text(&plan["id"])?;
    let read = || ws.json(&["plan", "show", id]);
    ensure!(
        read()?["rows"][0]["id"] == board.report,
        "incorrect GUI selection"
    );
    win.key("a")?;
    win.paste("校对数据")?;
    win.xdo(&["key", "Tab"])?;
    win.paste("16:30")?;
    win.xdo(&["key", "Tab"])?;
    win.paste("17:00")?;
    win.key("Return")?;
    ensure!(
        list(&read()?["rows"])?.len() == 2,
        "GUI did not append a row"
    );
    win.key("Return")?;
    ws.cli(&[
        "plan",
        "revise",
        id,
        "--proof",
        text(&read()?["proof"])?,
        "--only",
        "1",
    ])?;
    win.key("ctrl+Return")?;
    ensure!(
        read()?["status"] == "draft" && read()?["rows"][1]["selected"] == false,
        "stale confirmation overwrote new revision"
    );
    win.key("r")?;
    win.key("Return")?;
    let file = ws.unit(&board.report)?;
    mcp::append(&file, "Changed after preview.")?;
    let expected = fs::read(&file)?;
    win.key("ctrl+Return")?;
    win.key("r")?;
    ensure!(
        read()?["status"] == "draft" && !list(&read()?["issues"])?.is_empty(),
        "external edit missed"
    );
    win.key("space")?;
    win.key("j")?;
    win.key("space")?;
    win.key("Return")?;
    win.key("ctrl+Return")?;
    poll("partial re-approval", || Ok(read()?["status"] == "applied"))?;
    ensure!(
        fs::read(file)? == expected
            && ws.show(&board.check)?["blocks"][0]["when"]["start"] == "2026-12-19T16:30:00+08:00",
        "partial re-approval lost external edit"
    );
    win.close()
}

fn environment(ws: &Workspace, binary: &Path) -> Result<()> {
    ws.cli(&["workspace", "init", "研究室"])?;
    let _daemon = ws.start()?;
    let snapshot =
        || -> Result<Value> { Ok(serde_json::from_str(&ws.cli(&["workspace", "show"])?)?) };
    let win = Window::open(ws, binary, &[])?;
    win.key("ctrl+s")?;
    win.title("选择范围")?;
    let markdown = "# 研究室\n\n核对同一对象在多个集合中的身份。";
    for (key, value, seq) in [("n", "验证集", 1), ("m", markdown, 2)] {
        win.key(key)?;
        win.paste(value)?;
        win.key("ctrl+Return")?;
        poll("Scope edit published", || {
            Ok(snapshot()?["cursor"]["seq"] == seq)
        })?;
        win.title("选择范围")?;
    }
    let state = snapshot()?;
    let root = &state["cursor"]["root"];
    ensure!(
        list(&state["scopes"])?
            .iter()
            .any(|s| s["home"] == *root && s["name"] == "验证集"),
        "missing child Scope"
    );
    let doc = &state["resources"][0];
    let id = text(&doc["id"])?;
    ensure!(
        doc["home"] == *root
            && doc["media"] == "text/markdown"
            && list(&state["relations"])?
                .iter()
                .any(|r| r["kind"] == "describes" && r["source"] == *root && r["target"] == id)
            && ws.cli(&["workspace", "resource", "read", id])? == markdown,
        "wrong Markdown revision or scope description"
    );
    for key in ["F2", "2", "3", "F2", "ctrl+l"] {
        win.key(key)?;
    }
    let send = |win: &Window, line: &str| -> Result<()> {
        win.title("会话")?;
        win.paste(line)?;
        win.key("Return")?;
        win.title("会话")
    };
    send(&win, "/notes")?;
    win.key("ctrl+n")?;
    send(&win, "/chat-title 交付复核")?;
    win.quit_with("ctrl+q")?;

    // The reopened GUI must be able to select the first thread by position.
    // Read the resulting order via a separate shell, without parsing local files.
    let win = Window::open(ws, binary, &["--chat"])?;
    send(&win, "/switch 2")?;
    send(&win, "/chat-title 范围核对")?;
    win.quit_with("ctrl+q")?;
    let shell: Value = serde_json::from_str(&ws.input(&["shell"], Some("/sessions\n/exit\n"))?)?;
    let threads = text(&shell["message"])?;
    ensure!(
        threads.lines().count() == 2
            && threads.starts_with("1 · 范围核对 · 2 条")
            && threads.contains("2 · 交付复核 · 0 条"),
        "unexpected reopened conversations: {threads}"
    );
    ensure!(
        snapshot()? == state,
        "browsing or reopening changed the workspace"
    );
    Ok(())
}

pub(crate) fn gui(bin_dir: &Path, gui_binary: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let portable =
        install::run(scratch.path(), bin_dir, gui_binary).context("standalone desktop")?;
    println!(
        "GUI split install, missing core, service-only, IPC mismatch and SDK completion in owner and restricted windows passed"
    );
    windows::run(
        &Workspace::new(bin_dir, &scratch.path().join("windows"))?,
        gui_binary,
    )
    .context("same-Scope desktop windows")?;
    println!(
        "GUI independent navigation, shared plan commit and continued use after closing the first window passed"
    );
    drag::run(
        &Workspace::new(bin_dir, &scratch.path().join("drag"))?,
        gui_binary,
    )
    .context("desktop timeline drag and conflict review")?;
    println!("GUI drag preview, cancellation, scheduling, move, undo and occupied drop passed");
    environment(
        &Workspace::new(bin_dir, &scratch.path().join("environment"))?,
        gui_binary,
    )
    .context("GUI Scope directory and conversations")?;
    println!("GUI root, child, Markdown, set views and reopened conversations passed");
    journal::run(
        &Workspace::new(bin_dir, &scratch.path().join("journal"))?,
        gui_binary,
    )
    .context("GUI Scope journal and linked work")?;
    println!(
        "GUI root and child journals, four time scales, Markdown revisions and linked work passed"
    );
    desktop::decisions(
        &Workspace::new(bin_dir, &scratch.path().join("decisions"))?,
        gui_binary,
    )
    .context("desktop multi-select and conflicting schedule")?;
    println!("GUI selection order, batch preview, atomic undo and explicit overlap passed");
    desktop::run(scratch.path(), &portable).context("desktop first launch and recovery")?;
    println!(
        "GUI first launch, scheduling, service interruption, completion, restore and reopening passed"
    );
    shell::interactive(
        &Workspace::new(bin_dir, &scratch.path().join("user"))?,
        |peer| {
            let win = Window::open(peer, gui_binary, &["--chat", "--timezone", "UTC"])?;
            win.paste("/agent writer")?;
            win.key("Return")?;
            win.title("会话")?;
            win.paste("/ask --focus rewrite")?;
            win.key("Return")?;
            win.title("会话 · 草案")?;
            win.quit_with("ctrl+q")
        },
    )
    .context("GUI named Shell")?;
    println!("GUI named User and adapter passed");
    let ws = Workspace::new(bin_dir, &scratch.path().join("single-root"))?;
    single_root(&ws, gui_binary).context("GUI single-root workbench")?;
    println!(
        "GUI SQLite Scope conversations, MCP draft, CLI conflict, restart, undo and unlock passed"
    );
    for (name, scenario) in [
        ("edits", edits as fn(&Workspace, &Path) -> Result<()>),
        ("resume", resume),
        ("plans", plans),
    ] {
        let ws = Workspace::new(bin_dir, &scratch.path().join(name))?;
        scenario(&ws, gui_binary).with_context(|| format!("GUI {name}"))?;
        ws.cli(&["validate"])?;
        println!("GUI {name} passed");
    }
    Ok(())
}
