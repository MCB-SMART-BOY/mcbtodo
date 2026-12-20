//! The inspector follows selection, including navigation through dependencies.
use super::*;
use agenda::{scope_name, state, time_label, waiting};
use chrome::{control, minutes};
use mcbtodo_client::model::workspace::RelationKind;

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
        ("已完成", colors().mint)
    } else if r.ready {
        ("可开始", colors().blue)
    } else {
        ("等待前置", colors().amber)
    }
}
pub(super) fn inspector_panel(label: &'static str, width: f32, cx: &mut Context<Workbench>) -> Div {
    column()
        .flex_none()
        .w(px(width))
        .border_l_1()
        .border_color(rgb(colors().border))
        .bg(rgb(colors().panel))
        .child(
            row()
                .flex_none()
                .px_5()
                .h(px(48.))
                .child(caption(label).font_weight(FontWeight::SEMIBOLD).flex_1())
                .child(
                    control("hide")
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("收起详情").build(w, cx)
                        })
                        .child(icon(Icon::Close, colors().muted))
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
        self.nav.compact_details = w.viewport_size().width < px(layout::SPLIT);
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
        if self.page == Page::Scopes && self.room.is_journal() {
            self.panels.journal_work = Some(id);
            return;
        }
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
                .hover(|s| s.bg(rgb(colors().hover)).text_color(rgb(colors().text)))
                .child(state(r))
                .child(caption(kind))
                .child(div().truncate().flex_1().child(r.item.title.clone()))
                .child(icon(Icon::Right, colors().muted))
                .on_click(cx.listener(move |app, _, w, cx| app.follow(id, w, cx))),
        )
    }
    // Only names and revisions exposed by the current authorized inventory.
    // Keep the work id in the lookup so stale links can't open another selection.
    fn source_notes(&self, work: Id) -> impl Iterator<Item = (Id, Id, String)> + '_ {
        self.room
            .visible_env(&self.shown)
            .into_iter()
            .flat_map(move |env| {
                env.relations
                    .iter()
                    .filter(move |link| link.source == work && link.kind == RelationKind::Describes)
                    .filter_map(move |link| {
                        let r = env.resources.iter().find(|r| r.id == link.target)?;
                        let name = env
                            .labels
                            .get(&r.id)
                            .cloned()
                            .unwrap_or_else(|| "查看说明".into());
                        Some((r.id, r.revision, name))
                    })
            })
    }
    pub(super) fn inspector(&self, width: f32, cx: &mut Context<Self>) -> Div {
        if self.form.is_none()
            && let Some(panel) = self.calendar_inspector(width, cx)
        {
            return panel;
        }
        let panel = inspector_panel(
            if self.form.as_ref().is_some_and(|f| f.kind == FormKind::Add) {
                "新建工作"
            } else {
                "工作项"
            },
            width,
            cx,
        );
        if let Some(form) = &self.form {
            let mut editor = column()
                .id("editor")
                .overflow_y_scroll()
                .flex_1()
                .px_5()
                .pb_5()
                .gap_3();
            if form.kind != FormKind::Add
                && form.kind != FormKind::Slots
                && form.kind != FormKind::Rename
                && let Some(r) = self
                    .shown
                    .view
                    .rows
                    .iter()
                    .find(|r| Some(r.item.id) == form.context.focus)
            {
                editor = editor
                    .child(caption(scope_name(&self.shown, r.item.home)).truncate())
                    .child(
                        div()
                            .text_size(px(18.))
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(r.item.title.clone()),
                    );
            }
            if form.kind == FormKind::Slots {
                for (n, id) in form.slots.iter().enumerate() {
                    if let Some(r) = self.shown.view.rows.iter().find(|r| r.item.id == *id) {
                        editor = editor.child(
                            row()
                                .flex_none()
                                .child(mono((n + 1).to_string()).text_color(rgb(colors().blue)))
                                .child(div().flex_1().truncate().child(r.item.title.clone())),
                        );
                    }
                }
            }
            editor = editor.child(self.edit_form(form, width, cx));
            let remove = self.selected().and_then(|r| match form.kind {
                FormKind::Schedule if r.item.block.is_some() => {
                    Some(("取消排期", DeskAction::Unschedule))
                }
                FormKind::Due if r.item.due.is_some() => {
                    Some(("清除截止日期", DeskAction::Due(None)))
                }
                _ => None,
            });
            if let Some((label, cmd)) = remove {
                editor = editor.child(
                    control("clear-value")
                        .text_color(rgb(colors().red))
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
                            app.submit(Source::Button(cmd.clone()), w, cx);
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
        let writable = self.enabled(Task::Rename);
        let home = item.home;
        let mut name = row().flex_none().items_start();
        if self.enabled(Task::Done) && !self.shown.confirm {
            let id = item.id;
            let seen = Observation::capture(&self.shown);
            name = name.child(
                row()
                    .id("complete")
                    .size(px(28.))
                    .justify_center()
                    .flex_none()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("标为完成").build(w, cx)
                    })
                    .child(state(r))
                    .on_click(
                        cx.listener(move |app, event: &gpui_kit::ClickEvent, w, cx| {
                            if event.click_count() <= 1
                                && app.shown.focus == Some(id)
                                && seen == Observation::capture(&app.shown)
                                && !app.shown.confirm
                            {
                                app.perform(Task::Done, w, cx);
                            }
                        }),
                    ),
            );
        } else {
            name = name.child(
                row()
                    .size(px(28.))
                    .justify_center()
                    .flex_none()
                    .child(state(r)),
            );
        }
        name = name.child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(item.title.clone()),
        );
        if writable {
            name = name.child(
                control("rename")
                    .child(icon(Icon::Edit, colors().muted))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("编辑标题").build(w, cx)
                    })
                    .on_click(cx.listener(|app, _, w, cx| app.perform(Task::Rename, w, cx))),
            );
        }
        let mut content = column()
            .id("inspector")
            .overflow_y_scroll()
            .flex_1()
            .px_5()
            .pb_5()
            .child(name)
            .child(
                row()
                    .id("inspect-scope")
                    .mt_3()
                    .min_h(px(36.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(caption("范围").w(px(48.)))
                    .child(div().flex_1().truncate().child(self.shown.scope_path(home)))
                    .child(icon(Icon::Right, colors().muted))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.room.home();
                        app.choose_scope(home, Page::Scopes, w, cx);
                    })),
            );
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
            content = content.child(caption(explanation).mt_2().text_color(rgb(colors().amber)));
        }
        let mut properties = column().flex_none().mb_3();
        if let Some(block) = item.block {
            let start = block.start.with_timezone(&self.shown.zone);
            properties = properties.child(property(
                "日期",
                start.format("%F").to_string(),
                colors().text,
            ));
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
                    colors().red
                } else if value.is_some() {
                    colors().text
                } else {
                    colors().sky
                };
                properties = properties.child(
                    row()
                        .id(name)
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(colors().hover)))
                        .child(
                            property(name, value.unwrap_or_else(|| empty.into()), color).flex_1(),
                        )
                        .child(icon(Icon::Right, colors().muted))
                        .on_click(cx.listener(move |app, _, w, cx| app.perform(task, w, cx))),
                );
            } else {
                properties = properties.child(property(
                    name,
                    value.unwrap_or_else(|| "—".into()),
                    colors().muted,
                ));
            }
        }
        for (id, revision, label) in self.source_notes(item.id) {
            let work = item.id;
            properties = properties.child(
                row()
                    .id(format!("source-{id}"))
                    .min_h(px(36.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(caption("说明").w(px(48.)))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(colors().blue))
                            .child(label),
                    )
                    .child(icon(Icon::Right, colors().muted))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if app.shown.focus == Some(work)
                            && app.form.is_none()
                            && !app.shown.confirm
                            && app.offline.is_none()
                            && app
                                .source_notes(work)
                                .any(|(i, rev, _)| i == id && rev == revision)
                        {
                            app.read_object(id, w, cx);
                        }
                    })),
            );
        }
        content = content.child(properties);
        if let Some(project) = self
            .shown
            .scopes
            .iter()
            .find(|s| s.id == home)
            .and_then(|s| s.project)
        {
            let mut dates = column().flex_none().gap_1().mb_3();
            let year = self.shown.view.date.year();
            let brief = |date: chrono::NaiveDate| {
                date.format(if date.year() == year {
                    "%-m 月 %-d 日"
                } else {
                    "%F"
                })
                .to_string()
            };
            if let Some(span) = project.active {
                dates = dates.child(caption(format!(
                    "项目周期    {} 至 {}",
                    brief(span.start()),
                    brief(span.through())
                )));
            }
            if let Some(due) = project.due {
                dates = dates.child(caption(format!("项目截止    {}", brief(due))));
            }
            content = content.child(dates);
        }
        if !r.requires.is_empty() || !r.dependents.is_empty() || waiting(r) > 0 {
            content = content.child(
                row()
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(colors().border))
                    .pt_3()
                    .mb_1()
                    .child(caption("依赖").flex_1())
                    .child(
                        control("show-graph")
                            .child(icon(Icon::Graph, colors().blue))
                            .child(caption("关系图").text_color(rgb(colors().blue)))
                            .on_click(
                                cx.listener(|app, _, w, cx| app.set_mode(Mode::Graph, w, cx)),
                            ),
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
        }
        if (self.page != Page::Board
            || self.nav.mode != Mode::Day
            || !navigation::scheduled(r, &self.shown))
            && let Some(b) = item.block
        {
            let date = b.start.with_timezone(&self.shown.zone).date_naive();
            let id = item.id;
            content = content.child(
                control("locate")
                    .mt_3()
                    .child(icon(Icon::Calendar, colors().blue))
                    .child("在当日日程中定位")
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if app.sending || app.form.is_some() {
                            return;
                        }
                        app.remember();
                        app.set_mode(Mode::Day, w, cx);
                        if app.page != Page::Board {
                            return;
                        }
                        app.nav.retain_selection = true;
                        app.select(id, cx);
                        app.nav.compact_details = false;
                        app.set_date(date, w, cx);
                    })),
            );
        }
        panel.child(content)
    }
}
