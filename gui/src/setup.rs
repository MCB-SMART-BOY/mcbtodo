use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result, bail, ensure};
use gpui_kit::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use mcbtodo_client::desk::{Desk, is_workspace};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::ProtocolError;

use crate::{Opening, launch, run_desk, widgets::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RootKind {
    Sqlite,
    Empty,
    Other,
}

fn classify(root: &Path) -> Result<RootKind> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(RootKind::Empty),
        Err(e) => Err(e.into()),
        Ok(meta)
            if (meta.is_dir() || meta.is_symlink() && root.is_dir()) && is_workspace(root)? =>
        {
            Ok(RootKind::Sqlite)
        }
        Ok(meta) if meta.is_dir() => Ok(if fs::read_dir(root)?.next().transpose()?.is_none() {
            RootKind::Empty
        } else {
            RootKind::Other
        }),
        Ok(_) => Ok(RootKind::Other),
    }
}

fn installed(name: &str) -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

fn open_sqlite(paths: &WorkspacePaths, root: &Path) -> Result<Desk> {
    let zone = paths.load_optional_config()?.unwrap_or_default().timezone;
    let connect = || Desk::open_in(paths, root.to_path_buf(), zone, None, None);
    let first_error = match connect() {
        Ok(desk) => return Ok(desk),
        Err(error) => error,
    };

    // Only start a daemon on an absent or stale socket, never replace a live
    // daemon for a different root or hide a genuine authorization error.
    let unavailable = matches!(
        first_error.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::Io(error)) if error.kind() == io::ErrorKind::NotConnected
    );
    if !unavailable {
        return Err(first_error);
    }

    let mut start = Command::new("systemctl");
    if root == paths.vault_root() {
        start.args(["--user", "start", "mcbtodo-daemon.service"]);
    } else {
        start = Command::new("systemd-run");
        start.args(["--user", "--collect", "--unit=mcbtodo-desktop-workspace"]);
        start
            .arg(installed("mcbtodo-daemon")?)
            .arg("--vault")
            .arg(root);
    }
    let result = start.output().context("启动 mcbtodo 用户服务")?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr).trim()
    );

    for _ in 0..20 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(desk) = connect() {
            return Ok(desk);
        }
    }
    connect().context("无法连接此工作区：若另一个工作区正在运行，请先关闭其服务")
}

pub fn run_setup(paths: WorkspacePaths) -> Result<()> {
    let default = paths.vault_root();
    let alternate = paths.data_dir().join("desktop-workspace");
    let (root, kind, legacy) = match classify(&default)? {
        RootKind::Other => {
            let kind = classify(&alternate)?;
            (alternate, kind, true)
        }
        kind => (default, kind, false),
    };

    let error = if kind == RootKind::Sqlite && !legacy {
        match open_sqlite(&paths, &root) {
            Ok(desk) => {
                return run_desk(
                    desk,
                    Opening {
                        date: None,
                        chat: false,
                        review: false,
                        agenda: false,
                    },
                );
            }
            Err(e) => Some(format!("{e:#}")),
        }
    } else {
        None
    };

    launch(
        |_| {},
        move |window, _| {
            window.set_window_title("mcbtodo · 首次启动");
            Setup {
                paths,
                root,
                kind,
                legacy,
                error,
                busy: false,
            }
        },
    )
}

struct Setup {
    paths: WorkspacePaths,
    root: PathBuf,
    kind: RootKind,
    legacy: bool,
    error: Option<String>,
    busy: bool,
}

impl Setup {
    fn open(paths: &WorkspacePaths, root: &Path, create: bool) -> Result<()> {
        if create {
            ensure!(classify(root)? == RootKind::Empty, "所选路径已不再为空");
            let init = Command::new(installed("mcb")?)
                .arg("--vault")
                .arg(root)
                .args(["workspace", "init", "工作室"])
                .output()
                .context("初始化 SQLite 工作区")?;
            ensure!(
                init.status.success(),
                "{}",
                String::from_utf8_lossy(&init.stderr).trim()
            );
        }
        ensure!(classify(root)? == RootKind::Sqlite, "未找到 SQLite 工作区");
        open_sqlite(paths, root)?;
        Command::new(std::env::current_exe()?)
            .arg("--vault")
            .arg(root)
            .stdin(Stdio::null())
            .spawn()
            .context("打开桌面工作台")?;
        Ok(())
    }

    fn open_markdown(&self) -> Result<()> {
        if classify(&self.paths.vault_root())? != RootKind::Other {
            bail!("原库已变化，请重新打开应用");
        }
        let response =
            mcbtodo_protocol::request(self.paths.socket_path(), mcbtodo_protocol::Request::Status);
        if matches!(response, Err(ProtocolError::Io(ref error)) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused))
        {
            let service = Command::new("systemctl")
                .args(["--user", "start", "mcbtodo-daemon.service"])
                .output()
                .context("启动原有工作区用户服务")?;
            ensure!(
                service.status.success(),
                "{}",
                String::from_utf8_lossy(&service.stderr).trim()
            );
        }
        Command::new(std::env::current_exe()?)
            .stdin(Stdio::null())
            .spawn()
            .context("打开原有工作区")?;
        Ok(())
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cap = match self.kind {
            RootKind::Empty => "在此创建新 SQLite 工作区",
            RootKind::Sqlite if self.error.is_some() => "重试连接 SQLite 工作区",
            RootKind::Sqlite => "打开 SQLite 工作区",
            RootKind::Other => "目标目录不为空，不会覆盖",
        };
        let button = |id, label| {
            row()
                .id(id)
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(CARD))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .child(label)
        };
        let mut actions = row();
        if self.kind != RootKind::Other {
            actions = actions.child(button("setup-sqlite", cap).on_click(cx.listener(
                |setup, _, _, cx| {
                    if setup.busy {
                        return;
                    }
                    setup.busy = true;
                    setup.error = None;
                    let paths = setup.paths.clone();
                    let root = setup.root.clone();
                    let create = setup.kind == RootKind::Empty;
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let (result, kind) = cx
                            .background_spawn(async move {
                                (Self::open(&paths, &root, create), classify(&root).ok())
                            })
                            .await;
                        let _ = this.update(cx, |setup, cx| {
                            setup.busy = false;
                            if let Some(kind) = kind {
                                setup.kind = kind;
                            }
                            match result {
                                Ok(()) => cx.quit(),
                                Err(error) => {
                                    setup.error = Some(format!("{error:#}"));
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                },
            )));
        }
        if self.legacy && !self.busy {
            actions = actions.child(button("setup-legacy", "打开原有 Markdown 工作区").on_click(
                cx.listener(|setup, _, _, cx| match setup.open_markdown() {
                    Ok(()) => cx.quit(),
                    Err(error) => {
                        setup.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }),
            ));
        }

        column()
            .size_full()
            .p(px(32.))
            .gap_3()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(title("mcbtodo 桌面工作区"))
            .child(div().child(if self.legacy {
                "已发现原有工作区。新建 SQLite 不会迁移或覆盖原有文件。"
            } else {
                "工作区保存在本机。仅在你确认后才会创建。"
            }))
            .child(div().child(self.root.display().to_string()))
            .child(div().child(if self.busy {
                "正在打开工作区…".to_owned()
            } else {
                self.error.clone().unwrap_or_default()
            }))
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_empty_occupied_and_reserved_roots_without_writes() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "mcbtodo-gui-setup-{}",
            mcbtodo_domain::Id::new_v4()
        ));
        assert_eq!(classify(&root)?, RootKind::Empty);
        assert!(!root.exists());
        fs::create_dir(&root)?;
        assert_eq!(classify(&root)?, RootKind::Empty);
        fs::write(root.join("work.md"), "existing")?;
        assert_eq!(classify(&root)?, RootKind::Other);
        assert_eq!(fs::read(root.join("work.md"))?, b"existing");
        fs::create_dir(root.join(".mcb"))?;
        assert_eq!(classify(&root)?, RootKind::Sqlite);
        fs::remove_dir_all(&root)?;
        Ok(())
    }
}
