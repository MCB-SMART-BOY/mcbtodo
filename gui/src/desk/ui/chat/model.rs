//! Configure the device's local inference service without putting settings
//! or the address in the conversation, the Scope or the shared plan.
use super::*;

pub(in crate::desk) struct ModelSettings {
    name: &'static str,
    endpoint: Entity<InputState>,
    model: Entity<InputState>,
    lookup: Option<gpui_kit::Task<()>>,
    choices: Vec<String>,
}

impl Workbench {
    pub(super) fn configure_model(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending {
            return;
        }
        let (url, model) = self
            .shown
            .local_model(name)
            .unwrap_or_else(|| ("http://127.0.0.1:1234/v1".into(), String::new()));
        let endpoint =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:1234/v1"));
        let model_id =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入本机服务中显示的模型 ID"));
        for (entry, value) in [(&endpoint, url), (&model_id, model)] {
            entry.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.subscribe_in(&endpoint, window, |app, _, event: &InputEvent, w, cx| {
            let Some(settings) = &mut app.chat_model else {
                return;
            };
            match event {
                InputEvent::PressEnter { .. } => app.find_models(w, cx),
                InputEvent::Change => {
                    settings.lookup = None;
                    settings.choices.clear();
                    app.error = None;
                    cx.notify();
                }
                _ => {}
            }
        })
        .detach();
        cx.subscribe_in(&model_id, window, |app, _, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                app.save_model(w, cx);
            }
        })
        .detach();
        endpoint.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.chat_choices = None;
        self.chat_rename = None;
        self.error = None;
        self.chat_model = Some(ModelSettings {
            name,
            endpoint,
            model: model_id,
            lookup: None,
            choices: vec![],
        });
        cx.notify();
    }

    fn find_models(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.chat_model else {
            return;
        };
        if settings.lookup.is_some() {
            return;
        }
        let endpoint = settings.endpoint.read(cx).value().to_string();
        let original = settings.model.read(cx).value().to_string();
        settings.choices.clear();
        self.error = None;
        // Closing the form or changing the address drops the task. A late
        // response cannot update a different provider or overwrite new input.
        settings.lookup = Some(cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move { Desk::available_models(&endpoint) })
                .await;
            let _ = this.update_in(cx, |app, w, cx| {
                let Some(settings) = &mut app.chat_model else {
                    return;
                };
                settings.lookup = None;
                match result {
                    Ok(ids) => {
                        if let [id] = ids.as_slice()
                            && settings.model.read(cx).value().as_str() == original
                        {
                            settings
                                .model
                                .update(cx, |s, cx| s.set_value(id.clone(), w, cx));
                        }
                        settings.choices = ids;
                    }
                    Err(error) => app.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_model(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.chat_model else {
            return;
        };
        let name = settings.name;
        if self.sending {
            return;
        }
        let endpoint = settings.endpoint.read(cx).value();
        let model = settings.model.read(cx).value();
        if let Err(error) = self
            .shown
            .set_local_model(name, endpoint.trim(), model.trim())
        {
            self.error = Some(error.to_string());
            cx.notify();
            return;
        }
        self.dismiss_chat_controls(w, cx);
        // Refresh the selected profile even when the provider name did not change.
        self.submit(format!("/agent {name}"), Source::Button, w, cx);
    }

    pub(super) fn model_settings(&self, settings: &ModelSettings, cx: &mut Context<Self>) -> Div {
        let name = settings.name;
        let provider = agent_label(name);
        let protocol = if name == "codex" {
            "Responses"
        } else {
            "Chat Completions"
        };
        let mut card = column()
            .w_full()
            .max_w(px(520.))
            .flex_none()
            .gap_3()
            .rounded_lg()
            .p_4()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .child(
                row()
                    .child(icon(Icon::Command, SKY))
                    .child(title(format!("{provider} 的本机模型")).text_size(px(21.))),
            )
            .child(
                caption(format!(
                    "先启动兼容 {protocol} 的本机模型服务。保存设置不会发送现有草稿。"
                ))
                .line_height(px(21.)),
            );
        let field = |entry: &Entity<InputState>, label: &'static str, index| {
            Input::new(entry)
                .aria_label(label)
                .tab_index(index)
                .w_full()
                .h(px(39.))
                .bg(rgb(BG))
        };
        let find = if settings.lookup.is_some() {
            "查找中…"
        } else {
            "查找模型"
        };
        card = card
            .child(
                column()
                    .flex_none()
                    .gap_1()
                    .child(section("本机服务地址"))
                    .child(
                        row()
                            .child(div().min_w_0().flex_1().child(field(
                                &settings.endpoint,
                                "本机服务地址",
                                0,
                            )))
                            .child(
                                outline("find-model")
                                    .h(px(36.))
                                    .text_color(rgb(SKY))
                                    .child(find)
                                    .on_click(cx.listener(|app, _, w, cx| app.find_models(w, cx))),
                            ),
                    ),
            )
            .child(
                column()
                    .flex_none()
                    .gap_1()
                    .child(section("模型 ID"))
                    .child(field(&settings.model, "模型 ID", 1)),
            );
        if !settings.choices.is_empty() {
            let mut list = column()
                .id("models")
                .flex_none()
                .max_h(px(126.))
                .overflow_y_scroll();
            for (index, id) in settings.choices.iter().enumerate() {
                let selected = id.as_str() == settings.model.read(cx).value().as_str();
                let value = id.clone();
                list = list.child(
                    control(("select-model", index))
                        .h(px(34.))
                        .justify_start()
                        .child(icon(
                            if selected { Icon::Check } else { Icon::Right },
                            if selected { MINT } else { SKY },
                        ))
                        .child(div().flex_1().truncate().child(id.clone()))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if let Some(settings) = &app.chat_model {
                                settings
                                    .model
                                    .update(cx, |s, cx| s.set_value(value.clone(), w, cx));
                                app.error = None;
                                cx.notify();
                            }
                        })),
                );
            }
            card = card.child(list);
        }
        if let Some(error) = self.feedback() {
            card = card.child(error);
        }
        card = card
            .child(
                caption(format!(
                    "本机程序 /usr/bin/{name}。模型服务在本机，工具仍可能联网。"
                ))
                .line_height(px(21.)),
            )
            .child(
                row()
                    .justify_end()
                    .child(
                        outline("model-cancel")
                            .px_3()
                            .h(px(36.))
                            .child("取消")
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.dismiss_chat_controls(w, cx);
                            })),
                    )
                    .child(
                        primary(button("model-save", "保存并选用"))
                            .h(px(36.))
                            .on_click(cx.listener(|app, _, w, cx| app.save_model(w, cx))),
                    ),
            );
        column().min_h_0().flex_1().child(
            column()
                .id("model-settings")
                .flex_1()
                .overflow_y_scroll()
                .items_center()
                .p_3()
                .child(div().flex_1())
                .child(card)
                .child(div().flex_1()),
        )
    }
}
