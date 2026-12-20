//! The frame owns the layout. Opening a pane never issues a business command.
use super::*;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;

impl Workbench {
    pub(super) fn lost_access(&self) -> bool {
        self.read_denied
    }

    pub(super) fn connection_banner(&self, cx: &mut Context<Self>) -> Div {
        let (hint, action) = if self.lost_access() {
            (
                "此会话已无权读取当前范围。请联系所有者核对授权或重新取得会话。",
                "重新核对  F5",
            )
        } else {
            ("连接已中断，保留上次内容和未发送的输入。", "重新连接  F5")
        };
        row()
            .px_4()
            .py_1()
            .flex_none()
            .flex_wrap()
            .child(caption(hint))
            .child(
                button("reconnect", action)
                    .on_click(cx.listener(|app, _, w, cx| app.reconnect(w, cx))),
            )
    }

    fn receipt_banner(&self, cx: &mut Context<Self>) -> Div {
        let hint = "正在核对上次操作的回执，请勿重复提交。";
        let panel = row().px_4().py_1().flex_wrap().flex_none();
        let Some(pending) = self
            .shown
            .pending_completion()
            .filter(|_| !self.sending && self.offline.is_none())
        else {
            return panel.child(caption(hint));
        };
        let checking = self.checking == Some(pending);
        let mut panel = panel.child(caption(if checking {
            "原请求仍可能生效。请先核对工作状态，停止查询不会撤回操作。"
        } else {
            hint
        }));
        if checking {
            panel = panel.child(button("keep-checking", "继续查询").on_click(cx.listener(
                |app, _, _, cx| {
                    app.checking = None;
                    cx.notify();
                },
            )));
        }
        panel.child(
            button(
                "check-receipt",
                if checking {
                    "已核对，停止查询"
                } else {
                    "手动核对"
                },
            )
            .on_click(cx.listener(move |app, e: &gpui_kit::ClickEvent, w, cx| {
                if e.click_count() <= 1 && (app.checking == Some(pending)) == checking {
                    app.check_receipt(pending, w, cx);
                }
            })),
        )
    }

    pub(super) fn surface(
        &mut self,
        width: f32,
        height: f32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let height = (height - HEADER_HEIGHT).max(120.);
        let mut surface = column().flex_1().overflow_hidden();
        if self.offline.is_some() {
            surface = surface.child(self.connection_banner(cx));
        }
        if self.shown.completion_needs_refresh() {
            let note = self
                .shown
                .completion_notice()
                .unwrap_or("正在重新读取工作台。");
            surface = surface.child(row().px_4().py_1().flex_none().child(caption(note)));
        } else if self.shown.pending_completion().is_some() {
            surface = surface.child(self.receipt_banner(cx));
        } else if self.page == Page::Chat
            && let Some(note) = self.notice.as_deref()
            && Some(note) == self.shown.completion_notice()
        {
            surface = surface.child(row().px_4().py_1().flex_none().child(caption(note)));
        }
        if self.page == Page::Chat {
            return surface.child(self.dialogue(width, height, cx));
        }
        let panes = self.panes(width);
        if !panes.drawer {
            self.panels.drawer = false;
        }
        let mut content = row()
            .gap_0()
            .items_stretch()
            .min_h_0()
            .flex_1()
            .overflow_hidden();
        if panes.rail > 0. && !panes.drawer {
            content = content.child(self.scope_rail(panes.rail, cx))
        }
        if panes.center > 0. {
            if self.page == Page::Scopes {
                self.fit_sets(panes.center);
                // Keep the bottom corners outside the hit area of scrolling text,
                // including checkboxes in a short window.
                let inset = if panes.center < 890. { 42. } else { 0. };
                content = content.child(column().flex_1().pb(px(inset)).child(self.scopes(
                    panes.center,
                    height - inset,
                    cx,
                )));
            } else {
                content = content.child(self.board_content(panes.center, height, cx));
            }
        }
        if self.page == Page::Review {
            content = content.child(self.review_panel(panes.right, height, w, cx))
        } else if panes.inspector {
            content = content.child(self.details_panel(panes.right, panes.center > 0., cx))
        }
        surface = surface.child(content);
        if self.page != Page::Review
            && (self.error.is_some() || self.offline.is_some())
            && let Some(note) = self.feedback()
        {
            surface = surface.child(note.mx_12())
        }
        surface
    }

    fn scope_rail(&self, width: f32, cx: &mut Context<Self>) -> Div {
        // The resident already returns visible scopes in tree order. The
        // menu's pending keyboard cursor must never select a row in this tree.
        let list = uniform_list(
            "scope-tree",
            self.shown.scopes.len(),
            cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let scope = app.shown.scopes.get(i)?;
                        let id = scope.id;
                        let selected = id == app.shown.scope;
                        let ink = if selected {
                            colors().blue
                        } else {
                            colors().subtle
                        };
                        let mut indent = 0.;
                        let mut parent = scope.home;
                        for ancestor in app.shown.scopes[..i].iter().rev() {
                            if parent.is_none() || indent >= 66. {
                                break;
                            }
                            if parent == Some(ancestor.id) {
                                indent += 17.;
                                parent = ancestor.home;
                            }
                        }
                        let mut entry = row()
                            .id(("tree-scope", i))
                            .cursor_pointer()
                            .w_full()
                            .h(px(35.))
                            .pl(px(10. + indent))
                            .pr_2()
                            .rounded_md()
                            .gap_2()
                            .hover(|s| s.bg(rgb(colors().hover)))
                            .text_color(rgb(ink))
                            .when(selected, |s| {
                                s.bg(rgb(colors().select)).font_weight(FontWeight::MEDIUM)
                            })
                            .child(icon(
                                if scope.home.is_none() {
                                    Icon::Scope
                                } else {
                                    Icon::Folder
                                },
                                if selected { ink } else { colors().muted },
                            ))
                            .child(div().flex_1().truncate().child(scope.name.clone()))
                            .on_click(cx.listener(move |app, _, w, cx| {
                                if app.room.editing() {
                                    app.error = Some("请先保存正文，或按 Esc 取消编辑。".into());
                                    cx.notify();
                                    return;
                                }
                                app.panels.drawer = false;
                                app.pick_scope(id, w, cx);
                            }));
                        if !selected && app.has_draft(id) {
                            entry = entry.child(caption("草稿").text_color(rgb(colors().amber)));
                        }
                        Some(div().px_2().h(px(38.)).child(entry))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.panels.tree)
        .flex_1();
        column()
            .w(px(width))
            .flex_none()
            .bg(rgb(colors().panel))
            .border_r_1()
            .border_color(rgb(colors().border))
            .child(
                row()
                    .px_4()
                    .mt_4()
                    .mb_2()
                    .justify_between()
                    .child(caption("工作范围"))
                    .child(
                        control("manage-docs")
                            .px_1()
                            .h(px(26.))
                            .child(icon(Icon::Book, colors().muted))
                            .tooltip(|w, cx| Tooltip::new("目录与资源    Ctrl S").build(w, cx))
                            .on_click(cx.listener(|app, _, w, cx| app.manage_scopes(w, cx))),
                    ),
            )
            .child(list)
            .pb(px(45.))
    }

    fn corner(&self, left: bool, width: f32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.page == Page::Chat;
        let (active, name) = if chat {
            (
                self.chat_panel(left, width),
                if left {
                    "会话列表"
                } else {
                    "会话上下文"
                },
            )
        } else if left {
            (self.panes(width).rail > 0., "工作范围")
        } else if self.page == Page::Review {
            (true, "审阅")
        } else {
            if self.first_work()
                || (self.page == Page::Scopes
                    && (!self.room.is_journal()
                        || self.room.editing()
                        || self.selected().is_none() && self.form.is_none()))
            {
                return None;
            }
            (
                self.panes(width).inspector,
                if self.form.is_some() {
                    "编辑面板"
                } else {
                    "工作详情"
                },
            )
        };
        let tip = format!("{}{}", if active { "收起" } else { "展开" }, name);
        let ink = if active {
            colors().blue
        } else {
            colors().muted
        };
        let glyph = if left { Icon::Sidebar } else { Icon::Pane };
        Some(
            control(if left { "toggle-left" } else { "toggle-right" })
                .absolute()
                .bottom_0()
                .occlude()
                .h(px(42.))
                .w(px(46.))
                .bg(rgb(if active { colors().panel } else { colors().bg }))
                .px_0()
                .when(left, |b| b.left_0())
                .when(!left, |b| b.right_0())
                .child(icon(glyph, ink))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |app, _, w, cx| {
                    cx.stop_propagation();
                    if app.page == Page::Chat {
                        app.toggle_chat_panel(left, w, cx)
                    } else if left {
                        if let Err(e) = app.panels.toggle(w.viewport_size().width.to_f64() as f32) {
                            app.error = Some(format!("未能记住侧栏偏好。{e}"));
                        }
                        cx.notify()
                    } else if app.page == Page::Review {
                        if app.form.is_none() {
                            app.close_review(w, cx)
                        } else {
                            app.error = Some("请先保存或取消编辑。".into());
                            cx.notify()
                        }
                    } else {
                        app.panels.drawer = false;
                        app.details(w, cx);
                    }
                })),
        )
    }

    pub(super) fn notice_bar(&self, width: f32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if matches!(self.page, Page::Chat | Page::Review)
            || self.error.is_some()
            || self.offline.is_some()
        {
            return None;
        }
        let note = self.notice.as_ref().filter(|s| !s.is_empty())?;
        let action = self.recent_edit.as_ref().and_then(|(text, seq, _)| {
            if text != note || *seq != self.shown.view.cursor.seq {
                return None;
            }
            [Task::Redo, Task::Undo]
                .into_iter()
                .find(|&task| self.enabled(task))
        });
        let space = if action.is_some() { 94. } else { 26. };
        let full = note.clone();
        let mut feedback = row()
            .id("feedback")
            .occlude()
            .gap_2()
            .px_3()
            .py_1()
            .rounded_lg()
            .bg(rgb(colors().text))
            .text_size(px(13.))
            .text_color(rgb(colors().bg))
            .child(
                div()
                    .id("feedback-label")
                    .min_w_0()
                    .truncate()
                    .max_w(px((width - space).clamp(55., 580.)))
                    .child(note.clone())
                    .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx)),
            );
        if let Some(action) = action {
            let tip = action.label(&self.shown);
            feedback = feedback.child(
                clickable("last-edit")
                    .px_2()
                    .text_color(rgb(colors().bg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|s| s.bg(rgb(colors().subtle)).text_color(rgb(colors().bg)))
                    .child(action.info().0)
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |app, _, w, cx| app.perform(action, w, cx))),
            );
        }
        Some(feedback)
    }

    pub(super) fn decorate(&self, mut root: Div, width: f32, cx: &mut Context<Self>) -> Div {
        if !self.day_inline_notice()
            && let Some(feedback) = self.notice_bar(width - 102., cx)
        {
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(9.))
                    .left(px(51.))
                    .right(px(51.))
                    .justify_center()
                    .child(feedback),
            );
        }
        let panes = self.panes(width);
        if panes.drawer && self.page != Page::Chat {
            root = root.child(
                div()
                    .absolute()
                    .top(px(HEADER_HEIGHT))
                    .occlude()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .child(self.scope_rail(panes.rail, cx).shadow_lg())
                    .child(
                        div()
                            .id("close-tree")
                            .flex_1()
                            .bg(gpui_kit::rgba(colors().scrim))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.panels.drawer = false;
                                cx.notify()
                            })),
                    ),
            );
        }
        for left in [true, false] {
            if !left && panes.drawer && self.page != Page::Chat {
                continue;
            }
            if let Some(b) = self.corner(left, width, cx) {
                root = root.child(b)
            }
        }
        root
    }

    fn journal_target(&mut self, id: Id, cx: &mut Context<Self>) -> bool {
        if self.sending
            || self.form.is_some()
            || self.room.editing()
            || self.page != Page::Scopes
            || !self.room.is_journal()
        {
            return false;
        }
        if !self.shown.view.rows.iter().any(|r| r.item.id == id) {
            self.notice = Some("这项工作不在当前视图，重新打开所属范围后再操作。".into());
            cx.notify();
            return false;
        }
        self.nav.clear_marks();
        self.select(id, cx);
        true
    }
    pub(super) fn inspect_journal_work(&mut self, id: Id, _w: &mut Window, cx: &mut Context<Self>) {
        if self.journal_target(id, cx) {
            self.panels.journal_work = Some(id)
        }
    }
    pub(super) fn toggle_journal_work(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.journal_target(id, cx) {
            if self.enabled(Task::Done) {
                self.perform(Task::Done, w, cx)
            } else {
                self.panels.journal_work = Some(id)
            }
        }
    }
    pub(super) fn schedule_journal_work(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.journal_target(id, cx) {
            self.panels.journal_work = Some(id);
            self.perform(Task::Schedule, w, cx)
        }
    }
}
