//! Resolve a workspace before starting anything. Never turn a read failure
//! into permission to create an empty workspace or replace a live owner.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result, bail, ensure};
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, PathPromptOptions, Render, StatefulInteractiveElement as _,
    Styled as _, Window, actions, div, px, rgb,
};
use mcbtodo_client::desk::{
    BACKUP_MANIFEST, Desk, installed, is_workspace, location, requires_upgrade,
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::ProtocolError;

use crate::{
    Opening,
    desk::{self, Workbench},
    launch,
    widgets::*,
};

actions!(onboarding, [Continue, Browse, Quit]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Empty,
    Current,
    Upgrade,
    Backup,
    Other,
    Unavailable,
}

fn classify(root: &Path) -> Result<Kind> {
    let meta = match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kind::Empty),
        other => other?,
    };
    ensure!(
        meta.is_dir() || meta.is_symlink() && root.is_dir(),
        "工作区目录不存在或无法访问"
    );
    if root.join(BACKUP_MANIFEST).try_exists()? {
        ensure!(
            !root.join(".mcb").try_exists()?,
            "工作区和备份混在同一个目录，请分别保留"
        );
        return Ok(Kind::Backup);
    }
    if is_workspace(root)? {
        ensure!(
            !root.join(".mcb-init").try_exists()?,
            "上次建库中断。请保留原目录，选择另一空目录或从备份恢复。"
        );
        return Ok(
            if requires_upgrade(root).context("无法核对工作区格式，请保留原目录并检查清单")?
            {
                Kind::Upgrade
            } else {
                Kind::Current
            },
        );
    }
    Ok(
        if fs::read_dir(root)?.next().transpose()?.is_none() && meta.is_dir() {
            Kind::Empty
        } else {
            Kind::Other
        },
    )
}

#[derive(Clone)]
struct Target {
    root: PathBuf,
    kind: Kind,
    preserved: Option<PathBuf>,
}

impl Target {
    fn discover(paths: &WorkspacePaths, path: Option<&Path>) -> Result<Self> {
        let root = location::resolve(paths, path)?;
        let kind = classify(&root)?;
        if path.is_none() && kind == Kind::Other && root == paths.vault_root() {
            let other = location::alternate(paths);
            return Ok(Self {
                kind: classify(&other)?,
                root: other,
                preserved: Some(root),
            });
        }
        Ok(Self {
            root,
            kind,
            preserved: None,
        })
    }

    fn destination(&self, paths: &WorkspacePaths) -> PathBuf {
        match self.kind {
            Kind::Upgrade => paths.data_dir().join("upgraded-workspace"),
            Kind::Backup => paths.data_dir().join("restored-workspace"),
            _ => self.root.clone(),
        }
    }

    fn prepare(&self, paths: &WorkspacePaths) -> Result<Self> {
        ensure!(classify(&self.root)? == self.kind, "目录已变化，请重新选择");
        if self.kind == Kind::Current {
            return Ok(self.clone());
        }
        ensure!(
            std::env::var_os("MCB_SESSION").is_none(),
            "请由设备所有者创建或恢复工作区"
        );
        let mut cli = Command::new(installed("mcb")?);
        let root = self.destination(paths);
        match self.kind {
            Kind::Empty => {
                cli.arg("--vault")
                    .arg(&root)
                    .args(["workspace", "init", "我的工作"]);
            }
            Kind::Upgrade | Kind::Backup => {
                paths.prepare_state()?;
                ensure!(
                    !root.try_exists()?,
                    "目标已存在，已保留两份数据。请点「选择目录」检查已有副本，或用命令行指定另一个新目录。"
                );
                cli.arg(if self.kind == Kind::Backup {
                    "restore"
                } else {
                    "upgrade"
                })
                .arg(&self.root)
                .arg(&root);
            }
            _ => bail!("请先选择一个可用的目录"),
        }
        let result = cli
            .output()
            .context("无法运行同目录的 mcb，请检查安装是否完整")?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr).trim()
        );
        ensure!(classify(&root)? == Kind::Current, "新工作区尚未就绪");
        Ok(Self {
            root,
            kind: Kind::Current,
            preserved: None,
        })
    }
}

fn setup_error(error: &anyhow::Error) -> String {
    if matches!(
        error.downcast_ref::<ProtocolError>(),
        Some(ProtocolError::MissingDaemonCredential)
    ) {
        return "已连接到后台服务，但缺少工作区凭据。请用 mcb doctor 核对安装来源。AUR 的服务应指向 /usr/bin/mcbtodo-daemon。".into();
    }
    let detail = format!("{error:#}");
    if detail.contains("upgrade needs the original SQLite database and its WAL") {
        return "缺少旧库的数据库或配套 WAL。请保留现场，从同一次备份找回整份原库后重试。".into();
    }
    if detail.contains("serving a different root")
        || detail.contains("holds the daemon state lock")
        || detail.contains("state directory lock is held")
        || detail.contains("another workspace owner")
        || detail.contains("stop the source daemon")
    {
        return "请先退出使用原库的客户端。用 mcb doctor 确认服务来源。若由用户服务管理，请运行 systemctl --user stop mcbtodo-daemon.service 后重试。".into();
    }
    detail
}

pub fn run_setup(paths: WorkspacePaths, requested: Option<PathBuf>, choose: bool) -> Result<()> {
    launch(
        |cx| {
            desk::bind_keys(cx);
            cx.bind_keys([
                KeyBinding::new("enter", Continue, Some("WorkspaceSetup")),
                KeyBinding::new("ctrl-o", Browse, Some("WorkspaceSetup")),
                KeyBinding::new("ctrl-q", Quit, Some("WorkspaceSetup")),
            ]);
        },
        move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut setup = Setup {
                target: Target {
                    root: requested.clone().unwrap_or_else(|| paths.vault_root()),
                    kind: Kind::Unavailable,
                    preserved: None,
                },
                paths,
                focus,
                error: None,
                busy: false,
                board: None,
            };
            setup.choose(requested.as_deref());
            if setup.target.kind == Kind::Current && !choose {
                setup.open(window, cx);
            }
            setup
        },
    )
}

struct Setup {
    paths: WorkspacePaths,
    target: Target,
    focus: FocusHandle,
    error: Option<String>,
    busy: bool,
    board: Option<Entity<Workbench>>,
}

impl Setup {
    fn choose(&mut self, path: Option<&Path>) {
        match Target::discover(&self.paths, path) {
            Ok(target) => {
                self.target = target;
                self.error = None;
            }
            Err(e) => {
                self.target = Target {
                    root: path.unwrap_or(Path::new("")).to_owned(),
                    kind: Kind::Unavailable,
                    preserved: None,
                };
                self.error = Some(setup_error(&e));
            }
        }
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        if self.busy || std::env::var_os("MCB_SESSION").is_some() {
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择工作区、空目录或备份".into()),
        });
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = dialog.await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match result {
                    Ok(Ok(Some(choices))) if !choices.is_empty() => app.choose(Some(&choices[0])),
                    Ok(Ok(_)) => {}
                    _ => {
                        app.error = Some(
                            "无法打开文件选择器。可运行 mcbtodo-gui --choose --vault 目录".into(),
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.board.is_some() {
            return;
        }
        if self.target.kind == Kind::Unavailable {
            let root = self.target.root.clone();
            self.choose((!root.as_os_str().is_empty()).then_some(root.as_path()));
            cx.notify();
            return;
        }
        if self.target.kind == Kind::Other {
            self.browse(cx);
            return;
        }
        let target = self.target.clone();
        let paths = self.paths.clone();
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            // Retain the published target even if the subsequent service launch
            // fails. Retrying must never repeat an import or initialize again.
            let (ready, result) = cx
                .background_spawn(async move {
                    let ready = match target.prepare(&paths) {
                        Ok(ready) => ready,
                        Err(e) => return (target, Err(e)),
                    };
                    let result = (|| {
                        let zone = paths.workspace_timezone()?;
                        let desk = Desk::calendar(&paths, ready.root.clone(), zone, None, None)?;
                        if std::env::var_os("MCB_SESSION").is_none()
                            && (location::resolve(&paths, None).ok().as_deref()
                                != Some(&ready.root)
                                || !location::has_selection(&paths)?)
                        {
                            location::select(&paths, &ready.root, desk.view.cursor.root)?;
                        }
                        Ok(desk)
                    })();
                    (ready, result)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.busy = false;
                app.target = ready;
                match result {
                    Ok(desk) => {
                        app.board =
                            Some(cx.new(|cx| Workbench::new(desk, Opening::default(), window, cx)))
                    }
                    Err(e) => app.error = Some(setup_error(&e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(board) = &self.board {
            return board.clone().into_any_element();
        }
        let (heading, copy, action) = match self.target.kind {
            Kind::Empty => (
                "欢迎使用 mcbtodo",
                "在这台设备上创建工作区，记下第一件事。稍后也可以在会话里接入 OpenCode 或 Codex。",
                "创建本地工作区",
            ),
            Kind::Current => ("打开工作区", "在工作台继续之前的安排。", "打开工作区"),
            Kind::Upgrade => (
                "升级已有工作区",
                "核对历史后复制到新目录并切换。请先停止旧服务，保留原库及其 WAL。旧会话和授权不会生效。",
                "升级到新目录",
            ),
            Kind::Backup => (
                "从备份恢复",
                "核对备份并恢复到新目录，原备份不动。恢复后需要重新授权。",
                "恢复并打开",
            ),
            Kind::Other => (
                "目录里已有文件",
                "请选择现有工作区或空目录。此处的文件会保留。",
                "选择其他目录",
            ),
            Kind::Unavailable => (
                "暂时无法打开",
                "请检查目录或选择已有工作区，也可以选择备份恢复到新目录。",
                "重新检查",
            ),
        };
        window.set_window_title(match self.target.kind {
            Kind::Empty => "mcbtodo · 首次启动",
            Kind::Upgrade => "mcbtodo · 升级工作区",
            Kind::Backup => "mcbtodo · 恢复工作区",
            _ => "mcbtodo · 连接工作区",
        });
        let mut panel = column()
            .w_full()
            .max_w(px(520.))
            .p(px(32.))
            .rounded_xl()
            .gap_3()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .child(
                row()
                    .child(
                        div()
                            .rounded_lg()
                            .bg(rgb(SELECT))
                            .px_3()
                            .py_1()
                            .text_color(rgb(BLUE))
                            .text_size(px(26.))
                            .child("✓"),
                    )
                    .child(mono("mcbtodo").text_size(px(19.))),
            )
            .child(title(heading).mt_3().text_size(px(26.)))
            .child(div().text_color(rgb(0xbac6e1)).child(copy));
        if let Some(old) = &self.target.preserved {
            panel = panel
                .child(div().child(format!("已保留 {} 的文件，不会自动导入。", old.display())));
        }
        if !self.target.root.as_os_str().is_empty() {
            let mut names = column()
                .p_3()
                .gap_1()
                .rounded_md()
                .bg(rgb(BG))
                .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(
                    match self.target.kind {
                        Kind::Empty => "保存位置",
                        Kind::Backup => "备份与恢复位置",
                        Kind::Upgrade => "原工作区与新位置",
                        _ => "当前目录",
                    },
                ))
                .child(
                    div()
                        .text_size(px(13.))
                        .child(self.target.root.display().to_string()),
                );
            let dest = self.target.destination(&self.paths);
            if dest != self.target.root {
                names = names.child(
                    div()
                        .text_color(rgb(BLUE))
                        .child(format!("→ {}", dest.display())),
                );
            }
            panel = panel.child(names);
        }
        if let Some(error) = &self.error {
            panel = panel.child(div().text_color(rgb(0xffa49e)).child(error.clone()));
        }
        if self.busy {
            panel = panel.child(div().text_color(rgb(BLUE)).child("正在核对工作区…"));
        } else {
            let mut actions = column().gap_2().mt_2().child(
                primary(button(
                    "open",
                    if self.error.is_some() && self.target.kind == Kind::Current {
                        "重试连接"
                    } else {
                        action
                    },
                ))
                .h(px(40.))
                .on_click(cx.listener(|app, _, window, cx| app.open(window, cx))),
            );
            if self.target.kind != Kind::Other && std::env::var_os("MCB_SESSION").is_none() {
                actions = actions.child(
                    button("browse", "打开已有工作区或备份…")
                        .h(px(40.))
                        .on_click(cx.listener(|app, _, _, cx| app.browse(cx))),
                );
            }
            panel = panel.child(actions);
        }
        window_content()
            .id("setup")
            .overflow_y_scroll()
            .key_context("WorkspaceSetup")
            .track_focus(&self.focus)
            .on_action(cx.listener(|app, _: &Continue, w, cx| app.open(w, cx)))
            .on_action(cx.listener(|app, _: &Browse, _, cx| app.browse(cx)))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .child(
                column()
                    .min_h_full()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(panel),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_explains_a_missing_service_credential_without_masking_other_failures() {
        let missing = anyhow::Error::new(ProtocolError::MissingDaemonCredential).context("重试");
        assert!(setup_error(&missing).contains("/usr/bin/mcbtodo-daemon"));
        assert_eq!(
            setup_error(&anyhow::anyhow!("different root")),
            "different root"
        );
    }

    #[test]
    fn occupied_missing_and_interrupted_directories_are_not_initialization_requests() -> Result<()>
    {
        let root = std::env::temp_dir().join(format!("mcb-setup-{}", mcbtodo_domain::Id::new_v4()));
        let paths = WorkspacePaths::from_home(root.clone());
        assert_eq!(classify(&paths.vault_root())?, Kind::Empty);
        assert!(!root.exists());
        fs::create_dir_all(paths.vault_root())?;
        fs::write(paths.vault_root().join("notes.md"), "Hi")?;
        let preserved = Target::discover(&paths, None)?;
        assert_eq!(preserved.root, location::alternate(&paths));
        assert_eq!(classify(&paths.vault_root())?, Kind::Other);
        fs::create_dir(paths.vault_root().join(".mcb-init"))?;
        assert!(Target::discover(&paths, None).is_err());
        fs::rename(
            paths.vault_root().join(".mcb-init"),
            paths.vault_root().join(".mcb"),
        )?;
        assert!(classify(&paths.vault_root()).is_err());
        fs::remove_dir_all(&root)?;
        Ok(())
    }
}
