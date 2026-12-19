//! Device-only connection inspector. Discovery is explicit and never dispatches a prompt.
use super::*;
use composer::NATIVE;

struct Provider {
    name: &'static str,
    program_error: Option<String>,
    account: Result<String, String>,
    local: Option<(String, String)>,
    personal: bool,
}

impl Provider {
    fn probe(desk: &Desk, name: &'static str) -> Self {
        let program_error = desk.native_program(name).err().map(|e| e.to_string());
        let account = match &program_error {
            None => desk.existing_model(name).map_err(|e| e.to_string()),
            Some(error) => Err(error.clone()),
        };
        Self {
            name,
            program_error,
            account,
            local: desk.local_model(name),
            personal: desk.uses_existing(name),
        }
    }

    fn status(&self) -> (&'static str, u32) {
        if self.program_error.is_some() {
            ("需安装或修复", colors().amber)
        } else if self.account.is_ok() {
            ("已找到配置", colors().mint)
        } else if self.local.is_some() {
            ("已设本机模型", colors().sky)
        } else {
            ("已安装", colors().muted)
        }
    }

    fn rank(&self) -> u8 {
        match (&self.program_error, &self.account, &self.local) {
            (Some(_), _, _) => 0,
            (None, Ok(_), _) => 3,
            (None, _, Some(_)) => 2,
            _ => 1,
        }
    }
}

fn preferred(providers: &[Provider; 2], requested: &str) -> usize {
    providers
        .iter()
        .position(|p| p.name == requested)
        .unwrap_or_else(|| usize::from(providers[1].rank() > providers[0].rank()))
}

pub(in crate::desk) struct ModelSettings {
    providers: [Provider; 2],
    selected: usize,
    custom: Vec<String>,
    personal: bool,
    endpoint: Entity<InputState>,
    model: Entity<InputState>,
    lookup: Option<gpui_kit::Task<()>>,
    choices: Vec<String>,
    problem: Option<String>,
}

impl Workbench {
    pub(in crate::desk) fn open_agent_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if self.form.is_some() || self.shown.confirm {
            self.error = Some("请先完成当前编辑或退出确认。".into());
            cx.notify();
            return;
        }
        if self.page != Page::Chat {
            self.navigate(Page::Chat, w, cx);
        }
        let current = self.shown.agent_name().to_owned();
        self.configure_model(&current, w, cx);
    }

    pub(super) fn configure_model(
        &mut self,
        requested: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending || self.offline.is_some() || self.form.is_some() || self.shown.confirm {
            self.error = Some("请先恢复连接并完成当前操作。".into());
            cx.notify();
            return;
        }
        let providers = NATIVE.map(|name| Provider::probe(&self.shown, name));
        let selected = preferred(&providers, requested);
        let provider = &providers[selected];
        let personal = provider.personal || provider.local.is_none();
        let (url, model) = provider
            .local
            .clone()
            .unwrap_or_else(|| ("http://127.0.0.1:1234/v1".into(), String::new()));
        let custom = self
            .shown
            .agent_choices()
            .into_iter()
            .filter(|name| name != "local" && !NATIVE.contains(&name.as_str()))
            .collect();
        let endpoint =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:1234/v1"));
        let model_id =
            cx.new(|cx| InputState::new(window, cx).placeholder("查找模型，或输入模型名称"));
        for (entry, value) in [(&endpoint, url), (&model_id, model)] {
            entry.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.subscribe_in(
            &endpoint,
            window,
            |app, input, event: &InputEvent, w, cx| {
                let Some(settings) = &mut app.chat_model else {
                    return;
                };
                if *input != settings.endpoint || settings.personal {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => app.find_models(w, cx),
                    InputEvent::Change => {
                        settings.lookup = None;
                        settings.choices.clear();
                        settings.problem = None;
                        cx.notify();
                    }
                    _ => {}
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &model_id,
            window,
            |app, input, event: &InputEvent, w, cx| {
                if app
                    .chat_model
                    .as_ref()
                    .is_some_and(|s| !s.personal && s.model == *input)
                {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        app.save_model(w, cx);
                    } else if matches!(event, InputEvent::Change) {
                        if let Some(settings) = &mut app.chat_model {
                            settings.problem = None;
                        }
                        cx.notify();
                    }
                }
            },
        )
        .detach();
        window.focus(&self.focus, cx);
        self.conversations_open = false;
        self.chat_rename = None;
        self.chat_model = Some(ModelSettings {
            providers,
            selected,
            personal,
            custom,
            endpoint,
            model: model_id,
            lookup: None,
            choices: vec![],
            problem: None,
        });
        cx.notify();
    }

    fn find_models(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.chat_model else {
            return;
        };
        if settings.personal || settings.lookup.is_some() {
            return;
        }
        let endpoint = settings.endpoint.read(cx).value().to_string();
        let original = settings.model.read(cx).value().to_string();
        settings.choices.clear();
        settings.problem = None;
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
                    Err(error) => settings.problem = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_model(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.chat_model else {
            return;
        };
        if self.sending || self.offline.is_some() || self.form.is_some() || self.shown.confirm {
            return;
        }
        let provider = &settings.providers[settings.selected];
        let name = provider.name;
        if provider.program_error.is_some() || settings.lookup.is_some() {
            return;
        }
        let result = if settings.personal {
            let Ok(expected) = &provider.account else {
                return;
            };
            self.shown.use_existing(name, expected)
        } else {
            self.shown.set_local_model(
                name,
                settings.endpoint.read(cx).value().trim(),
                settings.model.read(cx).value().trim(),
            )
        };
        if let Err(error) = result {
            settings.problem = Some(error.to_string());
            cx.notify();
            return;
        }
        self.dismiss_chat_controls(w, cx);
        self.submit(format!("/agent {name}"), Source::Button, w, cx);
    }

    fn local_fields(&self, settings: &ModelSettings, cx: &mut Context<Self>) -> Div {
        let protocol = if settings.providers[settings.selected].name == "codex" {
            "Responses"
        } else {
            "Chat Completions"
        };
        let mut card = column().flex_none().gap_2().child(
            caption(format!("启动本机服务后填写地址。需要支持 {protocol}。")).line_height(px(21.)),
        );
        let field = |entry: &Entity<InputState>, label: &'static str, index| {
            Input::new(entry)
                .aria_label(label)
                .tab_index(index)
                .w_full()
                .h(px(39.))
                .bg(rgb(colors().bg))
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
                                    .text_color(rgb(colors().sky))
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
                            if selected {
                                colors().mint
                            } else {
                                colors().sky
                            },
                        ))
                        .child(div().flex_1().truncate().child(id.clone()))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if let Some(settings) = &mut app.chat_model {
                                settings
                                    .model
                                    .update(cx, |s, cx| s.set_value(value.clone(), w, cx));
                                settings.problem = None;
                                cx.notify();
                            }
                        })),
                );
            }
            card = card.child(list);
        }
        card.child(caption("工具请求逐次审批，获准后可能联网。").line_height(px(21.)))
    }

    fn model_settings(&self, settings: &ModelSettings, short: bool, cx: &mut Context<Self>) -> Div {
        let provider = &settings.providers[settings.selected];
        let name = provider.name;
        let header = row()
            .px_4()
            .h(px(if short { 46. } else { 57. }))
            .flex_none()
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(title("连接 Agent").flex_1())
            .child(
                control("refresh-connections")
                    .child(icon(Icon::Redo, colors().sky))
                    .child("重新检测")
                    .on_click(cx.listener(move |app, _, w, cx| app.configure_model(name, w, cx))),
            )
            .child(
                control("close-connections")
                    .child(icon(Icon::Close, colors().muted))
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.dismiss_chat_controls(w, cx);
                    })),
            );
        let mut content = column()
            .id(format!("models-{name}"))
            .flex_1()
            .overflow_y_scroll()
            .px_4()
            .py(px(if short { 8. } else { 16. }))
            .gap(px(if short { 8. } else { 16. }));
        let mut clients = row().flex_none();
        for p in &settings.providers {
            let name = p.name;
            let selected = provider.name == name;
            let (status, ink) = p.status();
            clients = clients.child(
                column()
                    .id(format!("connect-{name}"))
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .px_3()
                    .py(px(if short { 6. } else { 12. }))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(if selected {
                        colors().blue
                    } else {
                        colors().border
                    }))
                    .bg(rgb(if selected {
                        colors().select
                    } else {
                        colors().bg
                    }))
                    .hover(|s| s.border_color(rgb(colors().sky)))
                    .child(
                        row()
                            .child(title(agent_label(name)).text_size(px(16.)).flex_1())
                            .children(selected.then(|| icon(Icon::Check, colors().blue))),
                    )
                    .child(caption(status).text_color(rgb(ink)).truncate())
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if !selected {
                            app.configure_model(name, w, cx)
                        }
                    })),
            );
        }
        content = content.child(clients);
        if let Some(problem) = &provider.program_error {
            content = content
                .child(
                    caption(problem.clone())
                        .text_color(rgb(colors().amber))
                        .line_height(px(21.)),
                )
                .child(
                    caption("安装完成后选择「重新检测」。也可换用另一个程序，或返回本机记录。")
                        .line_height(px(21.)),
                );
            if problem.contains(&format!("/usr/bin/{name}")) {
                let site = if name == "codex" {
                    "https://developers.openai.com/codex/cli/"
                } else {
                    "https://opencode.ai/docs/"
                };
                content = content.child(
                    outline("agent-install")
                        .child(format!("前往 {} 官网", agent_label(name)))
                        .child(icon(Icon::Right, colors().sky))
                        .on_click(move |_, _, cx| cx.open_url(site)),
                );
            }
        } else {
            let mut modes = row()
                .flex_none()
                .bg(rgb(colors().bg))
                .p_1()
                .gap_1()
                .rounded_lg();
            for (personal, label) in [(true, "已有配置"), (false, "本机模型")] {
                let mut item = control(label).flex_1().child(label);
                if settings.personal == personal {
                    item = item
                        .bg(rgb(colors().select))
                        .text_color(rgb(colors().text))
                        .font_weight(FontWeight::SEMIBOLD);
                }
                modes = modes.child(item.on_click(cx.listener(move |app, _, w, cx| {
                    if let Some(panel) = &mut app.chat_model
                        && panel.personal != personal
                    {
                        panel.personal = personal;
                        panel.problem = None;
                        panel.lookup = None;
                        if !personal {
                            panel.endpoint.update(cx, |s, cx| {
                                s.focus(w, cx);
                                s.select_all(w, cx);
                            });
                        } else {
                            w.focus(&app.focus, cx);
                        }
                        cx.notify();
                    }
                })));
            }
            content = content.child(modes);
            if settings.personal {
                content = match &provider.account {
                    Ok(account) => content
                        .child(
                            column()
                                .flex_none()
                                .gap_1()
                                .child(section("默认服务与模型"))
                                .child(div().line_height(px(23.)).child(account.clone())),
                        )
                        .child(
                            caption(format!(
                                "沿用 {} 的默认配置。提问和附件会发给上述服务，可能联网和计费。",
                                agent_label(name)
                            ))
                            .line_height(px(21.)),
                        )
                        .child(
                            caption(if self.shown.can_draft() {
                                "可对话和起草计划，命令工具已关闭。计划由你审阅后提交。"
                            } else {
                                "当前身份仅可对话，命令工具已关闭。"
                            })
                            .line_height(px(21.)),
                        ),
                    Err(message) => content
                        .child(
                            caption(message.clone())
                                .line_height(px(21.))
                                .text_color(rgb(colors().amber)),
                        )
                        .child(
                            caption("准备好后点「重新检测」，也可选择「本机模型」。")
                                .line_height(px(21.)),
                        ),
                };
            } else {
                content = content.child(self.local_fields(settings, cx));
            }
        }
        if !settings.custom.is_empty() {
            content = content.child(rule()).child(section("其他已配置的程序"));
            for (i, name) in settings.custom.iter().cloned().enumerate() {
                content = content.child(
                    control(("custom-agent", i))
                        .justify_start()
                        .child(icon(Icon::Command, colors().sky))
                        .child(name.clone())
                        .child(div().flex_1())
                        .child(icon(Icon::Right, colors().muted))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.dismiss_chat_controls(w, cx);
                            app.pick_recipient(&name, w, cx);
                        })),
                );
            }
        }
        let mut footer = column()
            .flex_none()
            .border_t_1()
            .border_color(rgb(colors().border))
            .px_4()
            .py(px(if short { 8. } else { 16. }))
            .gap_2();
        if let Some(error) = &settings.problem {
            footer = footer.child(
                caption(error.clone())
                    .line_height(px(21.))
                    .text_color(rgb(colors().red)),
            );
        }
        let ready = provider.program_error.is_none()
            && settings.lookup.is_none()
            && self.offline.is_none()
            && (if settings.personal {
                provider.account.is_ok()
            } else {
                !settings.model.read(cx).value().trim().is_empty()
                    && !settings.endpoint.read(cx).value().trim().is_empty()
            });
        if ready && settings.problem.is_none() {
            footer = footer.child(caption("在本机记住选择，草稿暂不发送。").line_height(px(21.)));
        }
        let mut actions = row().justify_end().child(
            outline("model-cancel")
                .px_3()
                .h(px(36.))
                .child("返回会话")
                .on_click(cx.listener(|app, _, w, cx| {
                    app.dismiss_chat_controls(w, cx);
                })),
        );
        if ready {
            actions = actions.child(
                primary(button("model-save", format!("使用 {}", agent_label(name))))
                    .h(px(36.))
                    .on_click(cx.listener(|app, _, w, cx| app.save_model(w, cx))),
            );
        }
        column()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(colors().panel))
            .child(header)
            .child(content)
            .child(footer.child(actions))
    }

    pub(super) fn connections(
        &self,
        settings: &ModelSettings,
        title_text: &str,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let inspector = self.model_settings(settings, height < 620., cx);
        let pane = column().max_w(px(520.)).w_full().flex_1().child(inspector);
        if width < 920. {
            return column().flex_1().items_center().child(pane);
        }
        let desk = &self.shown;
        let mut left = column().flex_1().px_5().pb_4().gap_3().child(
            row()
                .flex_none()
                .h(px(57.))
                .border_b_1()
                .border_color(rgb(colors().rule))
                .child(icon(Icon::Chat, colors().blue))
                .child(title(title_text).text_size(px(16.)).flex_1())
                .child(
                    caption(scope_caption(desk, desk.scope))
                        .truncate()
                        .flex_shrink(1.),
                ),
        );
        if desk.messages.is_empty() {
            let selected = agent_label(settings.providers[settings.selected].name);
            let heading = if desk.agent_name() == "local" {
                format!("与 {selected} 对话")
            } else if selected == agent_label(desk.agent_name()) {
                format!("调整 {selected} 的连接")
            } else {
                format!("切换到 {selected}")
            };
            left = left.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(46.))
                            .flex()
                            .justify_center()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(colors().select))
                            .child(icon(Icon::Chat, colors().sky)),
                    )
                    .child(title(heading).text_size(px(22.)))
                    .child(
                        caption(if self.chat_share.is_some() {
                            "切换后会保留草稿，请重新选择要附上的工作。".to_owned()
                        } else if let Some(work) = desk.focus_title() {
                            format!("你可以直接提问，或附上「{work}」一起安排。")
                        } else {
                            "只发送你输入的问题和主动附上的工作。".to_owned()
                        })
                        .max_w(gpui_kit::relative(0.96))
                        .truncate()
                        .text_center(),
                    ),
            );
        } else {
            left = left.child(self.chat_thread(true, height < 650., cx));
        }
        let input = self.input.read(cx).value();
        if !input.is_empty() {
            left = left.child(
                column()
                    .flex_none()
                    .bg(rgb(colors().card))
                    .rounded_lg()
                    .p_3()
                    .gap_2()
                    .child(section("未发送的草稿"))
                    .child(div().truncate().child(input.to_string())),
            );
        }
        row()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .gap_0()
            .child(left)
            .child(
                column()
                    .flex_none()
                    .w(px((width * 0.38).clamp(416., 500.)))
                    .border_l_1()
                    .border_color(rgb(colors().border))
                    .child(pane),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &'static str, account: bool) -> Provider {
        Provider {
            name,
            program_error: None,
            account: account
                .then(|| "model".into())
                .ok_or_else(|| "missing".into()),
            personal: false,
            local: None,
        }
    }

    #[test]
    fn automatic_selection_prefers_a_configured_client_but_honours_an_explicit_choice() {
        let mut both = [provider("opencode", false), provider("codex", true)];
        assert_eq!(preferred(&both, "local"), 1);
        assert_eq!(preferred(&both, "opencode"), 0);
        both[1].program_error = Some("missing".into());
        assert_eq!(preferred(&both, "local"), 0);
        both[0].local = Some(("endpoint".into(), "model".into()));
        assert_eq!(preferred(&both, "local"), 0);
        assert_eq!(preferred(&both, "codex"), 1);
    }
}
