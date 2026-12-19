//! Each Scope owns several device-local conversations. The
//! shared Desk handles authorization, agent disclosure, and plan decisions.
use super::*;
use chrome::{control, outline};
use gpui_kit::{
    ClipboardItem,
    component::input::{IndentInline, Textarea},
};

use mcbtodo_client::desk::{Conversation, Tool};
mod composer;
mod model;
use composer::{agent_label, prompt_text};
pub(in crate::desk) use model::ModelSettings;

const PROMPTS: &[(&str, &str)] = &[
    ("/today", "当日安排与截止"),
    ("/next", "接下来能做什么"),
    ("/why", "查看前置条件"),
    ("/focus ", "选择工作项"),
    ("/agent ", "查看或选择输入程序"),
    ("/ask ", "只发送问题"),
    ("/ask --focus ", "附上工作和日期"),
    ("/chat-new ", "另开会话，可指定标题"),
    ("/chat-title ", "修改会话标题"),
    ("/switch ", "切换到其他会话"),
    ("/sessions", "列出当前范围的会话"),
    ("/notes", "阅读范围说明"),
    ("/whoami", "核对身份与权限"),
    ("/add ", "新建工作"),
    ("/time ", "安排时间"),
    ("/due ", "设定截止日期"),
    ("/done", "完成当前工作"),
    ("/undo", "撤销上次操作"),
    ("/redo", "重做已撤销的操作"),
    ("/new", "开始草拟共享计划"),
    ("/plan", "取回最新计划"),
    ("/review", "预览计划"),
    ("/help", "查看完整命令"),
];

fn tool_status(status: &str) -> (&'static str, u32, Icon) {
    match status {
        "completed" => ("已完成", MINT, Icon::Check),
        "running" => ("运行中", AMBER, Icon::Clock),
        "pending" => ("待审批", AMBER, Icon::Lock),
        "denied" | "rejected" => ("已拒绝", MUTED, Icon::Lock),
        "cancelled" | "canceled" => ("已停止", MUTED, Icon::Close),
        "failed" => ("失败", RED, Icon::Close),
        _ => ("未知", MUTED, Icon::Command),
    }
}

fn activity(tool: &Tool) -> Div {
    let (label, color, symbol) = tool_status(&tool.status);
    let mut entry = column()
        .flex_none()
        .gap_1()
        .bg(rgb(CARD))
        .rounded_md()
        .px_3()
        .py_2()
        .child(
            row()
                .child(icon(symbol, color))
                .child(
                    mono(tool.name.clone())
                        .min_w_0()
                        .flex_1()
                        .text_color(rgb(TEXT)),
                )
                .child(chip(label, rgb(color))),
        );
    if !tool.detail.is_empty() {
        entry = entry.child(
            caption(tool.detail.clone())
                .line_height(px(21.))
                .text_color(rgb(TEXT)),
        );
    }
    entry
}

fn reply_text<'a>(actor: Option<&str>, text: &'a str) -> &'a str {
    actor
        .and_then(|name| text.strip_prefix(name)?.strip_prefix(" · "))
        .unwrap_or(text)
}

pub(super) fn plan_source(source: &str) -> String {
    source.strip_prefix("agent:").map_or_else(
        || source.to_owned(),
        |name| format!("来自 {}", agent_label(name)),
    )
}

fn request_text(line: &str) -> &str {
    match line.trim() {
        "/today" => "查看当日安排",
        "/next" => "查看下一步",
        "/why" => "查看当前工作的前置条件",
        "/notes" => "查看范围说明",
        "/review" => "核对计划差异",
        "/new" => "开始草拟计划",
        "/whoami" => "查看我的身份与权限",
        _ => prompt_text(line),
    }
}

// Show successful local navigation as a single event. Preserve the original
// transcript for copying and never reinterpret a literal /ask as navigation.
fn navigation<'a>(command: &str, reply: &'a str) -> Option<&'a str> {
    let (action, arg) = command.trim().split_once(' ')?;
    match action {
        "/focus" => {
            let (title, id) = reply.strip_prefix("当前工作 ")?.rsplit_once(" · ")?;
            (id == arg && id.parse::<Id>().is_ok()).then_some(title)
        }
        "/agent" => {
            let (name, _) = reply.strip_prefix("已选择 ")?.split_once(" · 主体 ")?;
            (name == arg).then_some(agent_label(name))
        }
        _ => None,
    }
}

fn section(label: &'static str) -> Div {
    caption(label).font_weight(FontWeight::SEMIBOLD).flex_none()
}
fn rule() -> Div {
    div().h(px(1.)).bg(rgb(BORDER)).flex_none().my_2()
}
fn open_page(
    id: &'static str,
    label: &'static str,
    kind: Icon,
    page: Page,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    control(id)
        .child(icon(kind, MUTED))
        .child(label)
        .on_click(cx.listener(move |app, _, w, cx| app.navigate(page, w, cx)))
}

// Never complete over an argument or silently add --focus to /ask.
fn completions(text: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
    let prefix = text.trim_start();
    let eligible = prefix.starts_with('/') && !prefix.contains(char::is_whitespace);
    PROMPTS
        .iter()
        .copied()
        .filter(move |(command, _)| eligible && command.starts_with(prefix) && *command != prefix)
}

impl Workbench {
    pub(super) fn scroll_history(&self, direction: f32, cx: &mut Context<Self>) {
        if self.page == Page::Chat {
            cx.stop_propagation();
            let mut offset = self.history.offset();
            offset.y += self.history.bounds().size.height * direction * 0.85;
            self.history.set_offset(offset);
            cx.notify();
        }
    }
    pub(in crate::desk) fn new_conversation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Chat && !self.sending {
            self.dismiss_chat_controls(w, cx);
            self.conversations_open = false;
            self.submit("/chat-new".into(), Source::Button, w, cx);
            self.input.update(cx, |s, cx| s.focus(w, cx));
        }
    }

    pub(in crate::desk) fn dismiss_chat_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let configuring = self.chat_model.take().is_some();
        if configuring {
            self.error = None;
        }
        let closed = self.chat_rename.take().is_some() | configuring;
        if closed {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        }
        closed
    }

    fn rename_thread(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.chat_rename.is_none() {
            return;
        }
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 80 || text.chars().any(char::is_control) {
            self.error = Some("请输入 1 至 80 个字符的会话名称。".into());
            cx.notify();
            return;
        }
        self.dismiss_chat_controls(window, cx);
        self.submit(format!("/chat-title {text}"), Source::Button, window, cx);
    }

    fn conversation_title(&self, name: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        if let Some(entry) = &self.chat_rename {
            return row()
                .min_w_0()
                .flex_1()
                .child(
                    div().min_w_0().flex_1().child(
                        Input::new(entry)
                            .aria_label("会话名称")
                            .w_full()
                            .h(px(34.))
                            .bg(rgb(PANEL)),
                    ),
                )
                .child(control("cancel-name").child("取消").on_click(cx.listener(
                    |app, _, w, cx| {
                        app.dismiss_chat_controls(w, cx);
                    },
                )))
                .child(primary(button("save-name", "保存")).on_click(cx.listener(
                    |app, _, w, cx| {
                        if let Some(entry) = &app.chat_rename {
                            let text = entry.read(cx).value().to_string();
                            app.rename_thread(&text, w, cx);
                        }
                    },
                )));
        }
        let name = name.to_owned();
        let mut header = row().flex_1().min_w_0().child(
            title(name.clone())
                .text_size(px(16.))
                .flex_shrink(1.)
                .min_w_0(),
        );
        if !self.sending {
            let mut rename = control("chat-rename").px_1().child(icon(Icon::Edit, MUTED));
            if !compact {
                rename = rename.child(caption("改名"));
            }
            header = header.child(rename.on_click(cx.listener(move |app, _, w, cx| {
                let input = cx.new(|cx| InputState::new(w, cx).placeholder("会话名称"));
                cx.subscribe_in(&input, w, |app, entry, event: &InputEvent, w, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        let value = entry.read(cx).value().to_string();
                        app.rename_thread(&value, w, cx);
                    }
                })
                .detach();
                input.update(cx, |s, cx| {
                    s.set_value(name.clone(), w, cx);
                    s.focus(w, cx);
                    s.select_all(w, cx);
                });
                app.chat_rename = Some(input);
                cx.notify();
            })));
        }
        if !compact {
            header = header.child(
                mono(self.shown.view.date.to_string())
                    .flex_none()
                    .text_color(rgb(MUTED)),
            );
        }
        header
    }

    fn conversation_rail(
        &self,
        sessions: &[Conversation],
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let desk = &self.shown;
        let mut list = column()
            .flex_1()
            .id("chat-threads")
            .overflow_y_scroll()
            .gap_1()
            .px_3()
            .py_2();
        for (i, session) in sessions.iter().enumerate() {
            let id = session.id;
            let active = id == desk.conversation_id();
            let time = chrono::DateTime::from_timestamp(session.updated, 0)
                .map(|d| {
                    d.with_timezone(&desk.zone)
                        .format("%m/%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mut meta = row()
                .child(caption(format!("{} 条", session.count)))
                .child(div().flex_1());
            if self.drafts.0.contains_key(&(desk.scope, id)) {
                meta = meta.child(caption("草稿").text_color(rgb(AMBER)));
            } else if !time.is_empty() && session.updated > 0 {
                meta = meta.child(mono(time).text_color(rgb(MUTED)));
            }
            let line = column()
                .id(("thread", i))
                .cursor_pointer()
                .flex_none()
                .gap_1()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(if active { SELECT } else { PANEL }))
                .hover(move |v| v.bg(rgb(if active { SELECT } else { HOVER })))
                .child(
                    row()
                        .child(icon(Icon::Chat, if active { SKY } else { MUTED }))
                        .child(div().flex_1().truncate().child(session.title.clone())),
                )
                .child(meta)
                .on_click(cx.listener(move |app, _, w, cx| {
                    if active {
                        app.activate(Page::Chat, w, cx);
                    } else {
                        app.dismiss_chat_controls(w, cx);
                        app.conversations_open = false;
                        app.submit(format!("/switch {id}"), Source::Button, w, cx);
                        app.input.update(cx, |s, cx| s.focus(w, cx));
                    }
                }));
            list = list.child(line);
        }
        let mut heading = row()
            .h(px(56.))
            .flex_none()
            .px_3()
            .child(
                control("chat-scope")
                    .flex_shrink(1.)
                    .px_0()
                    .justify_start()
                    .min_w_0()
                    .child(icon(Icon::Scope, BLUE))
                    .child(title(scope_caption(desk, desk.scope)).text_size(px(15.)))
                    .child(icon(Icon::Right, MUTED))
                    .on_click(cx.listener(|app, _, w, cx| app.navigate(Page::Scopes, w, cx))),
            )
            .child(div().flex_1());
        if narrow {
            heading = heading.child(
                control("chat-close")
                    .child(icon(Icon::Close, SKY))
                    .child("返回")
                    .on_click(cx.listener(|app, _, w, cx| app.activate(Page::Chat, w, cx))),
            );
        }
        let mut rail = column()
            .flex_none()
            .border_r_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .child(heading)
            .child(
                column()
                    .px_3()
                    .gap_4()
                    .flex_none()
                    .child(
                        outline("chat-new")
                            .h(px(39.))
                            .justify_start()
                            .px_3()
                            .child(icon(Icon::Plus, BLUE))
                            .child("新建会话")
                            .child(div().flex_1())
                            .child(mono("Ctrl N").text_color(rgb(MUTED)))
                            .on_click(cx.listener(|app, _, w, cx| app.new_conversation(w, cx))),
                    )
                    .child(
                        row()
                            .px_2()
                            .child(section("最近会话"))
                            .child(mono(sessions.len().to_string()).text_color(rgb(MUTED))),
                    ),
            )
            .child(list)
            .child(
                column()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .p_3()
                    .flex_none()
                    .child(
                        control("chat-identity")
                            .justify_start()
                            .h(px(42.))
                            .child(icon(Icon::Lock, MUTED))
                            .child(div().flex_1().truncate().child(desk.user_name().to_owned()))
                            .child(caption(if desk.can_write_work() {
                                "可编辑工作"
                            } else {
                                "工作只读"
                            }))
                            .child(icon(Icon::Right, MUTED))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.dismiss_chat_controls(w, cx);
                                app.conversations_open = false;
                                app.submit("/whoami".into(), Source::Button, w, cx)
                            })),
                    ),
            );
        rail = if narrow {
            rail.w_full().flex_1()
        } else {
            rail.w(px(254.))
        };
        rail
    }

    fn chat_work(&self, r: &Row, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let work = r.item.id;
        let mut name = div().flex_1().min_w_0().child(r.item.title.clone());
        name = if compact {
            name.truncate()
        } else {
            name.text_size(px(19.)).font_weight(FontWeight::SEMIBOLD)
        };
        let link = row()
            .id("chat-work")
            .flex_none()
            .min_w_0()
            .rounded_md()
            .child(name);
        if self.sending || self.shown.confirm || self.offline.is_some() || self.form.is_some() {
            return link;
        }
        link.cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .child(icon(Icon::Right, MUTED))
            .on_click(cx.listener(move |app, _, w, cx| app.inspect_visible_work(work, w, cx)))
    }

    fn chat_context(&self, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let mut rail = column()
            .gap_2()
            .flex_1()
            .id("chat-context")
            .overflow_y_scroll()
            .p_5()
            .child(
                row()
                    .flex_none()
                    .child(section("当前工作"))
                    .child(div().flex_1())
                    .child(icon(Icon::Scope, MUTED)),
            );
        if let Some(r) = self.selected() {
            let (status, ink) = inspect::status(r);
            let item = &r.item;
            rail = rail.child(self.chat_work(r, false, cx)).child(
                row()
                    .flex_none()
                    .child(chip(status, rgb(ink)))
                    .child(caption(format!(
                        "前置 {}   ·   后续 {}",
                        r.requires.len(),
                        r.dependents.len()
                    ))),
            );
            if let Some(block) = item.block {
                rail = rail.child(
                    row()
                        .flex_none()
                        .child(icon(Icon::Clock, MUTED))
                        .child(mono(format!(
                            "{}    {}",
                            block.start.with_timezone(&desk.zone).format("%m/%d"),
                            agenda::time_label(desk, block)
                        ))),
                );
            } else {
                rail = rail.child(caption("未安排时段"));
            }
            if let Some(day) = item.due {
                rail = rail.child(caption(format!("{day} 截止")).text_color(rgb(AMBER)));
            }
            rail = rail.child(
                row()
                    .flex_none()
                    .child(
                        control("chat-why")
                            .child("查看前置")
                            .text_color(rgb(SKY))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.submit("/why".into(), Source::Button, w, cx)
                            })),
                    )
                    .child(
                        control("chat-graph")
                            .child(icon(Icon::Graph, SKY))
                            .child("关系图")
                            .on_click(
                                cx.listener(|app, _, w, cx| app.set_mode(Mode::Graph, w, cx)),
                            ),
                    ),
            );
        } else {
            rail = rail.child(caption("尚未选择工作")).child(
                control("chat-select")
                    .child("打开工作项")
                    .on_click(cx.listener(|app, _, w, cx| app.set_mode(Mode::Items, w, cx))),
            );
        }
        rail = rail.child(rule()).child(section("当前选中的计划"));
        if let Some(p) = &desk.plan {
            let n = p.rows.iter().filter(|r| r.selected).count();
            let (symbol, tint) = match p.status {
                PlanStatus::Draft => (Icon::Edit, SKY),
                PlanStatus::Applied => (Icon::Check, MINT),
                PlanStatus::Undone => (Icon::Undo, MUTED),
            };
            rail = rail
                .child(
                    row()
                        .flex_none()
                        .child(chip(
                            match (p.status, desk.pending_redo()) {
                                (PlanStatus::Draft, Some(true)) => "待重做",
                                (PlanStatus::Draft, Some(false)) => "待撤销",
                                _ => plan_status(p.status, desk.confirm),
                            },
                            rgb(if desk.confirm { AMBER } else { tint }),
                        ))
                        .child(caption(format!("涉及 {n} / {} 项", p.rows.len()))),
                )
                .child(caption(plan_source(&p.source)).truncate());
            for r in p.rows.iter().filter(|r| r.selected).take(3) {
                rail = rail.child(row().flex_none().child(icon(symbol, tint)).child(
                    div().flex_1().truncate().child(match &r.edit {
                        Edit::Due {
                            date: Some(day), ..
                        } => format!("{day} · {}", r.title),
                        _ => r.title.clone(),
                    }),
                ));
            }
            if !p.conflicts.is_empty() {
                rail = rail.child(
                    caption(format!("{} 处时段重叠", p.conflicts.len())).text_color(rgb(AMBER)),
                );
            }
            rail = rail.child(
                open_page("chat-current-plan", "查看计划", Icon::Plan, Page::Plan, cx)
                    .justify_start()
                    .px_0()
                    .text_color(rgb(SKY)),
            );
        } else {
            rail = rail.child(caption(if desk.drafting() {
                "正在草拟，下一次编辑会生成新计划。"
            } else if desk.can_draft() {
                "可以先起草，再逐项审阅与采纳。"
            } else {
                "还没有选定计划。"
            }));
        }
        if desk.plan.is_none() && desk.can_draft() && !desk.drafting() {
            rail = rail.child(
                outline("start-plan")
                    .child(icon(Icon::Plus, SKY))
                    .child("开始草拟")
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.submit("/new".into(), Source::Button, w, cx)
                    })),
            );
        }
        rail = rail.child(rule()).child(section("本次对话"));
        let local = desk.agent_name() == "local";
        let mode = desk.active_model();
        rail = rail.child(
            row()
                .child(icon(if local { Icon::Lock } else { Icon::Chat }, SKY))
                .child(
                    title(agent_label(desk.agent_name()))
                        .text_size(px(16.))
                        .flex_1(),
                ),
        );
        if let Some((label, personal)) = mode {
            rail = rail
                .child(caption(label.to_owned()).line_height(px(20.)))
                .child(
                    caption(if personal {
                        "沿用已有配置，可能联网和计费。命令工具已关闭。"
                    } else {
                        "使用本机模型。工具逐次审批，获准后可能联网。"
                    })
                    .line_height(px(21.)),
                )
                .child(caption("切回原模型可继续对话。").line_height(px(21.)));
        } else {
            rail = rail.child(
                caption(if local {
                    "普通消息只保存在这台设备上。"
                } else {
                    "每次只发送当次提问和附件。"
                })
                .line_height(px(21.)),
            );
        }
        if !self.sending && !desk.confirm && self.offline.is_none() {
            rail = rail.child(
                outline("connection-preferences")
                    .justify_start()
                    .px_3()
                    .child(icon(Icon::Command, SKY))
                    .child(if local {
                        "连接 Agent"
                    } else {
                        "连接设置"
                    })
                    .child(div().flex_1())
                    .child(icon(Icon::Right, MUTED))
                    .on_click(cx.listener(|app, _, w, cx| app.open_agent_settings(w, cx))),
            );
        }
        column()
            .w(px(288.))
            .flex_none()
            .border_l_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .child(rail)
    }

    fn chat_review(&self, cx: &mut Context<Self>) -> Option<Div> {
        let plan = self.shown.plan.as_ref().filter(|_| self.shown.confirm)?;
        let undo = plan.status == PlanStatus::Applied;
        let (heading, confirm) = plans::review_labels(&self.shown);
        let mut review = column()
            .flex_none()
            .gap_3()
            .p_4()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded_lg()
            .child(
                row()
                    .child(icon(Icon::Plan, SKY))
                    .child(title(heading).text_size(px(16.)))
                    .child(div().flex_1())
                    .child(open_page(
                        "chat-review-plan",
                        "查看计划",
                        Icon::Right,
                        Page::Plan,
                        cx,
                    )),
            );
        for r in plan.rows.iter().filter(|r| r.selected) {
            let (from, to) = plans::review_values(r, undo);
            review = review.child(
                column()
                    .gap_1()
                    .child(r.title.clone())
                    .child(caption(format!("{from}   →   {to}"))),
            );
        }
        for msg in &plan.conflicts {
            review = review.child(caption(conflict_label(msg, &self.shown)).text_color(rgb(AMBER)));
        }
        if !self.sending && self.offline.is_none() && self.form.is_none() {
            let mut actions = row().flex_wrap().justify_end().child(plans::plan_action(
                &self.shown,
                plan,
                "取消",
                "/cancel",
                cx,
            ));
            if self.shown.can_decide() {
                actions = actions.child(primary(plans::plan_action(
                    &self.shown,
                    plan,
                    &confirm,
                    "/confirm",
                    cx,
                )));
            }
            review = review.child(actions);
        }
        Some(review)
    }

    fn chat_message(&self, i: usize, message: &Message, live: bool, cx: &mut Context<Self>) -> Div {
        let user = message.user;
        let actor = message.actor.as_deref();
        let ink = if user {
            SKY
        } else if actor.is_some() {
            VIOLET
        } else {
            MUTED
        };
        let who = if user {
            self.shown.user_name()
        } else {
            actor.map_or("工作台", agent_label)
        };
        let body = if user {
            request_text(&message.text)
        } else {
            reply_text(actor, &message.text)
        };
        let text = if message.plan.is_some()
            && actor.is_some()
            && let Some(diff) = body.strip_prefix("共享草稿 · 尚未提交\n")
        {
            format!("起草时的建议\n{diff}")
        } else {
            body.to_owned()
        };
        let mut head = row()
            .child(icon(if user { Icon::Chat } else { Icon::Mark }, ink))
            .child(caption(who).text_color(rgb(ink)).truncate());
        if let Some(id) = message.plan
            && let Some(p) = self.shown.plans.iter().find(|p| p.id == id)
        {
            head = head.child(chip(
                plan_status(p.status, false),
                rgb(match p.status {
                    PlanStatus::Applied => MINT,
                    PlanStatus::Draft => SKY,
                    PlanStatus::Undone => MUTED,
                }),
            ));
        }
        if user && Desk::shares_focus(&message.text) {
            head = head.child(chip("已附工作", rgb(SKY)));
        }
        if !message.tools.is_empty() {
            head = head.child(caption(format!("·  {} 次工具调用", message.tools.len())));
        }
        head = head.child(div().flex_1());
        if live {
            head = head.child(if self.shown.agent_approval().is_some() {
                chip("等待确认", rgb(AMBER))
            } else {
                chip("生成中", rgb(SKY))
            });
        } else if !text.is_empty() {
            let content = text.clone();
            head = head.child(
                control(("copy", i))
                    .h(px(28.))
                    .px_2()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child("复制")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                    })),
            );
        }
        let mut block = column()
            .flex_none()
            .gap_2()
            .px_4()
            .py_3()
            .rounded_lg()
            .child(head);
        if user {
            block = block.bg(rgb(PANEL));
        }
        if !message.tools.is_empty() {
            block = block.child(
                column()
                    .gap_1()
                    .flex_none()
                    .children(message.tools.iter().map(activity)),
            );
        }
        if !text.is_empty() {
            block = block.child(
                div()
                    .w_full()
                    .text_size(px(15.))
                    .line_height(px(25.))
                    .child(text),
            );
        }
        // An older reply may belong to another draft. Reopen by its durable
        // identity, never by the current sidebar selection or by parsing prose.
        if !live
            && !user
            && !self.sending
            && !self.shown.confirm
            && self.chat_model.is_none()
            && let Some(id) = message.plan
        {
            let scope = self.shown.scope;
            block = block.child(
                row().child(
                    outline(("reply-plan", i))
                        .h(px(36.))
                        .text_color(rgb(SKY))
                        .child(icon(Icon::Plan, SKY))
                        .child("查看这份计划的差异")
                        .child(icon(Icon::Right, SKY))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if app.page == Page::Chat && app.shown.scope == scope {
                                app.open_plan(id, w, cx);
                            }
                        })),
                ),
            );
        }
        block
    }

    fn chat_thread(&self, compact: bool, short: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let desk = &self.shown;
        let mut thread = column()
            .id("history")
            .overflow_y_scroll()
            .track_scroll(&self.history)
            .flex_1()
            .gap_4()
            .py(px(if short { 6. } else { 16. }));
        if desk.messages.is_empty() && !desk.confirm && !self.sending {
            let local = desk.agent_name() == "local";
            let attached = self.chat_share.is_some() && !self.attachment_is_stale();
            let mut empty =
                column()
                    .flex_none()
                    .items_center()
                    .gap(px(if short { 8. } else { 16. }));
            if !short {
                empty = empty.child(
                    div()
                        .size(px(46.))
                        .flex()
                        .justify_center()
                        .items_center()
                        .rounded_full()
                        .bg(rgb(SELECT))
                        .child(icon(Icon::Chat, SKY)),
                );
            }
            empty = empty
                .child(
                    title(if local {
                        "今天想从哪里开始？".to_owned()
                    } else {
                        format!("向 {} 提问", agent_label(desk.agent_name()))
                    })
                    .max_w(gpui_kit::relative(0.98))
                    .text_size(px(if compact { 21. } else { 27. })),
                )
                .child(
                    caption(if local {
                        "直接记录想法。需要帮忙时，在下方选择 OpenCode 或 Codex。"
                    } else if attached {
                        "发送前请核对下方的工作和日期，点 × 可移除。"
                    } else if self.selected().is_some() && self.input.read(cx).value().is_empty() {
                        "选择一个示例会附上当前工作，核对后再发送。"
                    } else if self.selected().is_some() {
                        "需要调整当前工作时，点「附上工作」。"
                    } else {
                        "直接输入问题，或在工作台选一项工作再回来。"
                    })
                    .line_height(px(22.))
                    .text_center(),
                );
            if local {
                let mut choices = row().justify_center().flex_wrap();
                for (label, cmd, glyph) in [
                    ("当日安排", "/today", Icon::Calendar),
                    ("下一步", "/next", Icon::List),
                    ("范围说明", "/notes", Icon::Scope),
                ] {
                    choices = choices.child(
                        outline(label)
                            .h(px(36.))
                            .child(icon(glyph, BLUE))
                            .child(label)
                            .on_click(cx.listener(move |app, _, w, cx| {
                                app.submit(cmd.into(), Source::Button, w, cx)
                            })),
                    );
                }
                empty = empty.child(choices);
            } else if self.input.read(cx).value().is_empty() && !self.attachment_is_stale() {
                empty = empty.child(self.examples(cx));
            }
            thread = thread
                .child(div().flex_1())
                .child(empty)
                .child(div().flex_1());
        }
        let mut history = desk.messages.iter().enumerate().peekable();
        while let Some((i, message)) = history.next() {
            if message.user
                && let Some((_, reply)) = history.peek()
                && !reply.user
                && reply.actor.is_none()
                && reply.plan.is_none()
                && reply.tools.is_empty()
                && let Some(label) = navigation(&message.text, &reply.text)
            {
                let work = message.text.trim_start().starts_with("/focus ");
                let action = if work { "已选工作" } else { "已切换至" };
                thread = thread.child(
                    row()
                        .flex_none()
                        .px_4()
                        .py_1()
                        .child(icon(if work { Icon::Check } else { Icon::Chat }, MUTED))
                        .child(caption(format!("{action} · {label}")).truncate()),
                );
                history.next();
                continue;
            }
            thread = thread.child(self.chat_message(i, message, false, cx));
        }
        if let Some(live) = &self.live {
            thread = thread.child(
                column()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .bg(rgb(PANEL))
                    .rounded_lg()
                    .child(
                        row()
                            .child(icon(Icon::Chat, SKY))
                            .child(caption(desk.user_name()).text_color(rgb(SKY)).truncate())
                            .children(
                                Desk::shares_focus(&live.prompt)
                                    .then(|| chip("已附工作", rgb(SKY))),
                            ),
                    )
                    .child(prompt_text(&live.prompt).to_owned()),
            );
            if let Some(part) = &live.message {
                thread = thread.child(self.chat_message(desk.messages.len(), part, true, cx));
            }
        } else if self.sending {
            thread = thread.child(caption("处理中…").text_color(rgb(SKY)));
        }
        if let Some(review) = self.chat_review(cx) {
            thread = thread.child(review);
        }
        thread
    }

    fn complete(&mut self, command: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        // Completing changes the draft, never submits it.
        self.input.update(cx, |s, cx| {
            s.replace_all(command, w, cx);
            s.set_cursor_position(end_of_input(command), w, cx);
            s.focus(w, cx);
        });
    }

    fn chat_suggestions(
        &self,
        line: &str,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let mut list = column()
            .flex_none()
            .id("shell-suggestions")
            .max_h(px(if short { 80. } else { 154. }))
            .overflow_y_scroll()
            .rounded_md()
            .bg(rgb(PANEL))
            .p_1();
        let mut candidates = completions(line).peekable();
        candidates.peek()?;
        for (i, (command, label)) in candidates.enumerate() {
            let mut choice = control(label)
                .justify_start()
                .h(px(35.))
                .child(mono(command.trim_end()).text_color(rgb(SKY)).w(px(110.)))
                .child(caption(label).flex_1().truncate())
                .on_click(cx.listener(move |app, _, w, cx| app.complete(command, w, cx)));
            if i == 0 {
                choice = choice
                    .bg(rgb(SELECT))
                    .child(mono("Tab").text_color(rgb(SKY)));
            }
            list = list.child(choice);
        }
        Some(list)
    }

    pub(super) fn dialogue(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let wide = width >= 1120.;
        let left = width >= 830.;
        let compact = width < 580.;
        let short = height < 650.;
        let sessions = desk.conversations();
        let mut body = row()
            .gap_0()
            .items_stretch()
            .min_h_0()
            .flex_1()
            .overflow_hidden();
        if wide || (left && self.chat_model.is_none()) {
            body = body.child(self.conversation_rail(&sessions, false, cx));
        }
        let name = sessions.first().map_or("新会话", |t| t.title.as_str());
        if let Some(settings) = &self.chat_model {
            return body.child(self.connections(settings, name, width, height, cx));
        }
        if !left && self.conversations_open && !self.sending {
            return self.conversation_rail(&sessions, true, cx);
        }
        let mut head = row()
            .flex_none()
            .gap_2()
            .h(px(if short { 46. } else { 58. }))
            .border_b_1()
            .border_color(rgb(RULE));
        if !left && self.chat_rename.is_none() {
            head = head.child(
                control("chat-list")
                    .px_1()
                    .child(icon(Icon::Pane, SKY))
                    .child("会话")
                    .on_click(cx.listener(|app, _, w, cx| {
                        if !app.sending {
                            app.conversations_open = true;
                            w.focus(&app.focus, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        head = head.child(self.conversation_title(name, compact, cx));
        if !wide && desk.plan.is_some() && self.chat_rename.is_none() {
            head = head.child(open_page("chat-plan", "计划", Icon::Plan, Page::Plan, cx));
        }
        if !left && self.chat_rename.is_none() {
            head = head.child(
                control("chat-inline-new")
                    .px_1()
                    .child(icon(Icon::Plus, SKY))
                    .child("新建")
                    .on_click(cx.listener(|app, _, w, cx| app.new_conversation(w, cx))),
            );
        }
        if !compact && self.chat_rename.is_none() {
            head = head.child(open_page(
                "chat-back",
                "工作台",
                Icon::Calendar,
                Page::Board,
                cx,
            ));
        }
        let mut page = column()
            .flex_1()
            .w_full()
            .max_w(px(850.))
            .px(px(if compact { 12. } else { 24. }))
            .pb_3()
            .gap_2()
            .child(head);
        let line = self.input.read(cx).value();
        if !left {
            page = page.child(
                control("chat-scope-compact")
                    .justify_start()
                    .px_1()
                    .child(icon(Icon::Scope, BLUE))
                    .child(caption(scope_caption(desk, desk.scope)).truncate())
                    .child(icon(Icon::Right, MUTED))
                    .on_click(cx.listener(|app, _, w, cx| app.navigate(Page::Scopes, w, cx))),
            );
        }
        if !wide && let Some(selected) = self.selected() {
            let (status, ink) = inspect::status(selected);
            page = page.child(
                row()
                    .flex_none()
                    .child(caption("当前工作"))
                    .child(self.chat_work(selected, true, cx).flex_1())
                    .child(chip(status, rgb(ink))),
            );
        }
        page = page.child(self.chat_thread(compact, short, cx));
        if let Some(error) = self.feedback() {
            page = page.child(error);
        }
        if !self.sending
            && let Some(suggestions) = self.chat_suggestions(&line, short, cx)
        {
            page = page.child(suggestions);
        }
        page = page.child(self.composer(compact, short, cx));
        if let Some(warning) = desk.conversation_warning() {
            page = page.child(caption(warning).text_color(rgb(AMBER)).flex_none());
        } else if !short {
            let mut hints = row()
                .flex_none()
                .px_1()
                .child(caption("本机历史 · 最近 100 条").flex_1().truncate());
            if !compact && self.live.is_none() {
                hints = hints
                    .child(mono("Shift ↵").text_color(rgb(MUTED)))
                    .child(caption("换行"));
            }
            page = page.child(
                hints
                    .child(mono("Esc").text_color(rgb(MUTED)))
                    .child(caption(if self.live.is_some() {
                        "停止"
                    } else {
                        "返回"
                    })),
            );
        }
        body = body.child(column().flex_1().items_center().child(page));
        if wide {
            body = body.child(self.chat_context(cx));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{completions, plan_source, reply_text, request_text, tool_status};

    #[test]
    fn tools_keep_failed_and_unknown_results_distinct_from_success() {
        assert_eq!(tool_status("completed").0, "已完成");
        assert_eq!(tool_status("failed").0, "失败");
        assert_eq!(tool_status("running").0, "运行中");
        assert_eq!(tool_status("pending").0, "待审批");
        assert_eq!(tool_status("cancelled").0, "已停止");
        assert_eq!(tool_status("denied").0, "已拒绝");
        assert_eq!(tool_status("incomplete").0, "未知");
        assert_eq!(reply_text(Some("a"), "a · b · c"), "b · c");
        assert_eq!(reply_text(Some("b"), "a · b"), "a · b");
        assert_eq!(reply_text(None, "a · b"), "a · b");
    }

    #[test]
    fn transcript_keeps_literal_questions_distinct_from_actions() {
        assert_eq!(request_text("/ask /today"), "/today");
        assert_eq!(request_text("/ask --focus /done"), "/done");
        assert_eq!(request_text("/today"), "查看当日安排");
        let id = super::Id::new_v4();
        let status = format!("当前工作 周会 · {id}");
        assert_eq!(
            super::navigation(&format!("/focus {id}"), &status),
            Some("周会")
        );
        assert_eq!(
            super::navigation(&format!("/ask /focus {id}"), &status),
            None
        );
        assert_eq!(
            super::navigation("/agent codex", "已选择 codex · 主体 owner。"),
            Some("Codex")
        );
        assert_eq!(plan_source("agent:opencode"), "来自 OpenCode");
        assert_eq!(plan_source("agent:codex"), "来自 Codex");
        assert_eq!(plan_source("团队计划"), "团队计划");
    }

    #[test]
    fn shell_completions_never_replace_user_arguments() {
        let first = |text: &str| completions(text).next().map(|(cmd, _)| cmd);
        assert_eq!(first("  /ag"), Some("/agent "));
        assert_eq!(first("/"), Some("/today"));
        assert_eq!(first("/ask"), Some("/ask "));
        assert_eq!(first("/chat-n"), Some("/chat-new "));
        assert_eq!(first("/sw"), Some("/switch "));
        assert_eq!(first("/switch 3"), None);
        assert_eq!(first("/today"), None);
        for text in [
            "",
            "今天",
            "draft /ask",
            "/ask --focus 编辑",
            "/time ",
            "/add\t会议",
        ] {
            assert_eq!(first(text), None);
        }
    }
}
