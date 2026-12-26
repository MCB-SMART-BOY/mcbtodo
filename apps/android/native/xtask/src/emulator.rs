//! Check the cold-started board and the export-only preview on the CI emulator.
//! Never restart the application or dismiss an application error.
use anyhow::{Context, Result, ensure};
use roxmltree::Document;
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const SERIAL: &str = "emulator-5554";
const APP: &str = "io.github.mcbsmartboy.mcbtodo";
const PREVIEW: &str = "io.github.mcbsmartboy.mcbtodo.preview";
const TITLE: &str = "io.github.mcbsmartboy.mcbtodo:id/item_title";

pub fn check(out: &Path) -> Result<()> {
    let serial = env::var("ANDROID_SERIAL").ok();
    for app in [APP, PREVIEW] {
        verify(out, serial.as_deref(), app, adb, || {
            thread::sleep(Duration::from_secs(1))
        })?;
    }
    Ok(())
}

fn adb(args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("timeout")
        .args(["-k", "1", "8", "adb", "-s", SERIAL])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .context("running adb on the CI emulator")?;
    ensure!(output.status.success(), "adb {args:?}: {}", output.status);
    Ok(output.stdout)
}

fn pid(bytes: &[u8]) -> Result<u32> {
    let id = std::str::from_utf8(bytes)?.trim().parse::<u32>()?;
    ensure!(id > 0, "missing mcbtodo process");
    Ok(id)
}

fn verify(
    out: &Path,
    serial: Option<&str>,
    app: &str,
    mut invoke: impl FnMut(&[&str]) -> Result<Vec<u8>>,
    mut pause: impl FnMut(),
) -> Result<()> {
    ensure!(serial == Some(SERIAL), "expected ANDROID_SERIAL={SERIAL}");
    ensure!(out.is_dir(), "missing evidence directory {}", out.display());
    let name = invoke(&["emu", "avd", "name"])?;
    ensure!(
        std::str::from_utf8(&name)?.lines().next() == Some("mcbtest"),
        "expected the mcbtest virtual phone"
    );
    let mut export_ready = false;
    let prefix = if app == PREVIEW {
        invoke(&[
            "shell",
            "am",
            "start",
            "-W",
            "-n",
            &format!("{PREVIEW}/{APP}.MainActivity"),
        ])?;
        "workspace-preview"
    } else {
        "workspace"
    };
    let query = ["shell", "pidof", app];
    let original = pid(&invoke(&query)?)?;
    let mut rows = Vec::new();
    for attempt in 1..=10 {
        if attempt > 1 {
            pause();
        }
        let remote = format!("/data/local/tmp/{prefix}-{attempt}.xml");
        let capture = (|| -> Result<_> {
            let image = invoke(&["exec-out", "screencap", "-p"])?;
            fs::write(out.join(format!("{prefix}.png")), &image)?;
            invoke(&["shell", "uiautomator", "dump", &remote])?;
            let xml = invoke(&["exec-out", "cat", &remote])?;
            fs::write(out.join(format!("{prefix}.xml")), &xml)?;
            Ok((image, String::from_utf8(xml)?))
        })();
        let (image, xml) = match capture {
            Ok(files) => files,
            Err(error) => {
                eprintln!("Capture {attempt} failed: {error:#}");
                continue;
            }
        };
        let tree = match Document::parse(&xml) {
            Ok(tree) => tree,
            Err(error) => {
                eprintln!("Capture {attempt} failed: {error}");
                continue;
            }
        };
        // A complete hierarchy containing an error is a failure, even when
        // the workspace behind the system dialog already shows both rows.
        match inspect(&tree)? {
            Screen::Wait(x, y) => {
                eprintln!("Pixel Launcher ANR obscured the workspace, choosing Wait");
                let base = out.join(format!("{prefix}-launcher-{attempt}"));
                fs::write(base.with_extension("png"), image)?;
                fs::write(base.with_extension("xml"), xml)?;
                invoke(&["shell", "input", "tap", &x.to_string(), &y.to_string()])?;
            }
            Screen::Rows(_) if app == PREVIEW => {
                export_ready = preview_ready(&tree)?;
                if export_ready {
                    break;
                }
            }
            Screen::Rows(titles) => {
                rows = titles;
                if rows.len() >= 2 {
                    break;
                }
            }
        }
    }
    ensure!(
        pid(&invoke(&query)?)? == original,
        "mcbtodo process changed"
    );
    if app == PREVIEW {
        ensure!(export_ready, "preview did not open the migration screen");
        return Ok(());
    }
    rows.sort_unstable();
    ensure!(
        rows == ["整理车票", "核对行程"],
        "unexpected task rows {rows:?}"
    );
    Ok(())
}

fn preview_ready(tree: &Document<'_>) -> Result<bool> {
    let (mut title, mut export, mut pending, mut keep) = (false, false, false, false);
    for node in tree
        .descendants()
        .filter(|node| node.attribute("package") == Some(PREVIEW))
    {
        let text = node.attribute("text").unwrap_or_default();
        let id = node.attribute("resource-id").unwrap_or_default();
        match id.rsplit('/').next() {
            Some("handoff_title") => title = text == "迁出到正式版",
            Some("handoff_export") => {
                export = text == "选择位置并迁出"
                    && node.attribute("enabled") == Some("true")
                    && node.attribute("clickable") == Some("true");
            }
            Some("tasks" | "submit" | "retry" | "data") => {
                anyhow::bail!("preview opened the old board")
            }
            _ => {}
        }
        pending |= text.contains("待处理请求");
        keep |= text.contains("请勿卸载");
    }
    Ok(title && export && pending && keep)
}

#[derive(Debug, PartialEq, Eq)]
enum Screen {
    Wait(u32, u32),
    Rows(Vec<String>),
}

fn inspect(tree: &Document<'_>) -> Result<Screen> {
    let mut rows = Vec::new();
    let mut launcher = false;
    let mut error_dialog = false;
    let mut waits = Vec::new();
    for node in tree.descendants().filter(|node| node.has_tag_name("node")) {
        let text = node.attribute("text").unwrap_or_default();
        let id = node.attribute("resource-id").unwrap_or_default();
        match node.attribute("package") {
            Some(APP) if id == TITLE => rows.push(text.chars().take(4).collect::<String>()),
            Some("android") => {
                ensure!(
                    !text.to_ascii_lowercase().starts_with("mcbtodo "),
                    "Android reported a problem with mcbtodo: {text}"
                );
                launcher |= text.replace('’', "'") == "Pixel Launcher isn't responding";
                error_dialog |= id.starts_with("android:id/aerr_");
                if id == "android:id/aerr_wait"
                    && text == "Wait"
                    && node.attribute("enabled") == Some("true")
                    && node.attribute("clickable") == Some("true")
                {
                    waits.push(node.attribute("bounds").unwrap_or_default());
                }
            }
            _ => {}
        }
    }
    if launcher {
        ensure!(
            waits.len() == 1,
            "missing or ambiguous Pixel Launcher Wait action"
        );
        return wait_button(waits[0]);
    }
    ensure!(!error_dialog, "unexpected Android application error");
    Ok(Screen::Rows(rows))
}

fn wait_button(bounds: &str) -> Result<Screen> {
    fn pair(value: &str) -> Result<(u32, u32)> {
        let (x, y) = value.split_once(',').context("missing button coordinate")?;
        ensure!(
            [x, y].iter().all(|s| s.bytes().all(|b| b.is_ascii_digit())),
            "invalid button coordinate"
        );
        Ok((x.parse()?, y.parse()?))
    }
    let (start, end) = bounds
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.split_once("]["))
        .context("invalid Pixel Launcher Wait bounds")?;
    let (left, top) = pair(start)?;
    let (right, bottom) = pair(end)?;
    ensure!(left < right && top < bottom, "empty Wait button");
    Ok(Screen::Wait(left.midpoint(right), top.midpoint(bottom)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCHER: &str = r#"<node package="android" text="Pixel Launcher isn’t responding"/>"#;
    const WAIT: &str = r#"<node package="android" resource-id="android:id/aerr_wait" text="Wait" enabled="true" clickable="true" bounds="[1,2][10,12]"/>"#;

    fn hierarchy(nodes: &str) -> String {
        format!("<hierarchy>{nodes}</hierarchy>")
    }

    fn row(title: &str) -> String {
        format!(r#"<node package="{APP}" resource-id="{TITLE}" text="{title}"/>"#)
    }

    #[test]
    fn preview_requires_direct_export_and_data_retention_notice() {
        let nodes = format!(
            r#"
            <node package="{PREVIEW}" resource-id="{PREVIEW}:id/handoff_title" text="迁出到正式版"/>
            <node package="{PREVIEW}" text="包含待处理请求"/>
            <node package="{PREVIEW}" text="请勿卸载本应用"/>
            <node package="{PREVIEW}" resource-id="{PREVIEW}:id/handoff_export"
                  text="选择位置并迁出" enabled="true" clickable="true"/>"#
        );
        let ready = |input: &str| preview_ready(&Document::parse(&hierarchy(input))?);
        assert!(ready(&nodes).unwrap());
        for missing in ["待处理请求", "请勿卸载", "true", "选择位置并迁出", PREVIEW]
        {
            assert!(!ready(&nodes.replace(missing, "")).unwrap());
        }
        assert!(ready(&nodes.replace("handoff_export", "retry")).is_err());
    }

    #[test]
    fn only_the_specific_launcher_wait_action_is_allowed() {
        let valid = format!("{LAUNCHER}{WAIT}");
        let read = |nodes: &str| inspect(&Document::parse(&hierarchy(nodes))?);
        assert_eq!(read(&valid).unwrap(), Screen::Wait(5, 7));
        for invalid in [
            LAUNCHER.into(),
            WAIT.into(),
            format!("{valid}{WAIT}"),
            valid.replace("true", "false"),
            valid.replace("[1,2]", "[-1,2]"),
            valid.replace("[1,2]", "[10,3]"),
            valid.replace("[1,2]", "[1,2]extra"),
            format!(r#"{valid}<node package="android" text="MCBTODO keeps stopping"/>"#),
            r#"<node package="android" resource-id="android:id/aerr_close"/>"#.into(),
        ] {
            assert!(read(&invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn refuses_other_devices_before_capture() -> Result<()> {
        let out = tempfile::tempdir()?;
        for serial in [None, Some("emulator-5556"), Some("physical")] {
            assert!(verify(out.path(), serial, APP, |_| panic!("adb invoked"), || {}).is_err());
        }
        let wrong_avd = |args: &[&str]| {
            assert_eq!(args, ["emu", "avd", "name"]);
            Ok(b"unrelated\nOK\n".to_vec())
        };
        assert!(verify(out.path(), Some(SERIAL), APP, wrong_avd, || {}).is_err());
        Ok(())
    }

    #[test]
    fn retries_captures_and_preserves_launcher_evidence() -> Result<()> {
        let out = tempfile::tempdir()?;
        let mut pauses = 0;
        let mut attempts = 0;
        let mut taps = 0;
        let launcher = hierarchy(&format!("{LAUNCHER}{WAIT}"));
        let rows = hierarchy(&format!(
            "{}{}{}{}",
            row("核对行程 🌱"),
            row("整理车票"),
            row("其他程序").replace(APP, "example.other"),
            row("其他文本").replace("item_title", "label")
        ));
        verify(
            out.path(),
            Some(SERIAL),
            APP,
            |args| match args {
                ["emu", "avd", "name"] => Ok(b"mcbtest\r\nOK\r\n".to_vec()),
                ["shell", "pidof", APP] => Ok(b"714\n".to_vec()),
                ["exec-out", "screencap", "-p"] => {
                    attempts += 1;
                    ensure!(attempts > 1, "screen not ready");
                    Ok(vec![attempts])
                }
                ["shell", "uiautomator", "dump", _] => Ok(vec![]),
                ["exec-out", "cat", _] => Ok(match attempts {
                    2 => b"<truncated".to_vec(),
                    3 => launcher.as_bytes().to_vec(),
                    _ => rows.as_bytes().to_vec(),
                }),
                ["shell", "input", "tap", "5", "7"] => {
                    taps += 1;
                    Ok(vec![])
                }
                _ => panic!("unexpected adb call {args:?}"),
            },
            || pauses += 1,
        )?;
        assert_eq!((attempts, pauses, taps), (4, 3, 1));
        assert_eq!(fs::read(out.path().join("workspace-launcher-3.png"))?, [3]);
        assert_eq!(
            fs::read_to_string(out.path().join("workspace-launcher-3.xml"))?,
            launcher
        );
        assert_eq!(fs::read(out.path().join("workspace.png"))?, [4]);
        assert_eq!(fs::read_to_string(out.path().join("workspace.xml"))?, rows);
        Ok(())
    }

    #[test]
    fn rejects_restarts_and_duplicate_or_incomplete_rows() -> Result<()> {
        let out = tempfile::tempdir()?;
        let good = row("核对行程") + &row("整理车票");
        for (nodes, restart, attempts) in [
            (good.clone(), true, 1),
            (row("核对行程") + &row("核对行程"), false, 1),
            (good + &row("额外行"), false, 1),
            (row("整理车票"), false, 10),
        ] {
            let mut count = 0;
            let result = verify(
                out.path(),
                Some(SERIAL),
                APP,
                |args| match args {
                    ["emu", "avd", "name"] => Ok(b"mcbtest\n".to_vec()),
                    ["shell", "pidof", APP] => Ok(if restart && count > 0 {
                        b"101".to_vec()
                    } else {
                        b"100".to_vec()
                    }),
                    ["exec-out", "screencap", "-p"] | ["shell", "uiautomator", "dump", _] => {
                        Ok(vec![])
                    }
                    ["exec-out", "cat", _] => {
                        count += 1;
                        Ok(hierarchy(&nodes).into_bytes())
                    }
                    _ => panic!("unexpected adb call {args:?}"),
                },
                || {},
            );
            assert!(result.is_err());
            assert_eq!(count, attempts);
        }
        Ok(())
    }
}
