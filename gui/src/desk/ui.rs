//! Daily workbench and plan editor. Conversation has its own page and input.
mod chat;
use super::*;
use crate::widgets::*;
use chrono::Datelike;
use gpui_kit::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement as _,
    Render, Stateful, StatefulInteractiveElement, Styled as _, component::input::Input, div, px,
    rgb, uniform_list,
};
use mcbtodo_domain::{Edit, planning::PlanStatus, workspace::service::Row};

const MINT: u32 = 0x74e1c1;
const AMBER: u32 = 0xf2bf7f;
const SKY: u32 = 0x9fbbff;
const MUTED: u32 = 0xa2aec8;
const RED: u32 = 0xff9f9f;
const NAMES: [&str; 3] = ["待处理", "可执行", "时间轴"];
const COLORS: [u32; 3] = [AMBER, MINT, SKY];

fn plan_status(status: PlanStatus, confirm: bool) -> &'static str {
    match (status, confirm) {
        (PlanStatus::Draft, true) => "待提交",
        (PlanStatus::Applied, true) => "待撤回",
        (PlanStatus::Draft, false) => "草案",
        (PlanStatus::Applied, false) => "已提交",
        (PlanStatus::Undone, _) => "已撤回",
    }
}

pub(super) fn scope_caption(desk: &Desk, id: Id) -> String {
    let path = desk.scope_path(id);
    let Some((i, scope)) = desk.scopes.iter().enumerate().find(|(_, s)| s.id == id) else {
        return path;
    };
    // A whole subtree may separate namesakes. Use the visible /scope number.
    if desk
        .scopes
        .iter()
        .any(|s| s.id != id && s.home == scope.home && s.name == scope.name)
    {
        format!("{path}  ·  #{}", i + 1)
    } else {
        path
    }
}

fn caption(label: impl Into<String>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(MUTED))
        .child(label.into())
}

fn button(id: impl Into<ElementId>, label: impl Into<String>) -> Stateful<Div> {
    row()
        .id(id)
        .flex_none()
        .justify_center()
        .rounded_md()
        .h(px(32.))
        .px_3()
        .bg(rgb(CARD))
        .cursor_pointer()
        .hover(|s| s.border_1().border_color(rgb(SKY)))
        .child(label.into())
}

fn command(label: &str, text: impl Into<String>, cx: &mut Context<Workbench>) -> Stateful<Div> {
    let text = text.into();
    button(text.clone(), label).on_click(cx.listener(move |app, _, window, cx| {
        app.submit(text.clone(), Source::Button, window, cx);
    }))
}

fn field(
    label: &'static str,
    command: impl Into<String>,
    value: String,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    let command = command.into();
    button(command.clone(), label).on_click(cx.listener(move |app, _, window, cx| {
        app.edit(label, &command, &value, window, cx);
    }))
}

fn primary(button: Stateful<Div>) -> Stateful<Div> {
    button
        .bg(rgb(MINT))
        .text_color(rgb(BG))
        .font_weight(FontWeight::SEMIBOLD)
}

fn detail(r: &Row, lane: usize, desk: &Desk) -> String {
    let mut labels = vec![];
    if let Some(b) = r.item.block
        && lane == 2
    {
        let start = b.start.with_timezone(&desk.zone);
        let end = b.end.with_timezone(&desk.zone);
        let fmt = if start.date_naive() == end.date_naive() {
            "%H:%M"
        } else {
            "%m-%d %H:%M"
        };
        labels.push(format!("{} – {}", start.format(fmt), end.format(fmt)));
    }
    if let Some(date) = r.item.due {
        if date == desk.view.date {
            labels.push("今天截止".into());
        } else {
            labels.push(format!(
                "{} {}",
                if r.overdue { "逾期" } else { "截止" },
                date.format("%m-%d")
            ));
        }
    }
    if r.yesterday {
        labels.push("昨日未完成".into());
    } else if r.unscheduled {
        labels.push("未排期".into());
    }
    if !r.ready {
        labels.push("等待前置".into());
    }
    if labels.is_empty() {
        labels.push("已排期".into());
    }
    labels.join("  ·  ")
}

impl Workbench {
    fn card(&self, lane: usize, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let r = &self.shown.view.rows[self.groups[lane][n]];
        let id = r.item.id;
        let active = self.shown.focus == Some(id);
        let tint = if r.overdue && lane != 2 {
            RED
        } else {
            COLORS[lane]
        };
        let mut body = row()
            .id(ElementId::named_usize(NAMES[lane], n))
            .h(px(57.))
            .px_3()
            .rounded_lg()
            .cursor_pointer()
            .bg(rgb(if active { HOVER } else { CARD }))
            .border_1()
            .border_color(rgb(if active { tint } else { CARD }))
            .hover(|s| s.bg(rgb(HOVER)))
            .on_click(cx.listener(move |app, _, _, cx| app.select(id, cx)));
        if lane == 2 {
            body = body.child(
                column()
                    .h_full()
                    .items_center()
                    .child(div().flex_1().w(px(1.)).bg(rgb(BORDER)))
                    .child(div().size_2().rounded_full().bg(rgb(tint)))
                    .child(div().flex_1().w(px(1.)).bg(rgb(BORDER))),
            );
        }
        let name = title(r.item.title.clone()).text_size(px(15.));
        let sub = caption(detail(r, lane, &self.shown))
            .truncate()
            .text_color(rgb(if lane == 2 || r.overdue { tint } else { MUTED }));
        let text = column().gap_1().flex_1();
        body = body.child(if lane == 2 {
            text.child(sub).child(name)
        } else {
            text.child(name).child(sub)
        });
        div().h(px(64.)).child(body).into_any_element()
    }

    fn lane(&self, lane: usize, cx: &mut Context<Self>) -> Div {
        let len = self.groups[lane].len();
        let mut panel = column().p_3().flex_1().rounded_xl().bg(rgb(PANEL)).child(
            row()
                .mb_3()
                .child(div().size_2().rounded_full().bg(rgb(COLORS[lane])))
                .child(title(NAMES[lane]).text_size(px(16.)))
                .child(mono(len.to_string()).text_color(rgb(MUTED))),
        );
        if len == 0 {
            panel = panel.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(caption(
                        [
                            "已整理完毕",
                            "暂无可执行工作",
                            "选中工作，再点「安排」添加时间块",
                        ][lane],
                    )),
            );
        } else {
            panel = panel.child(
                uniform_list(
                    NAMES[lane],
                    len,
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter(|i| *i < app.groups[lane].len())
                            .map(|i| app.card(lane, i, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .flex_1(),
            );
        }
        panel
    }

    fn board(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let date = self.shown.view.date;
        let mut body = column().flex_1().gap_3();
        let mut tabs = row().flex_none();
        if compact {
            for (i, name) in NAMES.iter().enumerate() {
                tabs = tabs.child(
                    button(*name, *name)
                        .text_color(rgb(if i == self.lane { COLORS[i] } else { MUTED }))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.lane = i;
                            cx.notify();
                        })),
                );
            }
        } else {
            tabs = tabs
                .child(title("工作台"))
                .child(caption("点选工作，查看可用操作"));
        }
        body = body.child(tabs.child(div().flex_1()).child(primary(field(
            "＋ 新工作",
            "/add",
            String::new(),
            cx,
        ))));
        if compact {
            body = body.child(self.lane(self.lane, cx));
        } else {
            body = body
                .child(
                    row()
                        .items_stretch()
                        .gap_3()
                        .flex_1()
                        .min_h_0()
                        .child(self.lane(0, cx))
                        .child(self.lane(1, cx)),
                )
                .child(self.lane(2, cx));
        }
        let mut dock = column()
            .flex_none()
            .gap_2()
            .p_3()
            .rounded_xl()
            .bg(rgb(PANEL));
        if let Some(r) = self
            .shown
            .view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == self.shown.focus)
        {
            let mut buttons = row()
                .flex_wrap()
                .child(command("为什么", "/why", cx))
                .child(field("安排", "/time", format!("{date}T09:00 10:00"), cx))
                .child(field(
                    "截止",
                    "/due",
                    r.item.due.unwrap_or(date).to_string(),
                    cx,
                ))
                .child(field("改名", "/edit", r.item.title.clone(), cx));
            if r.item.due.is_some() {
                buttons = buttons.child(command("清除截止", "/clear", cx));
            }
            if r.ready {
                buttons = buttons
                    .child(div().flex_1())
                    .child(command("✓ 完成", "/done", cx).text_color(rgb(MINT)));
            }
            dock = dock
                .child(
                    row()
                        .child(chip("当前", rgb(MINT)))
                        .child(title(r.item.title.clone()).text_size(px(15.)).flex_1()),
                )
                .child(buttons);
        } else {
            dock = dock.child(caption("点击「＋ 新工作」记下第一项工作。"));
        }
        body.child(dock)
    }

    fn plan(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = column().min_h_0().gap_2().rounded_lg().bg(rgb(CARD)).p_3();
        let mut head = row()
            .flex_none()
            .child(title("共享计划").text_size(px(16.)));
        let total = self.shown.plans.len();
        let Some(plan) = &self.shown.plan else {
            head = head.child(div().flex_1());
            if total > 0 {
                head = head.child(command("查看最新计划", "/plan 1", cx));
            }
            return panel.flex_none().child(head).child(caption(
                "选择工作并点「安排」，或打开其他客户端发来的草案。",
            ));
        };
        let draft = plan.status == PlanStatus::Draft;
        let undo = plan.status == PlanStatus::Applied;
        let confirm = self.shown.confirm;
        let changeable = draft && !confirm;
        let count = plan.rows.iter().filter(|r| r.selected).count();
        let status = plan_status(plan.status, confirm);
        head = head
            .child(chip(
                format!("{status}   {count}/{}", plan.rows.len()),
                rgb(if confirm { AMBER } else { SKY }),
            ))
            .child(div().flex_1());
        if !confirm
            && total > 1
            && let Some(i) = self.shown.plans.iter().position(|p| p.id == plan.id)
        {
            if i > 0 {
                head = head.child(command("‹", format!("/plan {i}"), cx));
            }
            head = head.child(caption(format!("{}/{}", i + 1, total)));
            if i + 1 < total {
                head = head.child(command("›", format!("/plan {}", i + 2), cx));
            }
        }
        let hint = match (plan.status, confirm) {
            (PlanStatus::Applied, true) => "撤回后恢复原值",
            (PlanStatus::Applied, false) => "已提交的变更",
            (PlanStatus::Undone, _) => "历史记录",
            (PlanStatus::Draft, true) => "仅提交以下选中项",
            _ => "调整只保存到草案",
        };
        panel = panel.flex_1().child(head).child(
            caption(format!("{hint}  ·  来源  {}", plan.source))
                .truncate()
                .flex_none(),
        );
        let mut rows = column()
            .id(format!("diff-{}-{confirm}", plan.id))
            .overflow_y_scroll()
            .gap_2()
            .flex_1();
        for msg in &plan.issues {
            rows = rows.child(div().flex_none().text_color(rgb(RED)).child(msg.clone()));
        }
        for msg in &plan.conflicts {
            rows = rows.child(
                div()
                    .flex_none()
                    .text_color(rgb(AMBER))
                    .child(format!("时间冲突   {msg}")),
            );
        }
        for (i, r) in plan.rows.iter().enumerate() {
            if confirm && !r.selected {
                continue;
            }
            let n = i + 1;
            let (before, after) = changes(r, confirm && undo);
            let mut top = row();
            if changeable {
                top = top.child(
                    command(
                        if r.selected { "✓ 选用" } else { "跳过" },
                        format!("/toggle {n}"),
                        cx,
                    )
                    .text_size(px(13.))
                    .text_color(rgb(if r.selected { MINT } else { MUTED })),
                );
            } else if !r.selected {
                top = top.child(chip("未采纳", rgb(MUTED)));
            }
            top = top.child(div().flex_1().min_w_0().child(format!("{n}. {}", r.title)));
            if changeable && let Some(value) = adjustment(&r.edit) {
                top = top.child(field("调整", format!("/set {n}"), value, cx).text_color(rgb(SKY)));
            }
            let mut diff = column()
                .gap_1()
                .p_2()
                .rounded_md()
                .flex_none()
                .bg(rgb(BG))
                .child(top);
            let label = if confirm && undo {
                "撤回后"
            } else if !r.selected {
                "拟改为"
            } else {
                "改为"
            };
            diff = diff
                .child(caption(format!(
                    "{}   {before}",
                    if confirm && undo {
                        "当前值"
                    } else {
                        action_label(&r.edit)
                    }
                )))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(if r.selected { MINT } else { MUTED }))
                        .child(format!("{label}   {after}")),
                );
            rows = rows.child(diff);
        }
        let mut foot = row().flex_none();
        if confirm {
            foot = foot
                .child(command("返回调整", "/cancel", cx))
                .child(div().flex_1())
                .child(primary(command(
                    if undo {
                        "确认整批撤回"
                    } else {
                        "确认整批提交"
                    },
                    "/confirm",
                    cx,
                )));
        } else {
            foot = foot
                .child(command("新计划", "/new", cx))
                .child(command("最新", "/plan", cx))
                .child(div().flex_1());
            if draft || undo {
                foot = foot.child(primary(command(
                    if undo { "预览撤回" } else { "核对差异" },
                    "/review",
                    cx,
                )));
            }
        }
        panel.child(rows).child(foot)
    }
}

fn adjustment(edit: &Edit) -> Option<String> {
    Some(match edit {
        Edit::Schedule { start, end, .. } => format!("{start} {end}"),
        Edit::Due { date, .. } => date.map_or_else(|| "-".to_string(), |day| day.to_string()),
        Edit::Rename { title, .. } => title.clone(),
        _ => return None,
    })
}

impl Workbench {
    fn tab(&self, label: &str, page: Page, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.page == page;
        button(label.to_string(), label)
            .text_color(rgb(if active { MINT } else { MUTED }))
            .bg(rgb(if active { HOVER } else { PANEL }))
            .on_click(cx.listener(move |app, _, window, cx| app.navigate(page, window, cx)))
    }

    fn header(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut bar = row()
            .h(px(62.))
            .px_4()
            .bg(rgb(PANEL))
            .flex_none()
            .border_b_1()
            .border_color(rgb(BORDER));
        if width >= 680. {
            bar = bar.child(title("✓  mcbtodo").text_color(rgb(MINT)).mr_4());
        }
        bar = bar
            .child(self.tab("工作台", Page::Board, cx))
            .child(self.tab("会话", Page::Chat, cx))
            .child(self.tab(
                &format!("共享计划  {}", self.shown.plans.len()),
                Page::Plan,
                cx,
            ));
        if width >= 520. {
            bar = bar.child(
                row()
                    .id("switch-scope")
                    .ml_1()
                    .px_2()
                    .h(px(32.))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(caption("范围").text_size(px(12.)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(scope_caption(&self.shown, self.shown.scope)),
                    )
                    .child(caption("⌄"))
                    .on_click(
                        cx.listener(|app, _, window, cx| app.navigate(Page::Scopes, window, cx)),
                    ),
            );
        } else {
            bar =
                bar.px_2()
                    .gap_1()
                    .child(div().flex_1())
                    .child(self.tab("范围", Page::Scopes, cx));
        }
        let (status, c) = if self.offline.is_some() {
            ("重连中", RED)
        } else if self.sending {
            ("处理中", AMBER)
        } else {
            ("已连接", MINT)
        };
        if width >= 770. {
            bar = bar.child(caption(format!(
                "{}    ·    #{}",
                self.shown.zone, self.shown.view.cursor.seq
            )));
        }
        if width >= 580. {
            bar = bar.child(chip(status, rgb(c)));
        }
        bar
    }

    fn scope_option(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Div {
        let scope = &self.shown.scopes[index];
        let id = scope.id;
        let selected = id == self.selected_scope;
        let name = column()
            .flex_1()
            .gap_1()
            .child(title(scope.name.clone()).text_size(px(16.)))
            .child(caption(scope_caption(&self.shown, id)).truncate());
        let mut option = row()
            .flex_none()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(if selected { MINT } else { BORDER }))
            .bg(rgb(if selected { HOVER } else { PANEL }))
            .child(name);
        if width >= 600. && id == self.shown.scope {
            option = option.child(chip("当前", rgb(MINT)));
        }
        for (page, label) in [(Page::Board, "工作台"), (Page::Chat, "进入会话")] {
            let open = button(format!("{id}-{label}"), label)
                .on_click(cx.listener(move |app, _, w, cx| app.choose_scope(id, page, w, cx)));
            option = option.child(if page == Page::Chat {
                primary(open)
            } else {
                open
            });
        }
        div().h(px(92.)).child(option.h(px(84.)))
    }

    fn scopes(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let choices = uniform_list(
            "scope-options",
            self.shown.scopes.len(),
            cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter(|&i| i < app.shown.scopes.len())
                    .map(|i| app.scope_option(i, width, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scope_scroll)
        .w_full()
        .flex_1();
        column().flex_1().items_center().child(
            column()
                .flex_1()
                .w_full()
                .max_w(px(840.))
                .gap_3()
                .py_2()
                .child(title("选择范围"))
                .child(caption(
                    "每个范围保留独立的会话与输入。用 ↑ ↓ 选择，按 Enter 进入会话。",
                ))
                .child(choices),
        )
    }

    fn calendar(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let date = self.shown.view.date;
        let mut line = row().flex_none().px_1().child(title(format!(
            "{}    周{}",
            date.format(if width < 480. {
                "%m-%d"
            } else {
                "%Y 年 %-m 月 %-d 日"
            }),
            WEEK[date.weekday().num_days_from_monday() as usize]
        )));
        line = line.child(div().flex_1());
        if let Some(day) = date.pred_opt() {
            line = line.child(command("‹", format!("/day {day}"), cx).text_size(px(21.)));
        }
        line = line.child(command("今天", "/day today", cx));
        if let Some(day) = date.succ_opt() {
            line = line.child(command("›", format!("/day {day}"), cx).text_size(px(21.)));
        }
        line
    }

    fn edit_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let add = form.command == "/add";
        let hint = if let Some(index) = form.command.strip_prefix("/set ") {
            format!("第 {index} 项   ·   {}", self.shown.zone)
        } else if add {
            "工作标题".to_string()
        } else if form.command == "/time" {
            format!("开始日期T时间 结束时间   ·   {}", self.shown.zone)
        } else {
            "保存到共享草案".to_string()
        };
        column()
            .flex_none()
            .p_3()
            .bg(rgb(CARD))
            .rounded_lg()
            .gap_2()
            .child(
                row()
                    .child(title(form.caption.clone()).text_size(px(15.)))
                    .child(caption(hint)),
            )
            .child(
                row()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.field)
                                .aria_label(form.caption.clone())
                                .w_full()
                                .h(px(38.))
                                .bg(rgb(BG)),
                        ),
                    )
                    .child(
                        button("cancel-edit", "取消")
                            .on_click(cx.listener(|app, _, w, cx| app.cancel_form(w, cx))),
                    )
                    .child(primary(
                        button("save-edit", if add { "创建" } else { "保存草案" })
                            .on_click(cx.listener(|app, _, w, cx| app.save_form(w, cx))),
                    )),
            )
    }

    fn feedback(&self) -> Option<Stateful<Div>> {
        let error = self.error.as_ref().or(self.offline.as_ref());
        let notice = error.or_else(|| {
            if self.page == Page::Chat {
                None
            } else {
                self.notice.as_ref()
            }
        })?;
        Some(
            div()
                .id("notice")
                .max_h(px(68.))
                .overflow_y_scroll()
                .flex_none()
                .px_3()
                .py_2()
                .text_color(rgb(if error.is_some() { RED } else { MINT }))
                .bg(rgb(PANEL))
                .rounded_md()
                .child(notice.clone()),
        )
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The native window switcher should reflect the active page and any
        // pending decision, without exposing message content or work titles.
        let page = match self.page {
            Page::Chat => "会话",
            Page::Scopes => "选择范围",
            Page::Board => "工作台",
            Page::Plan => "共享计划",
        };
        let state = if self.sending {
            Some("处理中")
        } else if self.offline.is_some() {
            Some("重连中")
        } else if self.error.is_some() {
            Some("需处理")
        } else {
            self.shown
                .plan
                .as_ref()
                .map(|plan| plan_status(plan.status, self.shown.confirm))
        };
        let mut title = format!("mcbtodo · {page}");
        if let Some(state) = state {
            title.push_str(" · ");
            title.push_str(state);
        }
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let width = window.viewport_size().width.to_f64() as f32;
        let mut body = column().flex_1().gap_3().p_3();
        if self.page == Page::Chat {
            body = body.child(self.dialogue(width, cx));
        } else if self.page == Page::Scopes {
            body = body.child(self.scopes(width, cx));
            if let Some(note) = self.feedback() {
                body = body.child(note);
            }
        } else {
            if width < 520. {
                body = body.child(caption(scope_caption(&self.shown, self.shown.scope)).truncate());
            }
            let wide = width >= 840.;
            if self.page == Page::Board {
                body = body.child(self.calendar(width, cx));
                let mut board = row()
                    .items_stretch()
                    .min_h_0()
                    .gap_3()
                    .flex_1()
                    .child(self.board(width < 1090., cx));
                if wide && (self.shown.plan.is_some() || !self.shown.plans.is_empty()) {
                    board = board.child(column().w(px(390.)).child(self.plan(cx)));
                }
                body = body.child(board);
            } else {
                body = body.child(
                    column().flex_1().items_center().child(
                        column()
                            .w_full()
                            .max_w(px(850.))
                            .flex_1()
                            .child(self.plan(cx)),
                    ),
                );
            }
            if let Some(note) = self.feedback() {
                body = body.child(note);
            }
            if let Some(form) = &self.form {
                body = body.child(self.edit_form(form, cx));
            }
        }
        let board = self.page != Page::Chat && self.form.is_none();
        column()
            .key_context(if self.page == Page::Scopes {
                "DailyDesk DailyScopes"
            } else if board {
                "DailyDesk DailyBoard"
            } else {
                CONTEXT
            })
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Noto Sans CJK SC")
            .text_size(px(14.))
            .on_action(cx.listener(|_, _: &Exit, _, cx| cx.quit()))
            .capture_action(cx.listener(|app, _: &Compose, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Chat, w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Plans, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Plan, w, cx);
            }))
            .capture_action(cx.listener(|app, _: &Scopes, w, cx| {
                cx.stop_propagation();
                app.navigate(Page::Scopes, w, cx);
            }))
            .on_action(cx.listener(|app, _: &ScopePrev, _, cx| app.move_scope(-1, cx)))
            .on_action(cx.listener(|app, _: &ScopeNext, _, cx| app.move_scope(1, cx)))
            .on_action(cx.listener(|app, _: &ScopeEnter, w, cx| {
                app.choose_scope(app.selected_scope, Page::Chat, w, cx)
            }))
            .capture_action(cx.listener(|app, _: &Back, w, cx| {
                cx.stop_propagation();
                if matches!(app.page, Page::Board | Page::Plan) && app.form.is_some() {
                    app.cancel_form(w, cx);
                } else {
                    app.navigate(Page::Board, w, cx);
                }
            }))
            .capture_action(cx.listener(|app, _: &HistoryUp, _, cx| app.scroll_history(1., cx)))
            .capture_action(cx.listener(|app, _: &HistoryDown, _, cx| app.scroll_history(-1., cx)))
            .child(self.header(width, cx))
            .child(body)
    }
}
