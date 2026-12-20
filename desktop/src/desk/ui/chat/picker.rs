//! A model choice belongs to the current conversation. Only opening the
//! picker may query the configured loopback server. Filtering is local.
use super::*;
use mcbtodo_client::desk::ModelService;

#[derive(Clone, PartialEq)]
enum Choice {
    Existing(String),
    Active(String),
    Saved(ModelService),
}

impl Choice {
    fn heading(&self) -> &str {
        match self {
            Self::Existing(label) => display_name(label),
            Self::Active(id) => id,
            Self::Saved(service) => &service.model,
        }
    }
    fn subtitle(&self, endpoint: Option<&str>) -> String {
        match self {
            Self::Existing(label) => label.split_once(" · http").map_or_else(
                || "已有配置 · 原程序登录服务".into(),
                |(_, address)| format!("已有配置 · http{address}"),
            ),
            Self::Active(_) => format!("当前服务 · {}", endpoint.unwrap_or_default()),
            Self::Saved(service) => format!(
                "{}{} · {}",
                service.name,
                if service.default { " · 默认" } else { "" },
                service.endpoint
            ),
        }
    }
    fn matches(&self, query: &str, endpoint: Option<&str>) -> bool {
        query.is_empty()
            || self.heading().to_lowercase().contains(query)
            || self.subtitle(endpoint).to_lowercase().contains(query)
    }
    fn selection(&self, agent: &str, endpoint: Option<&str>) -> Option<AgentSelection> {
        Some(match self {
            Self::Existing(label) => AgentSelection::Existing {
                agent: agent.into(),
                label: label.clone(),
            },
            Self::Active(model) => AgentSelection::Model {
                agent: agent.into(),
                endpoint: endpoint?.into(),
                model: model.clone(),
            },
            Self::Saved(service) => AgentSelection::Service {
                agent: agent.into(),
                service: service.id,
                endpoint: service.endpoint.clone(),
                model: service.model.clone(),
            },
        })
    }
}

pub(in crate::desk) struct ModelPicker {
    chat: Id,
    agent: String,
    current: String,
    service: Option<Id>,
    // None means the selected native client's existing configuration.
    endpoint: Option<String>,
    search: Entity<InputState>,
    models: Vec<Choice>,
    selected: usize,
    scroll: UniformListScrollHandle,
    lookup: Option<gpui_kit::Task<()>>,
    error: Option<String>,
}

pub(super) fn display_name(label: &str) -> &str {
    // The address is kept for validation and shown in the picker.
    label
        .split_once(" · http")
        .map_or(label, |(model, _)| model)
}

impl ModelPicker {
    fn results(&self, cx: &App) -> Vec<&Choice> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.models
            .iter()
            .filter(|row| row.matches(&query, self.endpoint.as_deref()))
            .collect()
    }

    fn current(&self, row: &Choice) -> bool {
        match row {
            Choice::Existing(label) => self.endpoint.is_none() && label == &self.current,
            Choice::Active(id) => self.endpoint.is_some() && id == &self.current,
            // A service re-created at the same URL has a new identity.
            Choice::Saved(service) => {
                self.service == Some(service.id) && self.current == service.model
            }
        }
    }

    fn active(&self, desk: &Desk) -> bool {
        self.chat == desk.conversation_id()
            && self.agent == desk.agent_name()
            && self.service == desk.active_service_id()
            && self.endpoint.as_deref() == desk.active_endpoint()
            && desk.active_model() == Some((self.current.as_str(), self.endpoint.is_none()))
    }
}

impl Workbench {
    pub(in crate::desk) fn open_model_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Chat
            || self.sending
            || self.settings.is_some()
            || self.model_picker.is_some()
            || self.chat_rename.is_some()
        {
            return;
        }
        if self.shown.confirm || self.form.is_some() || self.offline.is_some() {
            self.error = Some("请先恢复连接并完成当前操作。".into());
            cx.notify();
            return;
        }
        let desk = &self.shown;
        let name = desk.agent_name();
        let Some((current, personal)) = desk
            .active_model()
            .filter(|_| composer::NATIVE.contains(&name))
        else {
            self.open_agent_settings(w, cx);
            return;
        };
        let endpoint = if personal {
            None
        } else if let Some(url) = desk.active_endpoint() {
            Some(url.to_owned())
        } else {
            self.open_agent_settings(w, cx);
            return;
        };
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("搜索模型、供应商或本机服务"));
        cx.subscribe_in(&search, w, |app, field, event: &InputEvent, _, cx| {
            if let Some(p) = &mut app.model_picker
                && *field == p.search
                && matches!(event, InputEvent::Change)
            {
                p.selected = 0;
                p.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        let mut picker = ModelPicker {
            chat: desk.conversation_id(),
            agent: name.to_string(),
            current: current.to_owned(),
            service: desk.active_service_id(),
            endpoint,
            search: search.clone(),
            models: vec![],
            selected: 0,
            scroll: Default::default(),
            lookup: None,
            error: None,
        };
        let url = picker.endpoint.clone();
        let agent = picker.agent.clone();
        let desk = desk.clone();
        let origin = search.clone();
        picker.lookup = Some(cx.spawn_in(w, async move |this, cx| {
            let (choices, error) = cx
                .background_spawn(async move {
                    // Never probe every saved address. Local discovery belongs to
                    // the active, revalidated service; other rows use saved IDs.
                    let mut rows = Vec::new();
                    let mut error = None;
                    if let Some(endpoint) = url.as_deref() {
                        match desk
                            .validate_active_service()
                            .and_then(|()| Desk::available_models(endpoint))
                        {
                            Ok(ids) => rows.extend(ids.into_iter().map(Choice::Active)),
                            Err(e) => error = Some(e.to_string()),
                        }
                    }
                    match desk.services(&agent) {
                        Ok(services) => {
                            for service in services {
                                if desk.active_service_id() != Some(service.id)
                                    || !rows.contains(&Choice::Active(service.model.clone()))
                                {
                                    rows.push(Choice::Saved(service));
                                }
                            }
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                    match desk.existing_models(&agent) {
                        Ok(ids) => rows.extend(ids.into_iter().map(Choice::Existing)),
                        Err(e) if url.is_none() => error = Some(e.to_string()),
                        Err(_) => {}
                    }
                    (rows, error)
                })
                .await;
            let _ = this.update_in(cx, |app, _, cx| {
                let Some(p) = &mut app.model_picker else {
                    return;
                };
                if p.search != origin || !p.active(&app.shown) {
                    return;
                }
                p.lookup = None;
                let mut choices = choices;
                choices.sort_by_key(|row| (!p.current(row), matches!(row, Choice::Saved(_))));
                p.models = choices;
                p.error = error;
                cx.notify();
            });
        }));
        self.chat_panels.drawer = None;
        self.model_picker = Some(picker);
        search.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }

    pub(in crate::desk) fn step_model(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.model_picker else {
            return;
        };
        let count = p.results(cx).len();
        if count > 0 {
            p.selected = p.selected.saturating_add_signed(delta).min(count - 1);
            p.scroll.scroll_to_item(p.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub(in crate::desk) fn accept_model(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.model_picker
            && let Some(id) = p.results(cx).get(p.selected)
        {
            self.select_model((*id).clone(), w, cx);
        }
    }

    fn select_model(&mut self, model: Choice, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.model_picker else { return };
        if !p.active(&self.shown)
            || self.sending
            || self.offline.is_some()
            || self.shown.confirm
            || !p.results(cx).contains(&&model)
        {
            self.dismiss_chat_controls(w, cx);
            self.error = Some("会话或连接已变化，请重新选择模型。".into());
            return;
        }
        let command = if p.current(&model) {
            None
        } else {
            model.selection(&p.agent, p.endpoint.as_deref())
        };
        self.dismiss_chat_controls(w, cx);
        if let Some(command) = command {
            self.submit(Source::Button(DeskAction::Agent(command)), w, cx);
        }
    }

    pub(in crate::desk) fn model_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (label, help) = match self.shown.active_model() {
            Some((label, _)) if composer::NATIVE.contains(&self.shown.agent_name()) => (
                display_name(label),
                format!("切换模型    Ctrl Shift M\n{label}"),
            ),
            _ => ("选择模型", "连接 OpenCode 或 Codex    Ctrl Shift M".into()),
        };
        control("chat-model")
            .aria_label(format!("选择会话模型，当前为{label}"))
            .min_w_0()
            .flex_shrink(1.)
            .px_1p5()
            .gap_1()
            .child(icon(Icon::Model, colors().muted))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(if compact { 126. } else { 225. }))
                    .truncate()
                    .child(label.to_owned()),
            )
            .child(icon(Icon::Down, colors().muted))
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(help.clone()).build(w, cx)
            })
            .on_click(cx.listener(|app, _, w, cx| app.open_model_picker(w, cx)))
    }

    pub(in crate::desk) fn model_overlay(
        &self,
        p: &ModelPicker,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let left = if self.chat_panel(true, width) {
            SESSIONS
        } else {
            0.
        };
        let right = if self.chat_panel(false, width) {
            CONTEXT_WIDTH
        } else {
            0.
        };
        let center = width - left - right;
        let card_width = (center - 32.).clamp(235., 420.).min(width - 16.);
        let x =
            (left + (center - 920.).max(0.) / 2. + if center < 600. { 18. } else { 42. } + 102.)
                .min(width - right - card_width - 12.)
                .max(8.);
        // The composer grows with multiline drafts, attachment previews and
        // permission notices. Anchor above its measured edge, not the send row.
        let room = self.history.bounds().bottom().to_f64() as f32;
        let bottom = (height - room).clamp(8., (height - 230.).max(8.));
        let rows = p.results(cx);
        let mut card = dialog(card_width + 24.)
            .w(px(card_width))
            .p_2()
            .gap_1()
            .occlude()
            .child(
                row()
                    .px_2()
                    .h(px(28.))
                    .child(icon(Icon::Model, colors().muted))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} · 选择模型", agent_label(&p.agent))),
                    )
                    .child(
                        control("close-models")
                            .px_1()
                            .child(icon(Icon::Close, colors().muted))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.dismiss_chat_controls(w, cx);
                            })),
                    ),
            )
            .child(
                Input::new(&p.search)
                    .aria_label("搜索模型")
                    .w_full()
                    .h(px(34.))
                    .bg(rgb(colors().bg)),
            );
        if rows.is_empty() {
            let empty = if p.lookup.is_some() {
                "正在读取可选模型…"
            } else if let Some(err) = &p.error {
                err.as_str()
            } else if p.models.is_empty() {
                "没有可用模型，请检查连接设置。"
            } else {
                "没有匹配的模型"
            };
            card = card.child(caption(empty).px_2().py_3().line_height(px(20.)));
        } else {
            let row_h = 46.;
            let list_h = (rows.len() as f32 * row_h).min((height - bottom - 211.).clamp(46., 260.));
            let list = uniform_list(
                "model-options",
                rows.len(),
                cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                    let Some(p) = &app.model_picker else {
                        return Vec::new();
                    };
                    let rows = p.results(cx);
                    range
                        .filter_map(|i| {
                            let choice = (*rows.get(i)?).clone();
                            let current = p.current(&choice);
                            let chosen = i == p.selected;
                            let subtitle = choice.subtitle(p.endpoint.as_deref());
                            let hint = format!("{}\n{}", choice.heading(), subtitle);
                            let description = column()
                                .flex_1()
                                .justify_center()
                                .child(div().truncate().child(choice.heading().to_owned()))
                                .child(caption(subtitle).text_size(px(12.)).truncate());
                            Some(
                                control(("model-option", i))
                                    .w_full()
                                    .h(px(46.))
                                    .bg(rgb(if chosen {
                                        colors().select
                                    } else {
                                        colors().panel
                                    }))
                                    .text_color(rgb(if current {
                                        colors().sky
                                    } else {
                                        colors().text
                                    }))
                                    .child(description)
                                    .children(current.then(|| icon(Icon::Check, colors().sky)))
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(hint.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |app, _, w, cx| {
                                        app.select_model(choice.clone(), w, cx)
                                    })),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&p.scroll)
            .h(px(list_h))
            .w_full();
            card = card.child(list);
        }
        let help = if !rows.is_empty() && p.error.is_some() {
            "部分连接不可用，请检查设置。".to_owned()
        } else if let Some(Choice::Existing(_)) = rows.get(p.selected) {
            "已有配置 · 发送可能联网、计费".to_owned()
        } else {
            "本机服务 · 不修改默认连接".to_owned()
        };
        card = card.child(
            row()
                .border_t_1()
                .border_color(rgb(colors().rule))
                .pt_1()
                .pl_2()
                .child(caption(help).flex_1().truncate().text_size(px(12.)))
                .child(
                    control("model-connection")
                        .child("连接设置")
                        .child(icon(Icon::Right, colors().muted))
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.dismiss_chat_controls(w, cx);
                            app.open_agent_settings(w, cx);
                        })),
                ),
        );
        card = card.child(
            caption(if self.chat_share.is_some() {
                "切换模型会移除工作附件，保留提问。"
            } else {
                "模型各自保留上下文，切回可继续。"
            })
            .px_2()
            .pb_1()
            .text_size(px(12.)),
        );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .id("dismiss-models")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.dismiss_chat_controls(w, cx);
                    })),
            )
            .child(div().absolute().left(px(x)).bottom(px(bottom)).child(card))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_does_not_modify_the_selected_id_or_hide_the_provider() {
        let label = "OpenAI/GPT-5 · https://example.test/v1";
        let row = Choice::Existing(label.into());
        assert!(row.matches("gpt", None));
        assert!(row.matches("openai", None));
        assert!(row.matches("example.test", None));
        assert!(!row.matches("other", None));
        assert_eq!(
            row.selection("opencode", None),
            Some(AgentSelection::Existing {
                agent: "opencode".into(),
                label: label.into()
            })
        );
        assert_eq!(row.heading(), "OpenAI/GPT-5");
        assert_eq!(
            display_name("OpenAI · Codex 默认模型"),
            "OpenAI · Codex 默认模型"
        );
    }

    #[test]
    fn matching_model_names_cannot_redirect_to_the_wrong_service() {
        let endpoint = "http://127.0.0.1:8888/v1";
        let first = Choice::Active("same".into());
        let service = ModelService {
            id: Id::new_v4(),
            name: "桌面".into(),
            endpoint: "http://127.0.0.1:8889/v1".into(),
            model: "same".into(),
            default: false,
        };
        let other = Choice::Saved(service.clone());
        assert_eq!(first.heading(), other.heading());
        assert!(!first.matches("桌面", Some(endpoint)));
        assert!(other.matches("桌面", Some(endpoint)));
        assert_eq!(
            first.selection("codex", Some(endpoint)),
            Some(AgentSelection::Model {
                agent: "codex".into(),
                endpoint: endpoint.into(),
                model: "same".into()
            })
        );
        assert_eq!(
            other.selection("codex", Some(endpoint)),
            Some(AgentSelection::Service {
                agent: "codex".into(),
                service: service.id,
                endpoint: service.endpoint,
                model: "same".into()
            })
        );
        assert_eq!(first.selection("codex", None), None);
    }
}
