//! Device-only connection inspector. Discovery is explicit and never dispatches a prompt.
use super::chat::composer::NATIVE;
use super::*;
use mcbtodo_client::desk::ModelService;
mod services;

/// A settings search result can navigate to a connection, never activate it.
#[derive(Clone, PartialEq)]
pub(super) struct Target {
    pub(super) agent: &'static str,
    pub(super) title: String,
    source: SourceRow,
}

#[derive(Clone, PartialEq)]
enum SourceRow {
    Existing(String),
    Service(ModelService),
}

pub(super) fn targets(desk: &Desk) -> Vec<Target> {
    let mut rows = Vec::new();
    for agent in NATIVE {
        if let Ok(labels) = desk.existing_models(agent) {
            rows.extend(labels.into_iter().map(|label| {
                let title = short_model(&label).to_owned();
                Target {
                    agent,
                    title,
                    source: SourceRow::Existing(label),
                }
            }));
        }
        if let Ok(services) = desk.services(agent) {
            rows.extend(services.into_iter().map(|s| Target {
                agent,
                title: format!("{} · {}", s.name, s.model),
                source: SourceRow::Service(s),
            }));
        }
    }
    rows
}

fn short_model(label: &str) -> &str {
    label
        .split_once(" · http")
        .map_or(label, |(model, _)| model)
}

const VISIBLE_MODELS: usize = 5;

enum Existing {
    Models {
        choices: Vec<String>,
        has_default: bool,
    },
    Unavailable(String),
}

impl Existing {
    // Existing clients own their default. Another model from the same account
    // can be used for this chat without changing either client's configuration.
    fn discover(default: Result<String, String>, mut choices: Vec<String>) -> Self {
        let has_default = default.is_ok();
        match default {
            Ok(label) => {
                choices.retain(|m| m != &label);
                choices.insert(0, label);
            }
            Err(message) if choices.is_empty() => return Self::Unavailable(message),
            Err(_) => {}
        }
        Self::Models {
            choices,
            has_default,
        }
    }
    fn default_index(&self) -> Option<usize> {
        matches!(
            self,
            Self::Models {
                has_default: true,
                ..
            }
        )
        .then_some(0)
    }
    fn selected(&self, current: Option<&str>) -> Option<usize> {
        match (self, current) {
            (Self::Models { choices, .. }, Some(label)) => {
                choices.iter().position(|id| id == label)
            }
            _ => self.default_index(),
        }
    }
    fn label(&self, choice: Option<usize>) -> Option<&str> {
        let Self::Models { choices, .. } = self else {
            return None;
        };
        choices.get(choice?).map(String::as_str)
    }
}

struct Provider {
    name: &'static str,
    program_error: Option<String>,
    account: Existing,
    local: Option<(String, String)>,
    preferred: Option<String>,
    services: Vec<ModelService>,
}

impl Provider {
    fn probe(desk: &Desk, name: &'static str) -> Self {
        let program_error = desk.native_program(name).err().map(|e| e.to_string());
        let services = desk.services(name);
        let program_error = services
            .as_ref()
            .err()
            .map(|e| e.to_string())
            .or(program_error);
        let account = match &program_error {
            None => Existing::discover(
                desk.existing_model(name).map_err(|e| e.to_string()),
                desk.existing_models(name).unwrap_or_default(),
            ),
            Some(error) => Existing::Unavailable(error.clone()),
        };
        Self {
            name,
            program_error,
            account,
            local: desk.local_model(name),
            preferred: desk.default_existing(name),
            services: services.unwrap_or_default(),
        }
    }

    fn stale_default(&self) -> Option<&str> {
        self.preferred
            .as_deref()
            .filter(|label| self.account.selected(Some(label)).is_none())
    }

    fn status(&self) -> (&'static str, u32) {
        if self.program_error.is_some() {
            ("需安装或修复", colors().amber)
        } else if self.stale_default().is_some() {
            ("默认连接已失效", colors().amber)
        } else if self.preferred.is_some() || self.services.iter().any(|s| s.default) {
            ("已设置默认连接", colors().sky)
        } else if self.account.default_index().is_some() {
            ("已找到配置", colors().mint)
        } else if self.local.is_some() {
            ("已设本机模型", colors().sky)
        } else if !self.services.is_empty() {
            ("有本机服务", colors().sky)
        } else if matches!(self.account, Existing::Models { .. }) {
            ("请选择模型", colors().sky)
        } else {
            ("已安装", colors().muted)
        }
    }

    fn rank(&self) -> u8 {
        if self.program_error.is_some() {
            0
        } else if self.preferred.is_some() || self.services.iter().any(|s| s.default) {
            5
        } else if self.account.default_index().is_some() {
            4
        } else if self.local.is_some() || !self.services.is_empty() {
            3
        } else if matches!(self.account, Existing::Models { .. }) {
            2
        } else {
            1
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
    forms: [Connection; 2],
    selected: usize,
    custom: Vec<String>,
}

// Switching clients must not discard a partially entered local address or
// interpret an index in a different client's list of models.
struct Connection {
    provider: Provider,
    personal: bool,
    choice: Option<usize>,
    search: Entity<InputState>,
    editor: services::Editor,
    lookup: Option<gpui_kit::Task<()>>,
    choices: Vec<String>,
    problem: Option<String>,
    status: Option<String>,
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

        let current = match (self.shown.agent_name(), self.shown.last_model()) {
            ("local", Some((name, _, _))) => name,
            (name, _) => name,
        }
        .to_owned();
        self.configure_model(&current, w, cx);
    }

    fn connection_mut(&mut self) -> Option<&mut Connection> {
        let panel = self.settings.as_mut()?.connections.as_mut()?;
        Some(&mut panel.forms[panel.selected])
    }

    pub(in crate::desk::ui) fn configure_model(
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
        if let Some(settings) = &mut self.settings
            && let Some(panel) = &mut settings.connections
        {
            if let Some(index) = panel
                .forms
                .iter()
                .position(|f| f.provider.name == requested)
            {
                panel.selected = index;
            }
            settings.tab = Tab::Models;
            cx.notify();
            return;
        }
        let providers = NATIVE.map(|name| Provider::probe(&self.shown, name));
        let selected = preferred(&providers, requested);
        let custom = self
            .shown
            .agent_choices()
            .into_iter()
            .filter(|name| name != "local" && !NATIVE.contains(&name.as_str()))
            .collect();

        let forms = providers.map(|provider| self.connection_form(provider, window, cx));
        self.close_chat_popovers(window);
        window.focus(&self.focus, cx);
        let settings = self
            .settings
            .get_or_insert_with(|| Settings::new(Tab::Models));
        settings.tab = Tab::Models;
        settings.connections = Some(ModelSettings {
            forms,
            selected,
            custom,
        });
        cx.notify();
    }

    pub(super) fn select_program(
        &mut self,
        name: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sending
            && let Some(panel) = self.settings.as_mut().and_then(|s| s.connections.as_mut())
            && let Some(index) = panel.forms.iter().position(|f| f.provider.name == name)
        {
            panel.selected = index;
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn select_connection(
        &mut self,
        target: &Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending || self.offline.is_some() {
            return;
        }
        self.select_program(target.agent, w, cx);
        self.switch_source(matches!(target.source, SourceRow::Existing(_)), w, cx);
        let Some(form) = self.connection_mut() else {
            return;
        };
        form.reset_status();
        let options = &form.provider.account;
        match &target.source {
            SourceRow::Existing(label) => {
                form.choice = options.selected(Some(label));
                if form.choice.is_none() {
                    form.problem = Some("该配置已变化，请重新检测。".into());
                }
                form.search
                    .update(cx, |s, cx| s.set_value(target.title.clone(), w, cx));
            }
            SourceRow::Service(item) => {
                if !form.provider.services.contains(item) {
                    form.problem = Some("该服务已变化，请重新检测。".into());
                } else if form.editor.original.as_ref() != Some(item) {
                    self.switch_service(Some(item.clone()), w, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn select_local_services(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.switch_source(false, w, cx);
    }

    fn switch_source(&mut self, personal: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if let Some(form) = self.connection_mut() {
            if form.personal != personal {
                form.personal = personal;
                form.reset_status();
            }
            if !personal && form.editor.original.is_none() {
                form.editor.endpoint.update(cx, |s, cx| {
                    s.focus(w, cx);
                    s.select_all(w, cx);
                });
            } else {
                w.focus(&self.focus, cx);
            }
            cx.notify();
        }
    }

    fn connection_form(
        &self,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Connection {
        let active = self
            .shown
            .active_model()
            .filter(|_| self.shown.agent_name() == provider.name);
        let invalid = if active.is_some() {
            self.shown
                .validate_active_service()
                .err()
                .map(|e| e.to_string())
        } else {
            None
        };
        let active = active.filter(|_| invalid.is_none());
        let personal = active.map_or_else(
            || {
                provider.preferred.is_some()
                    || provider.local.is_none()
                        && (provider.services.is_empty()
                            || matches!(&provider.account, Existing::Models { .. }))
            },
            |(_, personal)| personal,
        );
        let choice = provider.account.selected(
            active
                .filter(|(_, existing)| *existing)
                .map(|(label, _)| label)
                .or(provider.preferred.as_deref()),
        );
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("筛选供应商或模型"));
        cx.subscribe_in(&search, window, |app, input, event: &InputEvent, _, cx| {
            if let Some(form) = app.connection_mut()
                && form.search == *input
                && matches!(event, InputEvent::Change)
                && form.personal
            {
                form.lookup = None;
                form.status = None;
                cx.notify();
            }
        })
        .detach();
        let current = active
            .filter(|(_, existing)| !*existing)
            .and_then(|(model, _)| {
                Some((self.shown.active_endpoint()?.to_string(), model.to_string()))
            });
        let editor = services::Editor::initial(&provider, current, window, cx);
        Connection {
            provider,
            personal,
            choice,
            search,
            editor,
            lookup: None,
            choices: vec![],
            problem: invalid,
            status: None,
        }
    }

    fn refresh_provider(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let provider = Provider::probe(&self.shown, name);
        if let Some(form) = self.connection_mut() {
            if form.provider.name != name {
                return;
            }
            form.reset_status();
            form.editor.refresh(&provider, w, cx);
            form.rebind(provider);
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn use_model(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.offline.is_some() || self.form.is_some() || self.shown.confirm {
            return;
        }
        let Some(settings) = self.connection_mut() else {
            return;
        };
        let Some(command) = settings.selection(cx) else {
            return;
        };
        settings.problem = None;
        self.submit(Source::Button(DeskAction::Agent(command)), w, cx);
    }

    pub(in crate::desk) fn finish_model_setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            return;
        }
        if let Some(error) = self.error.take() {
            if let Some(panel) = self.connection_mut() {
                panel.problem = Some(error);
            }
        } else {
            self.close_settings(w, cx);
            if self.page != Page::Chat {
                self.navigate(Page::Chat, w, cx);
            }
        }
    }

    fn model_list(
        &self,
        models: &[String],
        choice: Option<usize>,
        personal: bool,
        form: &Connection,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        let mut list = column()
            .id(if personal {
                "existing-models"
            } else {
                "models"
            })
            .flex_none()
            .max_h(px(34. * if personal { VISIBLE_MODELS as f32 } else { 3. }))
            .overflow_y_scroll();
        let query = form.query(cx);
        let mut count = 0;
        for (index, id) in models.iter().enumerate() {
            if !query.is_empty() && !id.to_lowercase().contains(&query) {
                continue;
            }
            count += 1;
            let selected = choice == Some(index);
            let hint = id.clone();
            let badge = if personal && form.provider.preferred.as_ref() == Some(id) {
                Some("本机默认")
            } else if personal && models.len() == 1 {
                Some("唯一可选")
            } else if personal && form.provider.account.default_index() == Some(index) {
                Some("原程序默认")
            } else {
                None
            };
            let model = short_model(id);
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
                    .child(div().flex_1().truncate().child(model.to_owned()))
                    .children(badge.map(caption))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if let Some(settings) = app.connection_mut()
                            && settings.personal == personal
                        {
                            if personal {
                                settings.choice = Some(index);
                                settings.reset_status();
                            } else if let Some(value) = settings.choices.get(index) {
                                settings
                                    .editor
                                    .model
                                    .update(cx, |s, cx| s.set_value(value.clone(), w, cx));
                            }
                            settings.problem = None;
                            cx.notify();
                        }
                    })),
            );
        }
        if count == 0 {
            list = list.child(caption("没有匹配的供应商或模型").py_1());
        }
        list
    }

    pub(super) fn model_settings(
        &self,
        panel: &ModelSettings,
        short: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let settings = &panel.forms[panel.selected];
        let provider = &settings.provider;
        let name = provider.name;
        let header = row()
            .px_4()
            .h(px(if short { 46. } else { 57. }))
            .flex_none()
            .child(title("模型与连接").text_size(px(23.)).flex_1())
            .child(
                control("refresh-connections")
                    .child(icon(Icon::Redo, colors().sky))
                    .child("重新检测")
                    .on_click(cx.listener(move |app, _, w, cx| app.refresh_provider(name, w, cx))),
            );
        let mut content = column()
            .id(format!("models-{name}"))
            .flex_1()
            .overflow_y_scroll()
            .px_4()
            .py(px(if short { 8. } else { 16. }))
            .gap(px(if short { 8. } else { 16. }));
        let mut clients = row().flex_none();
        for other in &panel.forms {
            let p = &other.provider;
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
                    .bg(rgb(if selected {
                        colors().select
                    } else {
                        colors().panel
                    }))
                    .hover(move |s| {
                        s.bg(rgb(if selected {
                            colors().select
                        } else {
                            colors().hover
                        }))
                    })
                    .child(
                        row()
                            .child(title(agent_label(name)).text_size(px(16.)).flex_1())
                            .children(selected.then(|| icon(Icon::Check, colors().blue))),
                    )
                    .child(caption(status).text_color(rgb(ink)).truncate())
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.select_program(name, w, cx);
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
                .bg(rgb(colors().panel))
                .p_1()
                .gap_1()
                .rounded_lg();
            for (personal, label) in [(true, "已有配置"), (false, "本机服务")] {
                let mut item = control(label).flex_1().child(label);
                if settings.personal == personal {
                    item = item
                        .bg(rgb(colors().select))
                        .text_color(rgb(colors().text))
                        .font_weight(FontWeight::SEMIBOLD);
                }
                modes = modes.child(item.on_click(cx.listener(move |app, _, w, cx| {
                    app.switch_source(personal, w, cx);
                })));
            }
            content = content.child(modes);
            if settings.personal {
                if let Some(label) = provider.stale_default() {
                    content = content.child(
                        row()
                            .flex_none()
                            .child(
                                caption(format!("默认连接已失效 · {}", short_model(label)))
                                    .text_color(rgb(colors().amber))
                                    .flex_1()
                                    .truncate(),
                            )
                            .child(
                                outline("clear-stale-default")
                                    .child("清除失效默认")
                                    .on_click(
                                        cx.listener(|app, _, _, cx| app.clear_stale_default(cx)),
                                    ),
                            ),
                    );
                }
                content = match &provider.account {
                    Existing::Models { choices, .. } => {
                        let query = settings.query(cx);
                        let results = choices
                            .iter()
                            .filter(|id| query.is_empty() || id.to_lowercase().contains(&query))
                            .count();
                        let mut view = content.child(
                            row()
                                .flex_none()
                                .child(section("供应商与模型"))
                                .child(caption(if query.is_empty() {
                                    format!("{results} 项")
                                } else {
                                    format!("{results} / {}", choices.len())
                                }))
                                .child(div().flex_1())
                                .children(
                                    (results > VISIBLE_MODELS).then(|| caption("滚动查看更多")),
                                ),
                        );
                        if choices.len() > VISIBLE_MODELS {
                            view = view.child(
                                Input::new(&settings.search)
                                    .aria_label("筛选供应商或模型")
                                    .w_full()
                                    .h(px(35.))
                                    .bg(rgb(colors().bg)),
                            );
                        }
                        view = view.child(self.model_list(
                            choices,
                            settings.choice,
                            true,
                            settings,
                            cx,
                        ));
                        if let Some(label) = provider
                            .account
                            .label(settings.choice)
                            .filter(|id| query.is_empty() || id.to_lowercase().contains(&query))
                        {
                            let destination = settings
                                .existing_address()
                                .unwrap_or_else(|| "原程序登录服务".into());
                            let model = short_model(label);
                            view = view.child(
                                column()
                                    .flex_none()
                                    .gap_1()
                                    .child(section("所选连接"))
                                    .child(
                                        row()
                                            .child(
                                                column()
                                                    .flex_1()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .line_height(px(22.))
                                                            .child(model.to_owned()),
                                                    )
                                                    .child(caption(destination).truncate()),
                                            )
                                            .child(self.test_button(settings, cx)),
                                    ),
                            );
                        } else {
                            view = view
                                .child(caption("请选择会话模型。").text_color(rgb(colors().sky)));
                        }
                        view
                    }
                    Existing::Unavailable(message) => content
                        .child(
                            caption(message.clone())
                                .line_height(px(21.))
                                .text_color(rgb(colors().amber)),
                        )
                        .child(
                            caption("准备好后点「重新检测」，也可选择「本机服务」。")
                                .line_height(px(21.)),
                        ),
                };
                if !matches!(provider.account, Existing::Unavailable(_)) {
                    content = content.child(
                        caption("使用原程序的配置，发送时可能联网、计费。命令工具已关闭。")
                            .line_height(px(21.)),
                    );
                }
            } else {
                content = content.child(self.local_fields(settings, cx));
            }
        }
        if !panel.custom.is_empty() {
            content = content.child(rule()).child(section("其他已配置的程序"));
            for (i, name) in panel.custom.iter().cloned().enumerate() {
                content = content.child(
                    control(("custom-agent", i))
                        .justify_start()
                        .child(icon(Icon::Command, colors().sky))
                        .child(name.clone())
                        .child(div().flex_1())
                        .child(icon(Icon::Right, colors().muted))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if app.offline.is_none() {
                                app.submit(
                                    Source::Button(DeskAction::Agent(AgentSelection::Select(
                                        name.clone(),
                                    ))),
                                    w,
                                    cx,
                                );
                            }
                        })),
                );
            }
        }
        column()
            .flex_1()
            .overflow_hidden()
            .child(header)
            .child(content)
            .child(self.connection_footer(settings, short, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &'static str, account: bool) -> Provider {
        Provider {
            name,
            program_error: None,
            account: if account {
                Existing::discover(Ok("model".into()), vec![])
            } else {
                Existing::Unavailable("missing".into())
            },
            preferred: None,
            local: None,
            services: vec![],
        }
    }

    #[test]
    fn reopening_settings_reflects_the_active_selection_or_requires_review() {
        let configured = Existing::discover(Ok("first".into()), vec!["second".into()]);
        assert_eq!(configured.selected(None), Some(0));
        assert_eq!(configured.selected(Some("second")), Some(1));
        assert_eq!(configured.selected(Some("stale")), None);
    }

    #[test]
    fn removed_default_requires_review_even_if_another_choice_is_available() {
        let mut configured = provider("opencode", true);
        configured.preferred = Some("model".into());
        assert_eq!(configured.stale_default(), None);
        configured.preferred = Some("removed".into());
        assert_eq!(configured.stale_default(), Some("removed"));
        assert_eq!(configured.status().0, "默认连接已失效");
    }

    #[test]
    fn missing_default_requires_explicit_selection_even_for_one_model() {
        let label = "demo/small · https://example.test/v1";
        let mut both = [provider("codex", false), provider("opencode", false)];
        both[1].account = Existing::discover(Err("missing".into()), vec![label.to_owned()]);
        assert_eq!(preferred(&both, "local"), 1);
        assert_eq!(both[1].status().0, "请选择模型");
        assert_eq!(both[1].account.label(None), None);
        assert_eq!(both[1].account.label(Some(0)), Some(label));
        assert_eq!(both[1].account.label(Some(1)), None);
    }

    #[test]
    fn discovery_separates_original_default_from_other_models() {
        let configured = Existing::discover(Ok("a".into()), vec!["b".into(), "a".into()]);
        assert_eq!(configured.label(configured.default_index()), Some("a"));
        assert_eq!(configured.label(Some(1)), Some("b"));
        assert_eq!(configured.label(Some(2)), None);
        let unavailable = Existing::discover(Err("missing".into()), vec![]);
        assert!(matches!(unavailable, Existing::Unavailable(message) if message == "missing"));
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
