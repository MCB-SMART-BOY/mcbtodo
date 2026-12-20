use super::*;

impl Workbench {
    pub(in super::super) fn test_button(
        &self,
        form: &Connection,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = if form.lookup.is_some() {
            "检测中…"
        } else if form.local_probe() {
            "测试连接"
        } else {
            "核对配置"
        };
        let hint = if form.local_probe() {
            "读取本机服务的 /models 列表，不发送提问或密钥"
        } else {
            "检查原程序配置是否可用，不访问远程服务"
        };
        outline("test-service")
            .h(px(36.))
            .text_color(rgb(colors().sky))
            .child(label)
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(hint).build(w, cx))
            .on_click(cx.listener(|app, _, w, cx| app.test_connection(w, cx)))
    }

    pub(in super::super) fn local_fields(&self, form: &Connection, cx: &mut Context<Self>) -> Div {
        let protocol = if form.provider.name == "codex" {
            "Responses"
        } else {
            "Chat Completions"
        };
        let editor = &form.editor;
        let mut card = column().flex_none().gap_2();
        let selected = editor.original.as_ref().map(|s| s.id);
        let mut heading = row()
            .child(section("本机服务").flex_1())
            .child(caption(protocol).truncate());
        if selected.is_some() {
            heading = heading.child(
                control("add-service")
                    .child(icon(Icon::Plus, colors().sky))
                    .child("新增")
                    .on_click(cx.listener(|app, _, w, cx| app.switch_service(None, w, cx))),
            );
        }
        card = card.child(heading);
        if !form.provider.services.is_empty() {
            let mut list = column()
                .id("service-list")
                .flex_none()
                .max_h(px(108.))
                .overflow_y_scroll();
            for (index, service) in form.provider.services.iter().enumerate() {
                let chosen = Some(service.id) == selected;
                let next = service.clone();
                let hint = format!("{} · {}\n{}", service.name, service.model, service.endpoint);
                list = list.child(
                    control(("open-service", index))
                        .justify_start()
                        .h(px(36.))
                        .when(chosen, |s| {
                            s.bg(rgb(colors().select)).text_color(rgb(colors().text))
                        })
                        .child(icon(
                            if chosen { Icon::Check } else { Icon::Model },
                            if chosen { colors().sky } else { colors().muted },
                        ))
                        .child(div().max_w(px(160.)).truncate().child(service.name.clone()))
                        .child(caption(service.model.clone()).flex_1().truncate())
                        .children(service.default.then(|| caption("本机默认")))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if !chosen {
                                app.switch_service(Some(next.clone()), w, cx);
                            }
                        })),
                );
            }
            card = card.child(list);
        }
        let input = |entry: &Entity<InputState>, label: &'static str, tab| {
            Input::new(entry)
                .aria_label(label)
                .tab_index(tab)
                .w_full()
                .h(px(38.))
                .bg(rgb(colors().bg))
        };
        card = card
            .child(section(if selected.is_some() {
                "服务名称"
            } else {
                "新服务名称"
            }))
            .child(input(&editor.name, "服务名称", 0))
            .child(section("服务地址"))
            .child(
                row()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(input(&editor.endpoint, "服务地址", 1)),
                    )
                    .child(self.test_button(form, cx)),
            )
            .child(section("模型 ID"))
            .child(input(&editor.model, "模型 ID", 2));
        if !form.choices.is_empty() {
            let value = editor.model.read(cx).value();
            let choice = form.choices.iter().position(|id| id == value.as_str());
            card = card.child(self.model_list(&form.choices, choice, false, form, cx));
        }
        if form
            .editor
            .original
            .as_ref()
            .is_some_and(|saved| saved.endpoint != editor.values(cx).1)
        {
            card = card.child(
                caption("保存新地址后，已使用该服务的会话需要重新选择。")
                    .text_color(rgb(colors().amber)),
            );
        }
        let mut actions = row().child(caption("仅保存在本机。").flex_1().truncate());
        if selected.is_some() {
            actions = actions.child(
                control("delete-service")
                    .text_color(rgb(colors().red))
                    .child("删除")
                    .on_click(cx.listener(|app, _, _, cx| {
                        if let Some(form) = app.connection_mut() {
                            form.reset_status();
                            form.editor.confirmation = Some(Confirmation::Delete);
                            cx.notify();
                        }
                    })),
            );
        }
        if form.lookup.is_none() && (editor.dirty(cx) || selected.is_none()) {
            actions = actions.child(
                outline("save-service")
                    .child(if selected.is_some() {
                        "保存修改"
                    } else {
                        "保存服务"
                    })
                    .on_click(cx.listener(|app, _, w, cx| app.save_local_service(w, cx))),
            );
        }
        card.child(actions)
    }

    pub(in super::super) fn connection_footer(
        &self,
        form: &Connection,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut footer = column()
            .flex_none()
            .border_t_1()
            .border_color(rgb(colors().border))
            .px_4()
            .py(px(if short { 8. } else { 16. }))
            .gap_2();
        if let Some(confirm) = &form.editor.confirmation {
            let (question, action) = match confirm {
                Confirmation::Delete => ("删除此服务后，使用它的会话需重新选择。", "确认删除"),
                Confirmation::Replace(_) => ("切换服务会丢弃尚未保存的修改。", "放弃修改"),
            };
            return footer.child(caption(question).line_height(px(21.))).child(
                row()
                    .justify_end()
                    .child(outline("keep-service").child("取消").on_click(cx.listener(
                        |app, _, _, cx| {
                            if let Some(form) = app.connection_mut() {
                                form.editor.confirmation = None;
                                cx.notify();
                            }
                        },
                    )))
                    .child(
                        button("confirm-service", action)
                            .text_color(rgb(colors().red))
                            .on_click(
                                cx.listener(|app, _, w, cx| app.confirm_service_action(w, cx)),
                            ),
                    ),
            );
        }
        let ready = !self.sending && self.offline.is_none() && form.selection(cx).is_some();
        let saved = form.personal || (form.editor.original.is_some() && !form.editor.dirty(cx));
        let (text, ink) = if let Some(message) = &form.problem {
            (message.as_str(), colors().red)
        } else if let Some(status) = &form.status {
            (status.as_str(), colors().sky)
        } else if form.lookup.is_some() {
            ("正在读取模型信息…", colors().muted)
        } else if ready && !saved {
            ("可仅用于当前会话，保存服务后可设为默认。", colors().muted)
        } else if ready {
            (
                "默认连接仅对当前用户在此工作区生效。切换不会发送草稿。",
                colors().muted,
            )
        } else {
            ("", colors().muted)
        };
        if !text.is_empty() {
            footer = footer.child(caption(text).line_height(px(21.)).text_color(rgb(ink)));
        }
        let mut actions = row();
        if ready && saved {
            actions = actions.child(
                control("default-connection")
                    .child(if form.is_default() {
                        "取消默认"
                    } else {
                        "设为默认"
                    })
                    .text_color(rgb(colors().sky))
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_default_connection(cx))),
            );
        }
        actions = actions.child(div().flex_1()).child(
            outline("model-cancel")
                .h(px(36.))
                .px_3()
                .child("返回")
                .on_click(cx.listener(|app, _, w, cx| app.close_settings(w, cx))),
        );
        if ready {
            actions = actions.child(
                primary(button(
                    "model-use",
                    format!("使用 {}", agent_label(form.provider.name)),
                ))
                .h(px(36.))
                .on_click(cx.listener(|app, _, w, cx| app.use_model(w, cx))),
            );
        }
        footer.child(actions)
    }
}
