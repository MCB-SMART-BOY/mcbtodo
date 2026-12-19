//! Resolve a workspace before starting anything. Never turn a read failure
//! into permission to create an empty workspace or replace a live owner.
use crate::{
    Opening,
    components::*,
    desk::{self, Workbench},
    launch,
};
use anyhow::Result;
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, PathPromptOptions, Render, StatefulInteractiveElement as _,
    Styled as _, Window, actions, div, px, rgb,
};
use mcbtodo_client::{
    desk::workspace::{Kind, Target, setup_error},
    model::WorkspacePaths,
};
use std::path::{Path, PathBuf};

actions!(onboarding, [Continue, Browse, Quit]);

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
                .background_spawn(async move { target.connect(&paths) })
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
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .child(
                row()
                    .child(
                        div()
                            .rounded_lg()
                            .bg(rgb(colors().select))
                            .px_3()
                            .py_1()
                            .text_color(rgb(colors().blue))
                            .text_size(px(26.))
                            .child("✓"),
                    )
                    .child(mono("mcbtodo").text_size(px(19.))),
            )
            .child(title(heading).mt_3().text_size(px(26.)))
            .child(div().text_color(rgb(colors().subtle)).child(copy));
        if let Some(old) = &self.target.preserved {
            panel = panel
                .child(div().child(format!("已保留 {} 的文件，不会自动导入。", old.display())));
        }
        if !self.target.root.as_os_str().is_empty() {
            let mut names = column()
                .p_3()
                .gap_1()
                .rounded_md()
                .bg(rgb(colors().bg))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(colors().muted))
                        .child(match self.target.kind {
                            Kind::Empty => "保存位置",
                            Kind::Backup => "备份与恢复位置",
                            Kind::Upgrade => "原工作区与新位置",
                            _ => "当前目录",
                        }),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .child(self.target.root.display().to_string()),
                );
            let dest = self.target.destination(&self.paths);
            if dest != self.target.root {
                names = names.child(
                    div()
                        .text_color(rgb(colors().blue))
                        .child(format!("→ {}", dest.display())),
                );
            }
            panel = panel.child(names);
        }
        if let Some(error) = &self.error {
            panel = panel.child(div().text_color(rgb(colors().red)).child(error.clone()));
        }
        if self.busy {
            panel = panel.child(
                div()
                    .text_color(rgb(colors().blue))
                    .child("正在核对工作区…"),
            );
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
