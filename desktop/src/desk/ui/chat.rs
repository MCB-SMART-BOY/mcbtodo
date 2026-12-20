//! Each Scope owns several device-local conversations. The
//! shared Desk handles authorization, agent disclosure, and plan decisions.
use super::*;
use chrome::{control, outline};
use gpui_kit::{
    ClipboardItem,
    component::input::{IndentInline, Textarea},
};

use mcbtodo_client::desk::{Conversation, Tool};
pub(super) mod composer;
mod picker;
mod rich_text;
use composer::{agent_label, prompt_text};
pub(in crate::desk) use picker::ModelPicker;

const SESSIONS: f32 = 218.;
const CONTEXT_WIDTH: f32 = 288.;
const MIN_THREAD: f32 = 500.;
const DRAWER: f32 = CONTEXT_WIDTH + MIN_THREAD;

/// Preserve both preferences when only a single pane fits. A temporary
/// drawer has no bearing on the user's regular-width layout.
pub(in crate::desk) struct ChatPanels {
    sessions: bool,
    context: bool,
    prefer_sessions: bool,
    drawer: Option<bool>,
}

impl Default for ChatPanels {
    fn default() -> Self {
        Self {
            sessions: true,
            context: false,
            prefer_sessions: true,
            drawer: None,
        }
    }
}

impl ChatPanels {
    pub(in crate::desk) fn with_context(context: bool) -> Self {
        Self {
            context,
            prefer_sessions: !context,
            ..Self::default()
        }
    }
    fn visible(&self, left: bool, width: f32) -> bool {
        if width < DRAWER {
            return self.drawer == Some(left);
        }
        if width < DRAWER + SESSIONS && self.sessions && self.context {
            return left == self.prefer_sessions;
        }
        if left { self.sessions } else { self.context }
    }

    fn toggle(&mut self, left: bool, width: f32) {
        let show = !self.visible(left, width);
        if width < DRAWER {
            self.drawer = show.then_some(left);
            return;
        }
        self.drawer = None;
        self.prefer_sessions = left;
        if left {
            self.sessions = show
        } else {
            self.context = show
        }
    }
}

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
    ("/edit ", "更改当前工作标题"),
    ("/time ", "安排时间"),
    ("/due ", "设定截止日期"),
    ("/done", "完成当前工作"),
    ("/undo", "撤销上次操作"),
    ("/redo", "重做已撤销的操作"),
    ("/new", "开始草拟共享计划"),
    ("/cancel", "退出起草或取消确认"),
    ("/plan", "取回最新计划"),
    ("/review", "预览计划"),
    ("/help", "查看完整命令"),
];

fn tool_status(status: &str) -> (&'static str, u32, Icon) {
    match status {
        "completed" => ("已完成", colors().mint, Icon::Check),
        "running" => ("运行中", colors().amber, Icon::Clock),
        "pending" => ("待审批", colors().amber, Icon::Lock),
        "denied" | "rejected" => ("已拒绝", colors().muted, Icon::Lock),
        "cancelled" | "canceled" => ("已停止", colors().muted, Icon::Close),
        "failed" => ("失败", colors().red, Icon::Close),
        _ => ("未知", colors().muted, Icon::Command),
    }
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

pub(super) fn section(label: &'static str) -> Div {
    caption(label).font_weight(FontWeight::SEMIBOLD).flex_none()
}
pub(super) fn rule() -> Div {
    div().h(px(1.)).bg(rgb(colors().border)).flex_none().my_2()
}
fn open_page(
    id: &'static str,
    label: &'static str,
    kind: Icon,
    page: Page,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    control(id)
        .child(icon(kind, colors().muted))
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
    pub(in crate::desk) fn chat_panel(&self, left: bool, width: f32) -> bool {
        self.chat_panels.visible(left, width)
    }

    pub(in crate::desk) fn chat_drawer(&self, w: &Window) -> Option<bool> {
        self.chat_panels
            .drawer
            .filter(|_| w.viewport_size().width < px(DRAWER))
    }

    pub(in crate::desk) fn toggle_chat_panel(
        &mut self,
        left: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Chat || self.settings.is_some() || self.model_picker.is_some() {
            return;
        }
        let width = w.viewport_size().width.to_f64() as f32;
        self.chat_panels.toggle(left, width);
        if width < DRAWER {
            if self.chat_panels.drawer.is_some() || self.live.is_some() {
                w.focus(&self.focus, cx);
            } else if let Some(name) = &self.chat_rename {
                name.update(cx, |s, cx| s.focus(w, cx));
            } else {
                self.input.update(cx, |s, cx| s.focus(w, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn scroll_history(&mut self, direction: f32, cx: &mut Context<Self>) {
        if self.page == Page::Chat {
            cx.stop_propagation();
            let mut offset = self.history.offset();
            offset.y += self.history.bounds().size.height * direction * 0.85;
            offset.y = offset.y.clamp(-self.history.max_offset().y, px(0.));
            self.history.set_offset(offset);
            self.follow_latest = offset.y + self.history.max_offset().y <= px(1.);
            cx.notify();
        }
    }
    pub(in crate::desk) fn new_conversation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Chat && !self.sending {
            self.dismiss_chat_controls(w, cx);
            self.submit(Source::Button(DeskAction::NewChat(String::new())), w, cx);
            self.input.update(cx, |s, cx| s.focus(w, cx));
        }
    }

    // An independent settings page hides temporary overlays but keeps the
    // pending title edit and composer alive in the original conversation.
    pub(super) fn close_chat_popovers(&mut self, window: &Window) -> bool {
        let drawer =
            self.chat_panels.drawer.take().is_some() && window.viewport_size().width < px(DRAWER);
        self.model_picker.take().is_some() || drawer
    }

    pub(in crate::desk) fn dismiss_chat_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let popup = self.close_chat_popovers(window);
        let closed = self.chat_rename.take().is_some() || popup;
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
        self.submit(
            Source::Button(DeskAction::ChatTitle(text.to_string())),
            window,
            cx,
        );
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
                            .bg(rgb(colors().panel)),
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
                .text_size(px(if compact { 18. } else { 21. }))
                .flex_shrink(1.)
                .min_w_0(),
        );
        if !self.sending {
            let rename = control("chat-rename")
                .px_1()
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("重命名会话").build(w, cx)
                })
                .child(icon(Icon::Edit, colors().muted));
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
        header
    }

    fn conversation_rail(&self, sessions: &[Conversation], cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let mut list = column()
            .flex_1()
            .id("chat-threads")
            .overflow_y_scroll()
            .gap_1()
            .px(px(10.))
            .py_1();
        let current = desk.conversation_id();
        for session in sessions {
            let id = session.id;
            let active = id == current;
            let time = chrono::DateTime::from_timestamp(session.updated, 0)
                .map(|d| {
                    d.with_timezone(&desk.zone)
                        .format("%m/%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let draft = self.drafts.0.contains_key(&(desk.scope, id));
            let summary = if draft {
                "未发送的草稿".to_owned()
            } else if session.updated > 0 && !time.is_empty() {
                time
            } else {
                "尚无消息".to_owned()
            };
            let full_name = session.title.clone();
            let line = row()
                .id(format!("thread-{id}"))
                .cursor_pointer()
                .flex_none()
                .px_2()
                .py_2()
                .rounded_md()
                .bg(rgb(if active {
                    colors().select
                } else {
                    colors().panel
                }))
                .hover(move |v| {
                    v.bg(rgb(if active {
                        colors().select
                    } else {
                        colors().hover
                    }))
                })
                .child(icon(
                    Icon::Chat,
                    if active { colors().sky } else { colors().muted },
                ))
                .child(
                    column()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .text_color(rgb(if active { colors().sky } else { colors().text }))
                                .child(session.title.clone()),
                        )
                        .child(
                            caption(summary)
                                .text_size(px(12.))
                                .text_color(rgb(if draft {
                                    colors().amber
                                } else {
                                    colors().muted
                                }))
                                .truncate(),
                        ),
                )
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(full_name.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |app, _, w, cx| {
                    if app.sending || app.shown.conversation_id() != current {
                        return;
                    }
                    if active {
                        if let Some(left) = app.chat_drawer(w) {
                            app.toggle_chat_panel(left, w, cx);
                        }
                    } else {
                        app.dismiss_chat_controls(w, cx);
                        app.submit(Source::Button(DeskAction::Switch(id)), w, cx);
                        app.input.update(cx, |s, cx| s.focus(w, cx));
                    }
                }));
            list = list.child(line);
        }
        let heading = row()
            .h(px(54.))
            .flex_none()
            .px_4()
            .child(section("最近会话"))
            .child(div().flex_1())
            .child(
                control("chat-new")
                    .px_1()
                    .child(icon(Icon::Plus, colors().sky))
                    .child(caption("新建").text_color(rgb(colors().sky)))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("新建会话    Ctrl N")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|app, _, w, cx| app.new_conversation(w, cx))),
            );
        column()
            .w(px(SESSIONS))
            .flex_none()
            .border_r_1()
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .child(heading)
            .child(list)
            .child(
                column()
                    .flex_none()
                    .px_2()
                    .pb(px(46.))
                    .child(caption("本机保留最近 100 条消息").px_2().text_size(px(12.)))
                    .child(
                        control("chat-identity")
                            .justify_start()
                            .h(px(42.))
                            .child(icon(Icon::Lock, colors().muted))
                            .child(div().flex_1().truncate().child(desk.user_name().to_owned()))
                            .child(caption(if desk.can_write_work() {
                                "可编辑工作"
                            } else {
                                "工作只读"
                            }))
                            .child(icon(Icon::Right, colors().muted))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.dismiss_chat_controls(w, cx);
                                app.submit(Source::Button(DeskAction::Whoami), w, cx)
                            })),
                    ),
            )
    }

    fn chat_work(&self, r: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let work = r.item.id;
        let name = div()
            .flex_1()
            .min_w_0()
            .text_size(px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(r.item.title.clone());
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
            .hover(|s| s.bg(rgb(colors().hover)))
            .child(icon(Icon::Right, colors().muted))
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
            .pb(px(48.))
            .child(section("当前工作"));
        if let Some(r) = self.selected() {
            let (status, ink) = inspect::status(r);
            let item = &r.item;
            rail = rail.child(self.chat_work(r, cx)).child(
                row()
                    .flex_none()
                    .child(caption(status).text_color(rgb(ink)))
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
                        .child(icon(Icon::Clock, colors().muted))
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
                rail = rail.child(caption(format!("{day} 截止")).text_color(rgb(colors().amber)));
            }
            rail = rail.child(
                row()
                    .flex_none()
                    .child(
                        control("chat-why")
                            .child("查看前置")
                            .text_color(rgb(colors().sky))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.dismiss_chat_controls(w, cx);
                                app.submit(Source::Button(DeskAction::Why), w, cx)
                            })),
                    )
                    .child(
                        control("chat-graph")
                            .child(icon(Icon::Graph, colors().sky))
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
        rail = rail.child(rule()).child(section("共享计划"));
        if let Some(p) = &desk.plan {
            let n = p.rows.iter().filter(|r| r.selected).count();
            let (symbol, tint) = match p.status {
                PlanStatus::Draft => (Icon::Edit, colors().sky),
                PlanStatus::Applied => (Icon::Check, colors().mint),
                PlanStatus::Undone => (Icon::Undo, colors().muted),
            };
            rail = rail
                .child(
                    row()
                        .flex_none()
                        .child(
                            caption(match (p.status, desk.pending_redo()) {
                                (PlanStatus::Draft, Some(true)) => "待重做",
                                (PlanStatus::Draft, Some(false)) => "待撤销",
                                _ => plan_status(p.status, desk.confirm),
                            })
                            .text_color(rgb(if desk.confirm {
                                colors().amber
                            } else {
                                tint
                            })),
                        )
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
                    caption(format!("{} 处时段重叠", p.conflicts.len()))
                        .text_color(rgb(colors().amber)),
                );
            }
            rail = rail.child(
                open_page(
                    "chat-current-plan",
                    "查看计划",
                    Icon::Plan,
                    Page::Review,
                    cx,
                )
                .justify_start()
                .px_0()
                .text_color(rgb(colors().sky)),
            );
        } else if !desk.drafting() && self.has_pending_plan() {
            rail = rail.child(
                open_page(
                    "chat-review-directory",
                    "查看待审阅的计划",
                    Icon::Plan,
                    Page::Review,
                    cx,
                )
                .justify_start()
                .px_0()
                .text_color(rgb(colors().sky)),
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
                    .child(icon(Icon::Plus, colors().sky))
                    .child("开始草拟")
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.dismiss_chat_controls(w, cx);
                        app.submit(Source::Button(DeskAction::NewPlan), w, cx)
                    })),
            );
        }
        if desk.agent_name() != "local" {
            rail = rail.child(rule()).child(section("连接"));
            let mode = desk.active_model();
            rail = rail.child(
                row().child(icon(Icon::Chat, colors().sky)).child(
                    title(agent_label(desk.agent_name()))
                        .text_size(px(16.))
                        .flex_1(),
                ),
            );
            if let Some((label, personal)) = mode {
                rail = rail
                    .child(
                        control("context-model")
                            .px_0()
                            .justify_start()
                            .child(icon(Icon::Model, colors().muted))
                            .child(caption(picker::display_name(label)).min_w_0().truncate())
                            .child(icon(Icon::Down, colors().muted))
                            .on_click(cx.listener(|app, _, w, cx| app.open_model_picker(w, cx))),
                    )
                    .children(personal.then(|| label.split_once(" · http")).flatten().map(
                        |(_, endpoint)| caption(format!("http{endpoint}")).line_height(px(19.)),
                    ))
                    .child(
                        caption(if personal {
                            "沿用已有配置，可能联网和计费。命令工具已关闭。"
                        } else if !desk.agent_access().tools {
                            "使用本机模型。此范围的命令工具已关闭。"
                        } else {
                            "使用本机模型。工具逐次审批，获准后可能联网。"
                        })
                        .line_height(px(21.)),
                    );
            } else {
                rail = rail.child(caption("每次只发送当次提问和附件。").line_height(px(21.)));
            }
        }
        column()
            .w(px(CONTEXT_WIDTH))
            .flex_none()
            .border_l_1()
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .child(rail)
    }

    fn chat_review(&self, cx: &mut Context<Self>) -> Option<Div> {
        let desk = &self.shown;
        if desk.drafting()
            && !desk.confirm
            && !self.sending
            && self.input.read(cx).value().is_empty()
        {
            let work = desk.focus_title();
            let mut draft = row().flex_none().gap_1().child(
                caption(format!("起草计划 · {}", work.unwrap_or("未选择工作")))
                    .min_w_0()
                    .truncate()
                    .flex_1(),
            );
            for &(label, cmd) in if work.is_some() {
                &[("改标题", "/edit "), ("排期", "/time ")][..]
            } else {
                &[("选择工作", "/focus ")][..]
            } {
                draft = draft.child(
                    control(label)
                        .text_color(rgb(colors().sky))
                        .child(label)
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if app.shown.drafting() && app.input.read(cx).value().is_empty() {
                                app.complete(cmd, w, cx);
                            }
                        })),
                );
            }
            if desk.plan.is_some() {
                draft = draft.child(open_page(
                    "draft-review",
                    "审阅",
                    Icon::Plan,
                    Page::Review,
                    cx,
                ));
            }
            return Some(
                draft.child(
                    control("leave-draft")
                        .child("结束起草")
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "保留已起草的改动，恢复直接编辑",
                            )
                            .build(w, cx)
                        })
                        .on_click(cx.listener(|app, _, w, cx| {
                            if app.shown.drafting()
                                && !app.shown.confirm
                                && app.input.read(cx).value().is_empty()
                            {
                                app.submit(Source::Button(DeskAction::Cancel), w, cx);
                            }
                        })),
                ),
            );
        }
        let plan = self.shown.plan.as_ref().filter(|_| self.shown.confirm)?;
        let selected = plan.rows.iter().filter(|r| r.selected).count();
        let mut summary = format!(
            "{} · 已选 {selected} 项",
            plans::review_labels(&self.shown).0
        );
        if !plan.conflicts.is_empty() {
            summary.push_str(&format!(" · {} 处重叠", plan.conflicts.len()));
        }
        // Keep conversation and review linked to the very same decision.
        Some(
            row()
                .flex_none()
                .flex_wrap()
                .py_1()
                .child(icon(Icon::Plan, colors().sky))
                .child(summary)
                .child(div().flex_1())
                .child(
                    open_page(
                        "chat-review-plan",
                        "在工作台核对",
                        Icon::Right,
                        Page::Review,
                        cx,
                    )
                    .text_color(rgb(colors().sky)),
                ),
        )
    }

    fn tool_activity(&self, i: usize, index: usize, tool: &Tool, cx: &mut Context<Self>) -> Div {
        let (label, color, symbol) = tool_status(&tool.status);
        let key = (self.shown.conversation_id(), i, tool.id.clone());
        let open = self.chat_details
            || (self.chat_options.expand_tools ^ self.tool_overrides.contains(&key));
        let has_details = !tool.detail.is_empty();
        let mut header = control(format!("tool-row-{i}-{index}"))
            .h(px(30.))
            .px_1()
            .gap_1p5()
            .justify_start()
            .child(icon(symbol, color))
            .child(
                mono(tool.name.clone())
                    .min_w_0()
                    .flex_shrink(1.)
                    .text_color(rgb(colors().subtle)),
            );
        if !open && has_details {
            let line = tool.detail.lines().next().unwrap_or_default();
            header = header.child(
                mono(line)
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(colors().muted)),
            );
        } else {
            header = header.child(div().flex_1());
        }
        header = header.child(caption(label).text_size(px(12.)).text_color(rgb(color)));
        if !self.chat_details && has_details {
            header = header
                .child(icon(
                    if open { Icon::Down } else { Icon::Right },
                    colors().muted,
                ))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if app.shown.conversation_id() == key.0 {
                        if !app.tool_overrides.remove(&key) {
                            app.tool_overrides.insert(key.clone());
                        }
                        cx.notify();
                    }
                }));
        } else {
            header = header.cursor_default();
        }
        let mut section = column()
            .flex_none()
            .bg(rgb(colors().card))
            .rounded_md()
            .px_1()
            .child(header);
        if open && has_details {
            section = section.child(
                div()
                    .id(format!("tool-output-{i}-{index}"))
                    .overflow_scroll()
                    .max_h(px(196.))
                    .px_2()
                    .pb_2()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_family("Maple Mono NF CN")
                    .child(tool.detail.clone()),
            );
        }
        section
    }

    fn chat_message(&self, i: usize, message: &Message, live: bool, cx: &mut Context<Self>) -> Div {
        let user = message.user;
        let actor = message.actor.as_deref();
        let who = if user {
            self.shown.user_name()
        } else {
            actor.map_or("工作台", agent_label)
        };
        let body = if self.chat_details {
            &message.text
        } else if user {
            request_text(&message.text)
        } else {
            reply_text(actor, &message.text)
        };
        let text = if !self.chat_details
            && message.plan.is_some()
            && actor.is_some()
            && let Some(diff) = body.strip_prefix("共享草稿 · 尚未提交\n")
        {
            format!("起草时的建议\n{diff}")
        } else {
            body.to_owned()
        };
        let copy = (!text.is_empty() && !live).then(|| {
            let content = text.clone();
            control(("copy", i))
                .h(px(25.))
                .px_1()
                .invisible()
                .group_hover("chat-message", |s| s.visible())
                .child(icon(Icon::Duplicate, colors().muted))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("复制原文").build(w, cx)
                })
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                })
        });
        let rich = !user && !self.chat_details && actor.is_some() && message.plan.is_none();
        let content = if rich {
            rich_text::render(("reply-body", i), &text).into_any_element()
        } else {
            div()
                .min_w_0()
                .text_size(px(15.))
                .line_height(px(24.))
                .child(text)
                .into_any_element()
        };
        if user && !self.chat_details && message.tools.is_empty() && message.plan.is_none() {
            let mut bubble = column()
                .gap_1()
                .bg(rgb(colors().select))
                .px_4()
                .py_2p5()
                .rounded_xl();
            if Desk::shares_focus(&message.text) {
                bubble = bubble.child(caption("已附工作与日期").text_color(rgb(colors().sky)));
            }
            return row()
                .group("chat-message")
                .flex_none()
                .max_w(gpui_kit::relative(0.92))
                .self_end()
                .children(copy)
                .child(bubble.child(content));
        }
        let ink = if user { colors().sky } else { colors().subtle };
        let mut head = row()
            .min_w_0()
            .gap_1p5()
            .child(icon(
                if user || actor.is_none() {
                    Icon::Chat
                } else {
                    Icon::Model
                },
                colors().muted,
            ))
            .child(
                caption(who)
                    .text_color(rgb(ink))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            );
        if !user && let Some(model) = &message.model {
            head = head.child(
                caption(model.clone())
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.)),
            );
        }
        if let Some(id) = message.plan
            && let Some(p) = self.shown.plans.iter().find(|p| p.id == id)
        {
            head = head.child(caption(plan_status(p.status, false)));
        }
        if user && Desk::shares_focus(&message.text) {
            head = head.child(caption("已附工作与日期"));
        }
        if live {
            head = head.child(caption("正在回复…"));
        }
        let mut block = column()
            .group("chat-message")
            .flex_none()
            .self_start()
            .max_w(gpui_kit::relative(0.87))
            .bg(rgb(colors().panel))
            .border_1()
            .border_color(rgb(colors().rule))
            .rounded_xl()
            .gap_2()
            .px_4()
            .pt_2()
            .pb_3()
            .child(head.child(div().flex_1()).children(copy));
        if user {
            block = block.self_end().bg(rgb(colors().select));
        }
        if !message.tools.is_empty() || message.plan.is_some() {
            block = block.w(gpui_kit::relative(0.87));
        }
        for (index, tool) in message.tools.iter().enumerate() {
            block = block.child(self.tool_activity(i, index, tool, cx));
        }
        if !body.is_empty() {
            block = block.child(
                div()
                    .id(format!("bubble-{}-{i}", self.shown.conversation_id()))
                    .min_w_0()
                    .child(content),
            );
        }
        // An older reply may belong to another draft. Reopen by its durable
        // identity, never by the current sidebar selection or by parsing prose.
        if !live
            && !user
            && !self.sending
            && !self.shown.confirm
            && let Some(id) = message.plan
        {
            let scope = self.shown.scope;
            block = block.child(
                row().child(
                    control(("reply-plan", i))
                        .h(px(36.))
                        .px_0()
                        .text_color(rgb(colors().sky))
                        .child("查看计划差异")
                        .child(icon(Icon::Right, colors().sky))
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
        // The composer, approval panel and streamed Markdown all change height.
        // Follow the new layout until the reader explicitly scrolls away.
        if self.follow_latest {
            self.history.scroll_to_bottom();
        }
        let mut thread = column()
            .id("history")
            .overflow_y_scroll()
            .track_scroll(&self.history)
            .on_scroll(cx.listener(|_, _, window, cx| {
                // Read after GPUI has applied the wheel delta, including trackpad steps.
                cx.defer_in(window, |app, _, cx| {
                    let at_end = app.history.max_offset().y + app.history.offset().y <= px(1.);
                    if app.follow_latest != at_end {
                        app.follow_latest = at_end;
                        cx.notify();
                    }
                });
            }))
            .flex_1()
            .gap_3()
            .py(px(if short { 6. } else { 16. }));
        if desk.messages.is_empty() && !desk.confirm && !self.sending && self.model_picker.is_none()
        {
            let local = desk.agent_name() == "local";
            let attached = self.chat_share.is_some() && !self.attachment_is_stale();
            let mut empty =
                column()
                    .flex_none()
                    .items_center()
                    .gap(px(if short { 8. } else { 16. }));
            empty = empty
                .child(
                    title(if desk.drafting() {
                        "想调整哪些工作？".to_owned()
                    } else if local {
                        "想记录什么？".to_owned()
                    } else {
                        format!("向 {} 提问", agent_label(desk.agent_name()))
                    })
                    .max_w(gpui_kit::relative(0.98))
                    .text_size(px(if compact { 21. } else { 27. })),
                )
                .child(
                    caption(if desk.drafting() {
                        "改标题、排期和截止日期会加入共享计划。新建和完成工作直接生效。"
                    } else if local {
                        "记录只保存在本机。"
                    } else if let Some(reason) = desk.agent_access().blocked(false) {
                        reason
                    } else if attached {
                        "发送前请核对下方的工作和日期，点 × 可移除。"
                    } else if !desk.agent_access().focus {
                        "只发送问题。此范围的工作附件已关闭。"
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
            if local && !desk.drafting() {
                let mut choices = row().justify_center().flex_wrap();
                for (label, cmd, glyph) in [
                    ("当日安排", DeskAction::Today, Icon::Calendar),
                    ("下一步", DeskAction::Next, Icon::List),
                    ("范围说明", DeskAction::Notes, Icon::Scope),
                ] {
                    choices = choices.child(
                        control(label)
                            .h(px(36.))
                            .child(icon(glyph, colors().muted))
                            .child(label)
                            .on_click(cx.listener(move |app, _, w, cx| {
                                app.submit(Source::Button(cmd.clone()), w, cx)
                            })),
                    );
                }
                empty = empty.child(choices).child(
                    control("connect-agent")
                        .text_color(rgb(colors().sky))
                        .child("连接 OpenCode 或 Codex")
                        .child(icon(Icon::Right, colors().sky))
                        .on_click(cx.listener(|app, _, w, cx| app.open_agent_settings(w, cx))),
                );
            } else if !local
                && desk.agent_access().send
                && self.input.read(cx).value().is_empty()
                && !self.attachment_is_stale()
            {
                empty = empty.child(self.examples(cx));
            }
            thread = thread
                .child(div().flex_1())
                .child(empty)
                .child(div().flex_1());
        }
        let mut history = desk.messages.iter().enumerate().peekable();
        while let Some((i, message)) = history.next() {
            if !self.chat_details
                && let Some((_, reply)) = history.peek()
                && message.user
                && !message.text.trim_start().starts_with('/')
                && reply.is_note_receipt()
            {
                thread = thread.child(self.chat_message(i, message, false, cx));
                history.next();
                continue;
            }
            if !self.chat_details
                && message.user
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
                        .self_center()
                        .px_4()
                        .py_1()
                        .child(icon(
                            if work { Icon::Check } else { Icon::Chat },
                            colors().muted,
                        ))
                        .child(caption(format!("{action} · {label}")).truncate()),
                );
                history.next();
                continue;
            }
            thread = thread.child(self.chat_message(i, message, false, cx));
        }
        if let Some(live) = &self.live {
            let prompt = Message {
                user: true,
                text: live.prompt.clone(),
                model: None,
                actor: None,
                plan: None,
                tools: vec![],
            };
            thread = thread.child(self.chat_message(desk.messages.len(), &prompt, true, cx));
            if let Some(part) = &live.message {
                thread = thread.child(self.chat_message(desk.messages.len() + 1, part, true, cx));
            }
        } else if self.sending {
            thread = thread.child(caption("处理中…").text_color(rgb(colors().sky)));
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
            .bg(rgb(colors().panel))
            .p_1();
        let mut candidates = completions(line).peekable();
        candidates.peek()?;
        for (i, (command, label)) in candidates.enumerate() {
            let mut choice = control(label)
                .justify_start()
                .h(px(35.))
                .child(
                    mono(command.trim_end())
                        .text_color(rgb(colors().sky))
                        .w(px(110.)),
                )
                .child(caption(label).flex_1().truncate())
                .on_click(cx.listener(move |app, _, w, cx| app.complete(command, w, cx)));
            if i == 0 {
                choice = choice
                    .bg(rgb(colors().select))
                    .child(mono("Tab").text_color(rgb(colors().sky)));
            }
            list = list.child(choice);
        }
        Some(list)
    }

    pub(super) fn sync_chat_options(&mut self, cx: &mut Context<Self>) {
        let options = self.preference_layers.sync(&self.shown);
        if options.ctrl_enter != self.chat_options.ctrl_enter {
            self.input
                .update(cx, |s, cx| s.set_submit_on_enter(!options.ctrl_enter, cx));
        }
        if options.show_context != self.chat_options.show_context {
            self.chat_panels.context = options.show_context;
            self.chat_panels.prefer_sessions = !options.show_context;
        }
        if options.expand_tools != self.chat_options.expand_tools {
            self.tool_overrides.clear();
        }
        self.chat_options = options;
    }

    pub(super) fn dialogue(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let left = self.chat_panel(true, width);
        let right = self.chat_panel(false, width);
        let drawer = width < DRAWER;
        let center = width
            - if left && !drawer { SESSIONS } else { 0. }
            - if right && !drawer { CONTEXT_WIDTH } else { 0. };
        let compact = center < 600.;
        let short = height < 610.;
        let sessions = desk.conversations();
        let mut body = row()
            .relative()
            .gap_0()
            .items_stretch()
            .min_h_0()
            .flex_1()
            .overflow_hidden();
        if left && !drawer {
            body = body.child(self.conversation_rail(&sessions, cx));
        }
        let name = sessions.first().map_or("新会话", |t| t.title.as_str());
        let mut head = row().flex_none().gap_2().h(px(36.));
        head = head.child(self.conversation_title(name, compact, cx));
        if self.chat_rename.is_none() && !desk.messages.is_empty() {
            let details = self.chat_details;
            let mut toggle = control("chat-transcript")
                .child(icon(
                    Icon::History,
                    if details {
                        colors().sky
                    } else {
                        colors().muted
                    },
                ))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(if details {
                        "收起命令与回执"
                    } else {
                        "查看原始命令与回执"
                    })
                    .build(w, cx)
                })
                .on_click(cx.listener(|app, _, _, cx| {
                    app.chat_details = !app.chat_details;
                    cx.notify();
                }));
            if !compact {
                toggle = toggle.child(if details {
                    "收起原始记录"
                } else {
                    "原始记录"
                });
            }
            head = head.child(toggle);
        }
        if !left && !self.sending && self.chat_rename.is_none() {
            head = head.child(
                control("chat-inline-new")
                    .px_1()
                    .child(icon(Icon::Plus, colors().sky))
                    .child("新会话")
                    .on_click(cx.listener(|app, _, w, cx| app.new_conversation(w, cx))),
            );
        }
        let mut page = column()
            .flex_1()
            .w_full()
            .max_w(px(920.))
            .px(px(if compact { 18. } else { 42. }))
            .pt(px(if short { 8. } else { 18. }))
            .pb(px(if short && left && right && !drawer {
                14.
            } else {
                46.
            }))
            .gap_2()
            .child(head);
        let line = self.input.read(cx).value();
        let mut thread = column()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.chat_thread(compact, short, cx));
        if !self.follow_latest && self.history.max_offset().y + self.history.offset().y > px(16.) {
            thread = thread.child(
                control("latest-message")
                    .absolute()
                    .bottom(px(6.))
                    .self_center()
                    .rounded_full()
                    .shadow_sm()
                    .border_1()
                    .border_color(rgb(colors().border))
                    .bg(rgb(colors().panel))
                    .child(icon(Icon::Down, colors().sky))
                    .child("回到最新")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.follow_latest = true;
                        cx.notify();
                    })),
            );
        }
        page = page.child(thread);
        if let Some(review) = self.chat_review(cx) {
            page = page.child(review);
        }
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
            page = page.child(caption(warning).text_color(rgb(colors().amber)).flex_none());
        }
        body = body.child(column().flex_1().items_center().child(page));
        if drawer && (left || right) {
            let mut overlay = row()
                .absolute()
                .inset_0()
                .items_stretch()
                .occlude()
                .bg(gpui_kit::rgba(colors().scrim))
                .child(
                    div()
                        .id("chat-dismiss-drawer")
                        .absolute()
                        .inset_0()
                        .on_click(
                            cx.listener(move |app, _, w, cx| app.toggle_chat_panel(left, w, cx)),
                        ),
                );
            overlay = if left {
                overlay.child(self.conversation_rail(&sessions, cx).occlude().shadow_md())
            } else {
                overlay
                    .justify_end()
                    .child(self.chat_context(cx).occlude().shadow_md())
            };
            body = body.child(overlay);
        } else if right {
            body = body.child(self.chat_context(cx));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{completions, plan_source, reply_text, request_text, tool_status};

    #[test]
    fn single_pane_width_uses_last_choice_without_forgetting_other_pane() {
        let mut panes = super::ChatPanels::default();
        assert!(panes.visible(true, 1300.));
        assert!(!panes.visible(false, 1300.));
        panes.toggle(false, 1300.);
        for left in [true, false] {
            assert!(panes.visible(left, 1300.));
            assert!(!panes.visible(left, 640.));
        }
        assert!(panes.visible(false, 900.));
        assert!(!panes.visible(true, 900.));
        panes.toggle(true, 900.);
        assert!(panes.visible(true, 900.));
        assert!(!panes.visible(false, 900.));
        assert!(panes.visible(false, 1300.));
    }

    #[test]
    fn temporary_drawer_never_changes_the_regular_layout() {
        let mut panes = super::ChatPanels::default();
        panes.toggle(false, 500.);
        assert!(panes.visible(false, 500.));
        panes.toggle(true, 500.);
        assert!(panes.visible(true, 500.));
        assert!(!panes.visible(false, 500.));
        panes.toggle(true, 500.);
        assert!(!panes.visible(true, 500.));
        assert!(panes.visible(true, 1300.));
        assert!(!panes.visible(false, 1300.));
    }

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
