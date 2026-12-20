//! Inspect and change one layer without copying the values it inherits.
use super::*;
use crate::appearance::layers::OptionKey;

impl Workbench {
    fn set_chat_option(
        &mut self,
        level: Level,
        key: OptionKey,
        choice: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.preference_layers
            .change(&self.shown, level, key, choice);
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn chat_settings(
        &self,
        narrow: bool,
        level: Option<Level>,
        cx: &mut Context<Self>,
    ) -> Div {
        let desk = &self.shown;
        let level = level.unwrap_or(if desk.is_owner() {
            Level::Device
        } else {
            Level::User
        });
        let mut levels = row()
            .flex_wrap()
            .gap_1()
            .p_1()
            .rounded_lg()
            .bg(rgb(colors().panel));
        for target in [
            Level::Device,
            Level::User,
            Level::Vault,
            Level::Scope,
            Level::Conversation,
        ] {
            if target == Level::Device && !desk.is_owner() {
                continue;
            }
            levels = levels.child(
                control(target.label())
                    .h(px(30.))
                    .px_2()
                    .child(target.label())
                    .when(level == target, |b| {
                        b.bg(rgb(colors().select)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(s) = &mut app.settings {
                            s.level = Some(target);
                        }
                        cx.notify()
                    })),
            );
        }
        let description = match level {
            Level::Device => "本机默认值，其他层级可逐项覆盖。".into(),
            Level::User => format!("{} · 跟随这位用户，不与同名用户共用。", desk.user_name()),
            Level::Vault => format!(
                "{} · 仅你在当前工作区的偏好。",
                desk.scopes
                    .iter()
                    .find(|s| s.id == desk.view.cursor.root)
                    .map_or("当前工作区", |s| &s.name)
            ),
            Level::Scope => format!(
                "{} · 适用于这个范围及子范围。",
                scope_caption(desk, desk.scope)
            ),
            Level::Conversation => desk
                .conversations()
                .into_iter()
                .find(|c| c.id == desk.conversation_id())
                .filter(|c| c.count > 0)
                .map_or_else(
                    || "新对话 · 留下记录后可重新打开。".into(),
                    |c| format!("{} · 仅当前会话。", c.title),
                ),
        };
        let mut page = column()
            .gap_3()
            .child(levels)
            .child(caption(description).line_height(px(21.)));
        if let Some(error) = &self.preference_layers.error {
            page = page.child(
                row()
                    .child(caption(error).text_color(rgb(colors().red)).flex_1())
                    .child(button("refresh-override", "重新载入").on_click(cx.listener(
                        |app, _, _, cx| {
                            app.preference_layers.reload();
                            cx.notify()
                        },
                    ))),
            );
        }
        let (mut options, sources) = self.preference_layers.resolve(level);
        let (_, effective) = self.preference_layers.resolve(Level::Conversation);
        for (index, (key, label, desc)) in [
            (
                OptionKey::Send,
                "发送消息",
                if options.ctrl_enter {
                    "Enter 换行"
                } else {
                    "Shift Enter 换行"
                },
            ),
            (
                OptionKey::Tools,
                "展开工具调用",
                "查看命令和结果，仍可逐条收起。",
            ),
            (
                OptionKey::Context,
                "打开上下文侧栏",
                "宽窗口中显示工作、共享计划和连接。",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let value = *key.field(&mut options);
            let overridden = self.preference_layers.overrides(level, key);
            let source = sources[index];
            let mut hint = if level == Level::Device {
                desc.to_owned()
            } else if overridden {
                format!("{desc}  ·  已单独设置")
            } else {
                format!("{desc}  ·  继承自{source}")
            };
            if effective[index] != source {
                hint.push_str(&format!("  ·  当前对话使用{}设置", effective[index]));
            }
            let mut actions = row().gap_2().flex_none();
            if overridden {
                actions = actions.child(
                    control(("inherit", index))
                        .px_1()
                        .child("恢复继承")
                        .text_color(rgb(colors().blue))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.set_chat_option(level, key, None, cx)
                        })),
                );
            }
            if key == OptionKey::Send {
                let mut keys = row().gap_1().p_1().bg(rgb(colors().panel)).rounded_lg();
                for (ctrl, name) in [(false, "Enter"), (true, "Ctrl Enter")] {
                    keys = keys.child(
                        control(name)
                            .px_3()
                            .child(name)
                            .when(value == ctrl, |b| {
                                b.bg(rgb(colors().select)).text_color(rgb(colors().text))
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.set_chat_option(level, key, Some(ctrl), cx)
                            })),
                    );
                }
                actions = actions.child(keys);
            } else {
                actions = actions.child(
                    Switch::new(label)
                        .accessibility_label(label)
                        .checked(value)
                        .on_change(cx.listener(move |app, v: &bool, _, cx| {
                            app.set_chat_option(level, key, Some(*v), cx)
                        })),
                );
            }
            page = page.child(rule()).child(
                row()
                    .py_2()
                    .gap_3()
                    .when(narrow, |r| r.flex_col().items_start())
                    .child(
                        column()
                            .when(!narrow, |c| c.flex_1())
                            .gap_1()
                            .child(label)
                            .child(caption(hint).line_height(px(21.))),
                    )
                    .child(actions),
            );
        }
        page.child(rule()).child(
            control("chat-models")
                .justify_start()
                .gap_2()
                .child(icon(Icon::Model, colors().blue))
                .child("模型与连接")
                .child(div().flex_1())
                .child(icon(Icon::Right, colors().muted))
                .on_click(cx.listener(|app, _, w, cx| app.select_settings(Tab::Models, w, cx))),
        )
    }
}
