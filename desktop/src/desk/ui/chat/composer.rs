//! The recipient and any attached work are visible before sending.
//! A turn and a tool request are separate decisions.
use super::*;
use gpui_kit::{
    Anchor,
    component::{
        button::{Button, ButtonVariants as _},
        menu::{DropdownMenu as _, PopupMenuItem},
    },
};

pub(in crate::desk::ui) const NATIVE: [&str; 2] = ["opencode", "codex"];
const RECIPIENTS: [&str; 3] = ["local", NATIVE[0], NATIVE[1]];

pub(in crate::desk::ui) fn agent_label(id: &str) -> &str {
    match id {
        "local" => "本机记录",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        _ => id,
    }
}

pub(super) fn prompt_text(line: &str) -> &str {
    let Some(tail) = line.trim_start().strip_prefix("/ask") else {
        return line;
    };
    if !tail.starts_with(char::is_whitespace) {
        return line;
    }
    let prompt = tail.trim_start();
    if Desk::shares_focus(line) {
        prompt
            .strip_prefix("--focus")
            .unwrap_or(prompt)
            .trim_start()
    } else {
        prompt
    }
}

// A draft only captures focused edits. In particular /done, /add and
// /quick commands do not change their meaning when drafting is enabled.
fn draft_edit(line: &str) -> bool {
    matches!(
        line.split_whitespace().next(),
        Some("/edit" | "/time" | "/due" | "/clear" | "/unschedule")
    )
}

// Never allow pasting a bare piece of text to turn into a disclosure flag.
fn routed(line: &str, local: bool, attached: bool) -> Result<ComposerInput, String> {
    let text = line.trim();
    if local || text.starts_with('/') || text.is_empty() {
        return Ok(ComposerInput::Text(line.into()));
    }
    if !attached && text.split_whitespace().next() == Some("--focus") {
        return Err("开头的 --focus 会附带工作。请点「附上工作」，或换一种问法。".into());
    }
    Ok(ComposerInput::Question {
        entered: line.into(),
        focus: attached,
    })
}

// Recovery only creates an editable draft. Never reattach work, transform
// literal text into a command, or record a question as an ordinary note.
fn restored(input: &str, local: bool) -> String {
    let text = prompt_text(input);
    if text.split_whitespace().next() == Some("--focus") {
        format!("/ask 问题是「{text}」")
    } else if local || text.starts_with('/') {
        format!("/ask {text}")
    } else {
        text.to_owned()
    }
}

fn stop_button(cx: &mut Context<Workbench>) -> Stateful<Div> {
    outline("stop-agent")
        .h(px(35.))
        .px_3()
        .text_color(rgb(colors().red))
        .child(div().size(px(10.)).rounded_sm().bg(rgb(colors().red)))
        .child("停止")
        .on_click(cx.listener(|app, _, _, cx| app.stop_reply(cx)))
}

impl Workbench {
    /// Work examples include an editable attachment preview, never a submission.
    pub(super) fn examples(&self, cx: &mut Context<Self>) -> Div {
        let access = self.shown.agent_access();
        let work = access.focus && self.selected().is_some();
        let draft = access.draft;
        let choices = if work {
            [
                (
                    "拆解工作",
                    "请把这项工作拆成几个可执行的小步骤。",
                    Icon::List,
                ),
                if draft {
                    (
                        "安排明天",
                        "请把这项工作安排在明天上午 10 点到 11 点，先起草计划。",
                        Icon::Calendar,
                    )
                } else {
                    (
                        "估算用时",
                        "完成这项工作大约需要多久？请说明估计依据。",
                        Icon::Clock,
                    )
                },
            ]
        } else {
            [
                (
                    "安排一天",
                    "请先问我今天要完成什么、有哪些固定安排，再帮我安排一天。",
                    Icon::Calendar,
                ),
                (
                    "梳理思路",
                    "我想梳理一件事，请先问我一个问题，帮我明确目标。",
                    Icon::Chat,
                ),
            ]
        };
        let mut group = row().justify_center().flex_wrap();
        for (label, prompt, glyph) in choices {
            let example = control(label)
                .h(px(36.))
                .child(icon(glyph, colors().blue))
                .child(label);
            group = group.child(example.on_click(cx.listener(move |app, _, w, cx| {
                if app.input.read(cx).value().is_empty() && !app.sending {
                    if work && app.selected().is_some() {
                        app.attach();
                    }
                    app.complete(prompt, w, cx);
                }
            })));
        }
        group
    }

    fn attach(&mut self) {
        if !self.shown.agent_access().focus {
            return;
        }
        self.draft = Some(DraftContext::new(&self.shown));
        self.chat_share = Some((self.shown.conversation_id(), DraftContext::new(&self.shown)));
    }

    pub(super) fn attachment_is_stale(&self) -> bool {
        self.chat_share.as_ref().is_some_and(|(chat, context)| {
            *chat != self.shown.conversation_id()
                || context != &DraftContext::new(&self.shown)
                || self.selected().is_none()
        })
    }

    pub(in crate::desk) fn chat_submission(&self, line: &str) -> Result<ComposerInput, String> {
        let local = self.shown.agent_name() == "local";
        if local && line.split_whitespace().next() == Some("/ask") {
            return Err("请点输入框下方的「本机记录」，选择接收提问的 Agent。".into());
        }
        if !local && !line.trim_start().starts_with('/') && self.attachment_is_stale() {
            return Err("工作或日期已变化。请取消附件并重新选择，核对后再发送。".into());
        }
        let routed = routed(line, local, self.chat_share.is_some())?;
        if routed.asks() {
            if let Some(reason) = self.shown.agent_access().blocked(routed.shares_focus()) {
                return Err(reason.into());
            }
            self.shown
                .validate_active_service()
                .map_err(|e| e.to_string())?;
        }
        Ok(routed)
    }

    fn pick_recipient(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if self.shown.agent_name() != name {
            self.submit(
                Source::Button(DeskAction::Agent(AgentSelection::Select(name.into()))),
                w,
                cx,
            );
        }
        self.input.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }

    fn choose_recipient(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if name == "local" {
            self.pick_recipient(name, w, cx);
        } else if self.shown.agent_name() != name
            && self.shown.native_program(name).is_ok()
            && !self.shown.uses_existing(name)
            && let Some((url, id)) = self.shown.local_model(name)
        {
            self.submit(
                Source::Button(DeskAction::Agent(AgentSelection::Model {
                    agent: name.into(),
                    endpoint: url.to_owned(),
                    model: id.to_owned(),
                })),
                w,
                cx,
            );
            self.input.update(cx, |s, cx| s.focus(w, cx));
        } else {
            self.configure_model(name, w, cx);
        }
    }

    fn recipient_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.shown.agent_name();
        let label = agent_label(current).to_owned();
        let owner = cx.weak_entity();
        let conversation = self.shown.conversation_id();
        Button::new("recipient")
            .ghost()
            .accessibility_label(format!("选择接收方，当前为{label}"))
            .tooltip(format!("{label} · 选择本机记录、OpenCode 或 Codex"))
            .child(div().max_w(px(116.)).truncate().child(label))
            .child(icon(Icon::Down, colors().muted))
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(view) = owner.upgrade() else {
                    return menu;
                };
                let app = view.read(cx);
                let selected = app.shown.agent_name();
                for name in RECIPIENTS {
                    let target = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(agent_label(name))
                            .checked(name == selected)
                            .on_click(move |_, w, cx| {
                                let _ = target.update(cx, |app, cx| {
                                    if app.page == Page::Chat
                                        && !app.sending
                                        && app.shown.conversation_id() == conversation
                                    {
                                        app.choose_recipient(name, w, cx)
                                    }
                                });
                            }),
                    );
                }
                let target = owner.clone();
                menu.separator()
                    .item(
                        PopupMenuItem::new("连接设置与其他程序…").on_click(move |_, w, cx| {
                            let _ = target.update(cx, |app, cx| {
                                if app.page == Page::Chat
                                    && app.shown.conversation_id() == conversation
                                {
                                    app.open_agent_settings(w, cx)
                                }
                            });
                        }),
                    )
            })
            .anchor(Anchor::BottomLeft)
            .into_any_element()
    }

    fn disclosure(&self, line: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let agent = desk.agent_name();
        let slash = line.trim_start().starts_with('/');
        let mut bar = row().flex_1().min_w_0().gap_2();
        if line.is_empty()
            && !self.sending
            && self.chat_share.is_none()
            && (!compact || agent == "local")
        {
            bar = bar.child(
                control("chat-commands")
                    .px_1()
                    .child(icon(Icon::Command, colors().muted))
                    .child("命令")
                    .on_click(cx.listener(|app, _, w, cx| {
                        if app.input.read(cx).value().is_empty() {
                            app.complete("/", w, cx);
                        }
                    })),
            );
        }
        if slash {
            let (label, ink) = if agent == "local" && line.split_whitespace().next() == Some("/ask")
            {
                ("请先选择 Agent".into(), colors().sky)
            } else if Desk::shares_focus(line) {
                (
                    format!("附上工作与日期 · {}", agent_label(agent)),
                    colors().amber,
                )
            } else if line.split_whitespace().next() == Some("/ask") {
                (format!("仅发问题给 {}", agent_label(agent)), colors().sky)
            } else if desk.drafting() && draft_edit(line) {
                (
                    format!(
                        "共享计划 · {}",
                        desk.focus_title().unwrap_or("请先选择工作")
                    ),
                    colors().sky,
                )
            } else if desk.drafting()
                && matches!(
                    line.split_whitespace().next(),
                    Some("/add" | "/done" | "/quick")
                )
            {
                ("直接执行，不加入计划".into(), colors().amber)
            } else {
                ("本地命令".into(), colors().muted)
            };
            return bar.child(caption(label).text_color(rgb(ink)).truncate());
        }
        if agent == "local" {
            if !compact && let Some((name, model, _)) = desk.last_model() {
                bar = bar.child(
                    caption(format!("上次使用 {} · {model}", agent_label(name)))
                        .min_w_0()
                        .truncate(),
                );
            }
            return bar;
        }
        let sharing = self.chat_share.is_some();
        if self.selected().is_some() && desk.agent_access().focus || sharing {
            let mut attach = control("share-work")
                .h(px(32.))
                .px_1()
                .flex_shrink(1.)
                .min_w_0()
                .on_click(cx.listener(|app, _, w, cx| {
                    if app.chat_share.take().is_none() && app.selected().is_some() {
                        app.attach();
                    }
                    app.input.update(cx, |s, cx| s.focus(w, cx));
                    cx.notify();
                }));
            if sharing {
                let stale = self.attachment_is_stale();
                let title = if stale {
                    "工作已变化，请移除"
                } else {
                    "移除工作附件"
                };
                attach = attach
                    .bg(rgb(colors().select))
                    .text_color(rgb(if stale { colors().amber } else { colors().sky }))
                    .child(div().truncate().flex_shrink(1.).child(title))
                    .child(icon(Icon::Close, colors().sky));
            } else {
                attach = attach
                    .child(icon(Icon::Plus, colors().sky))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("附上当前工作和日期")
                            .build(w, cx)
                    });
                if !compact {
                    attach = attach.child("附上工作");
                }
            }
            bar = bar.child(attach);
        }
        if !sharing && !compact && self.selected().is_none() {
            bar = bar.child(caption("仅发送问题").truncate());
        }
        bar
    }

    fn progress(&self, short: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = column()
            .flex_none()
            .rounded_lg()
            .bg(rgb(colors().panel))
            .border_1()
            .border_color(rgb(colors().border))
            .px_3()
            .py_2()
            .gap_2();
        if self.live.as_ref().is_some_and(|reply| reply.stopping) {
            return panel.child(
                row()
                    .child(icon(Icon::Clock, colors().amber))
                    .child("正在停止，保留已有回复…"),
            );
        }
        let Some(request) = self.shown.agent_approval() else {
            return panel.child(
                row()
                    .child(icon(Icon::Clock, colors().sky))
                    .child(div().flex_1().truncate().child(format!(
                        "{} 正在处理…",
                        agent_label(self.shown.agent_name())
                    )))
                    .child(stop_button(cx)),
            );
        };
        let id = request.id;
        let mut actions = row()
            .flex_wrap()
            .child(stop_button(cx))
            .child(div().flex_1());
        for (allow, label) in [(false, "拒绝"), (true, "仅允许这次")] {
            let mut choice = outline(label)
                .px_3()
                .h(px(35.))
                .child(label)
                .on_click(
                    cx.listener(move |app, event: &gpui_kit::ClickEvent, _, cx| {
                        if event.click_count() > 1 {
                            return;
                        }
                        if !app.shown.answer_agent(id, allow) {
                            app.error = Some("这项工具请求已结束，请核对当前状态。".into());
                        }
                        cx.notify();
                    }),
                );
            if allow {
                choice = choice
                    .bg(rgb(colors().select))
                    .text_color(rgb(colors().sky))
                    .font_weight(FontWeight::SEMIBOLD);
            }
            actions = actions.child(choice);
        }
        panel = panel
            .border_color(rgb(colors().amber))
            .child(
                row().child(icon(Icon::Lock, colors().amber)).child(
                    title(format!(
                        "{} 请求使用工具",
                        agent_label(self.shown.agent_name())
                    ))
                    .text_size(px(16.)),
                ),
            )
            .child(
                column()
                    .id(format!("permission-{id}"))
                    .overflow_scroll()
                    .max_h(px(if short { 78. } else { 160. }))
                    .bg(rgb(colors().bg))
                    .rounded_md()
                    .p_3()
                    .gap_1()
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(request.name),
                    )
                    .child(
                        div()
                            .flex_none()
                            .line_height(px(22.))
                            .font_family("monospace")
                            .child(request.detail),
                    ),
            )
            .child(
                caption("允许后会立即运行一次，可能联网。更改工作仍需审阅计划。")
                    .line_height(px(20.)),
            )
            .child(actions);
        panel
    }

    pub(super) fn composer(&self, compact: bool, short: bool, cx: &mut Context<Self>) -> Div {
        if self.live.is_some() {
            return self.progress(short, cx);
        }
        let desk = &self.shown;
        let line = self.input.read(cx).value();
        let agent = desk.agent_name();
        let local = agent == "local";
        let slash = line.trim_start().starts_with('/');
        let ask = line.split_whitespace().next() == Some("/ask");
        let blocked = if !local && (ask || !slash) {
            desk.agent_access().blocked(if ask {
                Desk::shares_focus(&line)
            } else {
                self.chat_share.is_some()
            })
        } else {
            None
        };
        let ctrl_enter = self.chat_options.ctrl_enter;
        let enabled = !self.sending
            && blocked.is_none()
            && self.offline.is_none()
            && !line.trim().is_empty()
            && !(ask && local)
            && (slash || local || !self.attachment_is_stale());
        let label = if self.sending {
            "处理中"
        } else if ask || (!slash && !local) {
            "发送"
        } else if desk.drafting() && draft_edit(&line) {
            "起草"
        } else if slash {
            "执行"
        } else {
            "记录"
        };
        let send = if label == "发送" {
            button("send", label)
                .min_w(px(60.))
                .px_2()
                .gap_1()
                .child(icon(
                    Icon::Send,
                    if enabled { colors().bg } else { colors().muted },
                ))
        } else {
            button("send", label).min_w(px(58.))
        }
        .h(px(34.))
        .tooltip(move |w, cx| {
            let label = if let Some(reason) = blocked {
                reason
            } else if ctrl_enter {
                "Ctrl Enter 提交，Enter 换行"
            } else {
                "Enter 提交，Shift Enter 换行"
            };
            gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx)
        });
        let send = if enabled {
            primary(send)
                .cursor_pointer()
                .on_click(cx.listener(|app, _, w, cx| {
                    let text = app.input.read(cx).value().to_string();
                    app.submit_chat(text, w, cx)
                }))
        } else {
            send.bg(rgb(colors().card)).text_color(rgb(colors().muted))
        };
        let mut area = column().flex_none().gap_2();
        if !self.sending
            && let Some(input) = desk.retry_prompt()
        {
            let mut recovery = row()
                .flex_none()
                .child(icon(Icon::Undo, colors().amber))
                .child(caption("上次提问未完成").flex_1().truncate());
            if line.is_empty() {
                recovery = recovery.child(outline("restore-prompt").child("恢复提问").on_click(
                    cx.listener(move |app, _, w, cx| {
                        if app.input.read(cx).value().is_empty() {
                            app.chat_share = None;
                            let draft = restored(&input, app.shown.agent_name() == "local");
                            app.complete(&draft, w, cx);
                        }
                    }),
                ));
            } else {
                recovery = recovery.child(caption("核对后可再次发送").truncate());
            }
            area = area.child(recovery);
        }
        let mut input = column()
            .flex_none()
            .capture_action(cx.listener(
                |app, _: &gpui_kit::component::input::MovePageUp, _, cx| {
                    if !app.input.read(cx).value().contains('\n') {
                        app.scroll_history(1., cx)
                    }
                },
            ))
            .capture_action(cx.listener(
                |app, _: &gpui_kit::component::input::MovePageDown, _, cx| {
                    if !app.input.read(cx).value().contains('\n') {
                        app.scroll_history(-1., cx)
                    }
                },
            ))
            .capture_action(cx.listener(|app, _: &IndentInline, w, cx| {
                let line = app.input.read(cx).value();
                if !app.sending
                    && let Some((command, _)) = completions(&line).next()
                {
                    cx.stop_propagation();
                    app.complete(command, w, cx);
                }
            }))
            .bg(rgb(colors().panel))
            .border_1()
            .border_color(rgb(colors().border))
            .rounded_xl()
            .px_3()
            .py_3()
            .gap_2();
        input = input.child(
            div().min_w_0().child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .aria_label("会话输入")
                    .w_full()
                    .min_h(px(if short { 30. } else { 40. }))
                    .text_size(px(16.))
                    .bg(rgb(colors().panel)),
            ),
        );
        if (!slash && !local && self.chat_share.is_some() && !self.attachment_is_stale()
            || Desk::shares_focus(&line) && !local)
            && let Some(work) = self.selected()
        {
            let due = work
                .item
                .due
                .map_or_else(|| "无截止日".into(), |d| format!("{d} 截止"));
            let block = work.item.block.map_or_else(
                || "未排期".into(),
                |b| {
                    format!(
                        "{} {}",
                        b.start.with_timezone(&desk.zone).format("%m/%d"),
                        agenda::time_label(desk, b)
                    )
                },
            );
            let ready = if work.ready { "可开始" } else { "未就绪" };
            let description = &work.item.title;
            input = input.child(
                div()
                    .id("attachment-preview")
                    .max_h(px(if short { 64. } else { 90. }))
                    .overflow_y_scroll()
                    .rounded_md()
                    .bg(rgb(colors().panel))
                    .px_3()
                    .py_2()
                    .flex_none()
                    .child(
                        caption(format!(
                            "{description} · {ready} · {due} · {block}\n工作日 {} · {}",
                            desk.view.date, desk.zone
                        ))
                        .line_height(px(20.))
                        .text_color(rgb(colors().text)),
                    ),
            );
        }
        if let Some(reason) = blocked {
            input = input.child(caption(reason).text_color(rgb(colors().amber)));
        } else if !local
            && (!slash || ask)
            && desk.active_model().is_some_and(|(_, personal)| personal)
        {
            input = input.child(
                caption("使用已有配置，发送问题和附件可能联网、计费。")
                    .text_color(rgb(colors().amber)),
            );
        }
        area.child(
            input.child(
                row()
                    .flex_none()
                    .min_w_0()
                    .gap_1()
                    .child(self.recipient_menu(cx))
                    .child(self.model_button(compact, cx))
                    .child(self.disclosure(&line, compact, cx))
                    .child(send),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draft_labels_only_describe_edits_that_join_the_plan() {
        for line in [
            "/time 10:00 11:00",
            "/edit 标题",
            "/due 2026-12-24",
            "/clear",
            "/unschedule",
        ] {
            assert!(draft_edit(line));
        }
        for line in [
            "/ask /edit 标题",
            "/add 工作",
            "/quick time 10:00 11:00",
            "/done",
            "/edit-more",
        ] {
            assert!(!draft_edit(line));
        }
    }

    #[test]
    fn switching_between_notes_and_agents_never_changes_slash_commands() {
        let text = "明天准备什么？";
        assert_eq!(
            routed(text, true, false).unwrap(),
            ComposerInput::Text(text.into())
        );
        assert_eq!(
            routed(text, false, false).unwrap().question(),
            Some(DeskAction::Ask {
                prompt: "明天准备什么？".into(),
                focus: false
            })
        );
        assert_eq!(
            routed(text, false, true).unwrap().question(),
            Some(DeskAction::Ask {
                prompt: "明天准备什么？".into(),
                focus: true
            })
        );
        for cmd in ["/done", " /review", "/ask test", "/ask --focus 核对"] {
            assert_eq!(
                routed(cmd, false, true).unwrap(),
                ComposerInput::Text(cmd.into())
            );
        }
        for line in ["--focus", " --focus test", "--focus\n说明", "--focus\t"] {
            assert!(routed(line, false, false).is_err());
        }
    }
    #[test]
    fn recovery_never_attaches_current_work_or_runs_a_pasted_command() {
        assert_eq!(restored("/ask --focus 建议", false), "建议");
        assert_eq!(restored("/ask --focus 建议", true), "/ask 建议");
        assert_eq!(restored("/ask --focus /done", false), "/ask /done");
        let nested = restored("/ask --focus --focus again", false);
        assert!(!Desk::shares_focus(&nested));
    }

    #[test]
    fn a_prompt_can_contain_more_than_one_flag() {
        assert_eq!(prompt_text("/ask --focus --focus again"), "--focus again");
        assert_eq!(prompt_text("/asking"), "/asking");
        assert_eq!(prompt_text("/ask hello world"), "hello world");
    }
}
