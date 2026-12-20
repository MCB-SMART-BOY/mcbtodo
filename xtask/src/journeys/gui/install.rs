//! The GUI may be installed alone, alongside the core, or in a different prefix.
use super::*;
use mcbtodo_platform::workspace::{
    BACKUP_MANIFEST,
    manifest::{UPGRADE_SOURCE, manifest_for},
};
use std::{io::Read, os::unix::net::UnixListener};

pub(super) fn run(scratch: &Path, bin_dir: &Path, gui: &Path) -> Result<PathBuf> {
    // Symlinks would make current_exe() point back into the build tree.
    let portable = scratch.join("bin");
    let core = scratch.join("Core Tools");
    let desktop = scratch.join("Desktop");
    for dir in [&portable, &core, &desktop] {
        fs::create_dir(dir)?;
    }
    for (name, source, dir) in [
        ("mcbtodo-gui", gui.to_owned(), &desktop),
        ("mcbtodo", bin_dir.join("mcbtodo"), &core),
    ] {
        let source = source.canonicalize()?;
        let target = dir.join(name);
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(source, &target)?;
        }
        fs::hard_link(target, portable.join(name))?;
    }
    let standalone = desktop.join("mcbtodo-gui");
    let sibling = portable.join("mcbtodo-gui");
    let ws = Workspace::new(&core, &scratch.join("split"))?;
    let untouched = || -> Result<()> {
        let root = ws.paths.vault_root();
        ensure!(
            !root.join(".mcb").try_exists()?
                && !root.join(".mcb-init").try_exists()?
                && !ws.paths.socket_path().try_exists()?,
            "setup created a workspace or started a service"
        );
        Ok(())
    };
    let win = Window::launch(&ws, &standalone, &["--agenda"])?;
    ensure!(
        !ws.paths.config_path().try_exists()? && !ws.paths.vault_root().try_exists()?,
        "shortcut initialized an empty home without consent"
    );
    win.title("首次启动")?;
    untouched()?;
    win.key("Return")?;
    win.title("首次启动")?;
    win.quit_with("ctrl+q")?;
    untouched()?;

    // No service exists. The GUI must reject an old local executable before
    // it can create a root, even when a matching sibling is available.
    let obsolete = scratch.join("obsolete");
    fs::create_dir(&obsolete)?;
    let probe = obsolete.join("probe.rs");
    fs::write(
        &probe,
        r#"fn main() {
    let exe = std::env::current_exe().unwrap();
    let invocation = std::env::args().skip(1).collect::<Vec<_>>();
    if invocation == ["--version"] {
        std::fs::write(exe.with_file_name("probed"), "").unwrap();
        println!("mcbtodo 0.0.0");
    } else {
        std::fs::write(exe.with_file_name("unexpected"), invocation.join(" ")).unwrap();
    }
}"#,
    )?;
    ensure!(
        Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg(&probe)
            .arg("-o")
            .arg(obsolete.join("mcbtodo"))
            .status()?
            .success(),
        "building the obsolete core probe"
    );
    // Directory markers suffice for discovery. A rejected core must never
    // receive the source path or even prepare state for a restore or upgrade.
    let backup = obsolete.join("backup");
    let old = obsolete.join("old");
    fs::create_dir(&backup)?;
    fs::write(backup.join(BACKUP_MANIFEST), "{}")?;
    fs::create_dir_all(old.join(".mcb"))?;
    fs::write(
        old.join(".mcb/manifest.toml"),
        manifest_for(
            "00000000-0000-4000-9000-000000000001".parse()?,
            UPGRADE_SOURCE,
        ),
    )?;
    for (args, title) in [
        (&["--setup"][..], "首次启动"),
        (
            &[
                "--choose",
                "--vault",
                backup.to_str().context("backup path")?,
            ],
            "恢复工作区",
        ),
        (
            &["--choose", "--vault", old.to_str().context("upgrade path")?],
            "升级工作区",
        ),
    ] {
        let win = Window::launch_with_runtime(&ws, &sibling, args, Some(&obsolete))?;
        win.title(title)?;
        win.key("Return")?;
        poll("local core version check", || {
            ensure!(
                !obsolete.join("unexpected").try_exists()?,
                "GUI invoked the incompatible core before checking its version"
            );
            Ok(obsolete.join("probed").try_exists()?)
        })?;
        win.title(title)?;
        win.quit_with("ctrl+q")?;
        fs::remove_file(obsolete.join("probed"))?;
        ensure!(
            !obsolete.join("unexpected").try_exists()?
                && !ws.paths.state_dir().try_exists()?
                && !ws.paths.vault_root().try_exists()?,
            "incompatible core was used for {title}"
        );
    }

    // A shortcut cannot implicitly initialize an empty Markdown home.
    let win = Window::launch_with_runtime(
        &ws,
        &standalone,
        &["--agenda", "--date", mcp::DATE, "--timezone", "UTC"],
        Some(&core),
    )?;
    ensure!(
        !ws.paths.config_path().try_exists()? && !ws.paths.vault_root().try_exists()?,
        "shortcut initialized an empty home without consent"
    );
    win.title("首次启动")?;
    untouched()?;
    win.key("Return")?;
    win.title("工作台")?;
    win.quit_with("ctrl+q")?;
    let stopped = || {
        poll("last attached window closed", || {
            Ok(!ws.paths.socket_path().try_exists()?)
        })
    };
    stopped()?;

    // Opening a named workspace with --date performs service discovery before
    // creating any GPUI window. A successful sibling fallback would be a bug.
    let blocked = scratch.join("blocked");
    fs::create_dir(&blocked)?;
    fs::write(blocked.join("mcbtodo"), b"")?;
    fs::set_permissions(blocked.join("mcbtodo"), fs::Permissions::from_mode(0o600))?;
    for (dir, expected) in [
        (&desktop, "找不到核心程序"),
        (&blocked, "Permission denied"),
    ] {
        let out = ws
            .command(sibling.to_str().context("GUI path")?)
            .env("MCB_RUNTIME_DIR", dir)
            .args(["--date", mcp::DATE])
            .output()?;
        ensure!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(expected),
            "explicit runtime {dir:?} was ignored or misdiagnosed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        stopped()?;
    }
    windows::completion(&ws, &ws, &standalone, Some(&core), None).context("owner completion")?;
    stopped()?;

    // Now no executable is adjacent or configured. A signed client can use
    // the existing service, but must not own its lifetime.
    let ws = Workspace::new(&core, &scratch.join("delegated"))?;
    let init: Value = serde_json::from_str(&ws.cli(&["workspace", "init", "项目"])?)?;
    let mut daemon = ws.start()?;
    let (peer, identity) = shell::account(&ws, text(&init["root"])?, "peer")?;
    let grant: Value = serde_json::from_str(&ws.cli(&[
        "grant",
        text(&identity["user"]["id"])?,
        "--rights",
        "read,write",
    ])?)?;
    windows::completion(&ws, &peer, &standalone, None, Some(text(&grant["id"])?))
        .context("delegated completion")?;
    ensure!(
        daemon.0.try_wait()?.is_none(),
        "GUI stopped the external service"
    );
    daemon.stop()?;
    if ws.paths.socket_path().try_exists()? {
        fs::remove_file(ws.paths.socket_path())?;
    }
    // Even with the core available, a named session cannot take ownership
    // of a workspace when the service disappears.
    let out = peer
        .command(sibling.to_str().context("GUI path")?)
        .args(["--date", mcp::DATE])
        .output()?;
    ensure!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("workspace daemon not running")
            && !ws.paths.socket_path().try_exists()?,
        "signed GUI did not fail closed on service loss"
    );
    old_service(&ws, &sibling)?;
    Ok(portable)
}

// A current binary beside the GUI must not mask a running older service.
// Model the old endpoint's first reply only, before any workspace command.
fn old_service(ws: &Workspace, gui: &Path) -> Result<()> {
    let socket = ws.paths.socket_path();
    let listener = UnixListener::bind(&socket)?;
    listener.set_nonblocking(true)?;
    let mut gui = Daemon(
        ws.command(gui.to_str().context("GUI path")?)
            .args(["--date", mcp::DATE])
            .stderr(Stdio::piped())
            .spawn()?,
    );
    poll("first request to the old service", || {
        let (mut stream, _) = match listener.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(false),
            result => result?,
        };
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut header = [0; 4];
        stream.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        ensure!((1..=65536).contains(&size), "unexpected initial frame");
        stream.read_exact(&mut vec![0; size])?;
        let reply = br#"{"protocol_version":2,"body":{"Err":"old service"}}"#;
        stream.write_all(&(reply.len() as u32).to_be_bytes())?;
        stream.write_all(reply)?;
        Ok(true)
    })?;
    poll("GUI rejected an old service", || {
        let Some(status) = gui.0.try_wait()? else {
            return Ok(false);
        };
        let mut detail = String::new();
        gui.0
            .stderr
            .take()
            .context("desktop diagnostic")?
            .read_to_string(&mut detail)?;
        ensure!(
            !status.success() && detail.contains("unsupported IPC protocol version: 2"),
            "expected incompatible service diagnostic: {detail}"
        );
        Ok(true)
    })
}
