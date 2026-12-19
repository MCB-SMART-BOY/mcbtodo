//! The inspector follows selection, including navigation through dependencies.
use super::*;
use agenda::{scope_dot, scope_name, state, time_label, waiting};
use chrome::{control, minutes};

fn property(name: &'static str, value: impl Into<String>, color: u32) -> Div {
    row()
        .min_h(px(36.))
        .w_full()
        .flex_none()
        .child(caption(name).w(px(48.)))
        .child(div().flex_1().text_color(rgb(color)).child(value.into()))
}
pub(super) fn status(r: &Row) -> (&'static str, u32) {
    if !r.item.status.is_active() {
        ("已完成", MINT)
    } else if r.ready {
        ("可开始", BLUE)
    } else {
        ("等待前置", AMBER)
    }
}
pub(super) fn inspector_panel(label: &'static str, width: f32, cx: &mut Context<Workbench>) -> Div {
    column()
        .flex_none()
        .w(px(width))
        .border_l_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .child(
            row()
                .flex_none()
                .px_4()
                .h(px(54.))
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(caption(label).font_weight(FontWeight::SEMIBOLD).flex_1())
                .child(
                    control("hide")
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("收起详情或取消编辑")
                                .build(w, cx)
                        })
                        .child(icon(Icon::Close, MUTED))
                        .on_click(cx.listener(|app, _, w, cx| app.details(w, cx))),
                ),
        )
}
impl Workbench {
    pub(super) fn inspect_visible_work(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some()
            || self.sending
            || self.offline.is_some()
            || self.shown.confirm
            || !self.shown.view.rows.iter().any(|r| r.item.id == id)
        {
            return;
        }
        self.remember();
        self.nav.query.clear();
        self.nav.filter = Filter::All;
        self.nav.hide_details = false;
        self.select(id, cx);
        self.set_mode(Mode::Items, w, cx);
        self.nav.compact_details = w.viewport_size().width < px(780.);
    }

    pub(super) fn jump_related(&mut self, up: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.multi || self.nav.calendar_details != navigation::CalendarDetails::Work {
            return;
        }
        let Some(r) = self.selected() else { return };
        let id = if up {
            r.blocked_by.first().or_else(|| r.requires.first())
        } else {
            r.dependents.first()
        };
        if let Some(&id) = id
            && self.shown.view.rows.iter().any(|r| r.item.id == id)
        {
            self.follow(id, w, cx);
        } else {
            self.notice = Some(
                if up {
                    "没有可见的前置工作"
                } else {
                    "没有可见的后续工作"
                }
                .into(),
            );
            cx.notify();
        }
    }
    pub(super) fn follow(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some()
            || self.sending
            || !self.shown.view.rows.iter().any(|r| r.item.id == id)
        {
            return;
        }
        self.remember();
        self.select(id, cx);
        if !matches!(self.nav.mode, Mode::Graph | Mode::Canvas) {
            let indices = self.nav.indices(&self.shown);
            if let Some(n) = indices
                .iter()
                .position(|&i| self.shown.view.rows[i].item.id == id)
            {
                self.nav.scroll_to(&self.shown, &indices, n);
            } else {
                self.nav.filter = Filter::All;
                self.nav.query.clear();
                self.set_mode(Mode::Items, w, cx);
            }
        }
    }
    fn related(&self, id: Id, kind: &'static str, cx: &mut Context<Self>) -> Div {
        let Some(r) = self.shown.view.rows.iter().find(|r| r.item.id == id) else {
            return caption("当前列表之外");
        };
        row().flex_none().child(
            row()
                .id(format!("{kind}{id}"))
                .w_full()
                .min_w_0()
                .h(px(38.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                .child(state(r))
                .child(caption(kind))
                .child(div().truncate().flex_1().child(r.item.title.clone()))
                .child(icon(Icon::Right, MUTED))
                .on_click(cx.listener(move |app, _, w, cx| app.follow(id, w, cx))),
        )
    }
    pub(super) fn inspector(&self, width: f32, cx: &mut Context<Self>) -> Div {
        if self.form.is_none()
            && let Some(panel) = self.calendar_inspector(width, cx)
        {
            return panel;
        }
        let mut panel = inspector_panel(
            if self.form.as_ref().is_some_and(|f| f.command == "/add") {
                "新建工作"
            } else {
                "工作项详情"
            },
            width,
            cx,
        );
        if let Some(form) = &self.form {
            let mut editor = column()
                .id("editor")
                .overflow_y_scroll()
                .flex_1()
                .p_4()
                .gap_3();
            if form.command == "/add" {
                editor = editor.child(caption(self.shown.scope_label()).text_color(rgb(SKY)));
            }
            if form.command != "/add"
                && form.command != "/slots"
                && let Some(r) = self
                    .shown
                    .view
                    .rows
                    .iter()
                    .find(|r| Some(r.item.id) == form.context.focus)
            {
                editor = editor
                    .child(caption(scope_name(&self.shown, r.item.home)).text_color(rgb(BLUE)))
                    .child(
                        div()
                            .text_size(px(18.))
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(r.item.title.clone()),
                    );
            }
            if form.command == "/slots" {
                for (n, id) in form.slots.iter().enumerate() {
                    if let Some(r) = self.shown.view.rows.iter().find(|r| r.item.id == *id) {
                        editor = editor.child(
                            row()
                                .flex_none()
                                .child(mono((n + 1).to_string()).text_color(rgb(BLUE)))
                                .child(div().flex_1().truncate().child(r.item.title.clone())),
                        );
                    }
                }
            }
            editor = editor.child(self.edit_form(form, width, cx));
            let remove = self.selected().and_then(|r| match form.command.as_str() {
                "/quick time" if r.item.block.is_some() => Some(("取消排期", "/quick unschedule")),
                "/quick due" if r.item.due.is_some() => Some(("清除截止日期", "/quick clear")),
                _ => None,
            });
            if let Some((label, cmd)) = remove {
                editor = editor.child(
                    control("clear-value")
                        .text_color(rgb(RED))
                        .child(label)
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if app.sending {
                                return;
                            }
                            if app
                                .form
                                .as_ref()
                                .is_none_or(|f| f.context != DraftContext::new(&app.shown))
                            {
                                app.error = Some("工作已变化，请重新选择。".into());
                                cx.notify();
                                return;
                            }
                            app.cancel_form(w, cx);
                            app.submit(cmd.into(), Source::Button, w, cx);
                        })),
                );
            }
            return panel.child(editor);
        }
        let Some(r) = self.selected() else {
            return panel.child(
                column()
                    .p_5()
                    .gap_3()
                    .child(title("未选择工作项").text_size(px(17.)))
                    .child(caption("在日程或工作项中选择一项，查看时间和前后依赖。")),
            );
        };
        let item = &r.item;
        let (label, color) = status(r);
        let writable = self.shown.can_write_work() && !self.nav.multi && item.status.is_active();
        let home = item.home;
        let mut name = row().flex_none().mt_3().items_start().child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(20.))
                .font_weight(FontWeight::BOLD)
                .child(item.title.clone()),
        );
        if writable {
            name = name.child(
                control("rename")
                    .child(icon(Icon::Edit, SKY))
                    .child(caption("编辑").text_color(rgb(SKY)))
                    .on_click(cx.listener(|app, _, w, cx| app.rename(w, cx))),
            );
        }
        let mut content = column()
            .id("inspector")
            .overflow_y_scroll()
            .flex_1()
            .p_5()
            .child(
                row()
                    .id("inspect-scope")
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(scope_dot(&self.shown, item.home))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(BLUE))
                            .child(self.shown.scope_path(home)),
                    )
                    .child(icon(Icon::Right, MUTED))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.room.home();
                        app.choose_scope(home, Page::Scopes, w, cx);
                    })),
            )
            .child(name);
        if r.yesterday || r.overdue || waiting(r) > 0 {
            let explanation = if waiting(r) > 0 {
                format!("还需完成 {} 项前置工作。", waiting(r))
            } else if r.yesterday {
                "昨日未完成，可重新安排到今天。".into()
            } else {
                format!(
                    "已超过截止日期 {} 天。",
                    (self.shown.view.date - item.due.unwrap()).num_days()
                )
            };
            content = content.child(caption(explanation).mt_2().text_color(rgb(AMBER)));
        }
        let mut properties = column()
            .flex_none()
            .mt_4()
            .mb_3()
            .child(property("状态", label, color));
        if let Some(block) = item.block {
            let start = block.start.with_timezone(&self.shown.zone);
            properties = properties.child(property("日期", start.format("%F").to_string(), TEXT));
        }
        let slot = item.block.map(|b| {
            format!(
                "{} · {}",
                time_label(&self.shown, b),
                minutes((b.end - b.start).num_minutes())
            )
        });
        let due = item.due.map(|date| date.to_string());
        for (task, name, value, empty) in [
            (Task::Schedule, "时段", slot, "安排时间"),
            (Task::Due, "截止", due, "设置截止日期"),
        ] {
            if writable {
                let color = if task == Task::Due && r.overdue {
                    RED
                } else if value.is_some() {
                    TEXT
                } else {
                    SKY
                };
                properties = properties.child(
                    row()
                        .id(name)
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(HOVER)))
                        .child(
                            property(name, value.unwrap_or_else(|| empty.into()), color).flex_1(),
                        )
                        .child(icon(Icon::Right, MUTED))
                        .on_click(cx.listener(move |app, _, w, cx| app.perform(task, w, cx))),
                );
            } else {
                properties =
                    properties.child(property(name, value.unwrap_or_else(|| "—".into()), MUTED));
            }
        }
        content = content.child(properties);
        let dates = self.shown.project_dates(home);
        if !dates.is_empty() {
            content = content
                .child(caption(format!("所属项目  {}", dates.trim_start_matches(" · "))).mb_3());
        }
        content = content.child(
            row()
                .flex_none()
                .border_t_1()
                .border_color(rgb(BORDER))
                .pt_3()
                .mb_1()
                .child(
                    caption(format!(
                        "前置  {}   /   后续  {}",
                        r.requires.len(),
                        r.dependents.len()
                    ))
                    .flex_1(),
                )
                .child(
                    control("show-graph")
                        .child(icon(Icon::Graph, BLUE))
                        .child(caption("关系图").text_color(rgb(BLUE)))
                        .on_click(cx.listener(|app, _, w, cx| app.set_mode(Mode::Graph, w, cx))),
                ),
        );
        for &dep in &r.requires {
            content = content.child(self.related(dep, "前置", cx));
        }
        if let Some(n) = r.outside_blockers.filter(|&n| n > 0) {
            content = content.child(caption(format!("另有 {n} 项范围外前置未完成")));
        }
        for &dep in &r.dependents {
            content = content.child(self.related(dep, "后续", cx));
        }
        if r.requires.is_empty() && r.dependents.is_empty() && waiting(r) == 0 {
            content = content.child(caption("没有前后依赖").mt_2());
        }
        if (self.nav.mode != Mode::Day || !navigation::scheduled(r, &self.shown))
            && let Some(b) = item.block
        {
            let date = b.start.with_timezone(&self.shown.zone).date_naive();
            let id = item.id;
            content = content.child(
                control("locate")
                    .mt_3()
                    .child(icon(Icon::Calendar, BLUE))
                    .child("在当日日程中定位")
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if app.sending || app.form.is_some() {
                            return;
                        }
                        app.remember();
                        app.nav.mode = Mode::Day;
                        app.nav.retain_selection = true;
                        app.select(id, cx);
                        app.nav.compact_details = false;
                        app.set_date(date, w, cx);
                    })),
            );
        }
        panel = panel.child(content);
        let mut actions = column()
            .flex_none()
            .p_4()
            .gap_2()
            .border_t_1()
            .border_color(rgb(BORDER));
        if writable {
            if r.ready {
                actions = actions.child(
                    control("complete")
                        .h(px(38.))
                        .bg(rgb(0x2b3536))
                        .child(icon(Icon::Check, MINT))
                        .child(div().text_color(rgb(MINT)).child("标为完成"))
                        .on_click(cx.listener(|app, _, w, cx| app.perform(Task::Done, w, cx))),
                );
            } else if let Some(&first) = r.blocked_by.first() {
                actions = actions.child(
                    control("jump-first")
                        .bg(rgb(0x3a3331))
                        .child(icon(Icon::Lock, AMBER))
                        .child(div().text_color(rgb(AMBER)).child("查看未完成的前置"))
                        .on_click(cx.listener(move |app, _, w, cx| app.follow(first, w, cx))),
                );
            } else {
                actions = actions.child(caption("完成前置工作后即可开始。").text_color(rgb(AMBER)));
            }
        } else if !item.status.is_active() {
            actions = actions.child(
                row()
                    .child(icon(Icon::Check, MINT))
                    .child(caption("已完成").text_color(rgb(MINT))),
            );
        }
        if self.nav.multi {
            panel
        } else {
            panel.child(actions)
        }
    }
}
