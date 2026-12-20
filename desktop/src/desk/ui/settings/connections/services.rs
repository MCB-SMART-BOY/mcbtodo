//! A service belongs to this device, workspace generation, User and program.
//! Saving a destination and selecting the next recipient are independent actions.
use super::*;

pub(super) struct Editor {
    pub(super) original: Option<ModelService>,
    name: Entity<InputState>,
    pub(super) endpoint: Entity<InputState>,
    pub(super) model: Entity<InputState>,
    confirmation: Option<Confirmation>,
}

enum Confirmation {
    Delete,
    Replace(Option<ModelService>),
}

impl Editor {
    pub(super) fn initial(
        provider: &Provider,
        active: Option<(String, String)>,
        w: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Self {
        let destination = active.as_ref().or(provider.local.as_ref());
        let service = match destination {
            Some((url, _)) => provider.services.iter().find(|s| s.endpoint == *url),
            None => provider.services.first(),
        };
        let editor = Self::new(service.cloned(), w, cx);
        if service.is_none()
            && let Some((url, model)) = destination
        {
            editor
                .endpoint
                .update(cx, |s, cx| s.set_value(url.clone(), w, cx));
            editor
                .model
                .update(cx, |s, cx| s.set_value(model.clone(), w, cx));
        }
        editor
    }

    fn new(original: Option<ModelService>, w: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let entry =
            |label: &'static str, value: &str, w: &mut Window, cx: &mut Context<Workbench>| {
                let field = cx.new(|cx| InputState::new(w, cx).placeholder(label));
                field.update(cx, |s, cx| s.set_value(value.to_owned(), w, cx));
                cx.subscribe_in(&field, w, |app, input, event: &InputEvent, w, cx| {
                    let Some(form) = app.connection_mut() else {
                        return;
                    };
                    let ed = &form.editor;
                    if form.personal || ![&ed.name, &ed.endpoint, &ed.model].contains(&input) {
                        return;
                    }
                    let address = input == &ed.endpoint;
                    let name = input == &ed.name;
                    match event {
                        InputEvent::PressEnter { .. } if address => app.test_connection(w, cx),
                        InputEvent::PressEnter { .. } if name => ed.endpoint.update(cx, |s, cx| {
                            s.focus(w, cx);
                            s.select_all(w, cx);
                        }),
                        InputEvent::PressEnter { .. } => app.save_local_service(w, cx),
                        InputEvent::Change => {
                            if address {
                                form.reset_status();
                            } else {
                                form.problem = None;
                                form.status = None;
                                form.editor.confirmation = None;
                            }
                            cx.notify();
                        }
                        _ => {}
                    }
                })
                .detach();
                field
            };
        let old = original.as_ref();
        let name = entry("例如，工作站", old.map_or("", |s| s.name.as_str()), w, cx);
        let endpoint = entry(
            "http://127.0.0.1:1234/v1",
            old.map_or("http://127.0.0.1:1234/v1", |s| s.endpoint.as_str()),
            w,
            cx,
        );
        let model = entry(
            "测试连接后选择，或直接输入模型 ID",
            old.map_or("", |s| s.model.as_str()),
            w,
            cx,
        );
        Self {
            original,
            name,
            endpoint,
            model,
            confirmation: None,
        }
    }

    fn values(&self, cx: &App) -> (String, String, String) {
        (
            self.name.read(cx).value().trim().to_owned(),
            self.endpoint
                .read(cx)
                .value()
                .trim()
                .trim_end_matches('/')
                .to_owned(),
            self.model.read(cx).value().trim().to_owned(),
        )
    }
    fn dirty(&self, cx: &App) -> bool {
        let (name, url, model) = self.values(cx);
        match &self.original {
            Some(old) => name != old.name || url != old.endpoint || model != old.model,
            None => !name.is_empty() || !model.is_empty() || url != "http://127.0.0.1:1234/v1",
        }
    }
    pub(super) fn refresh(
        &mut self,
        provider: &Provider,
        w: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        if let Some(old) = &self.original {
            let new = provider.services.iter().find(|s| s.id == old.id);
            if new != Some(old) {
                if self.dirty(cx) {
                    // The original revision can no longer be edited safely.
                    // Keep the user's input and require a fresh service name.
                    self.original = None;
                } else {
                    *self = Self::new(new.cloned(), w, cx);
                }
            }
        }
    }
}

impl Connection {
    // Labels carry their destination. Retaining the list index across a refresh
    // could silently select a new provider when a configuration file changes.
    pub(super) fn rebind(&mut self, provider: Provider) {
        let old = self.provider.account.label(self.choice);
        self.choice = provider
            .account
            .selected(old.or(provider.preferred.as_deref()));
        self.provider = provider;
    }

    pub(super) fn query(&self, cx: &App) -> String {
        if self.personal
            && matches!(&self.provider.account, Existing::Models { choices, .. } if choices.len() > VISIBLE_MODELS)
        {
            self.search.read(cx).value().trim().to_lowercase()
        } else {
            String::new()
        }
    }

    pub(super) fn reset_status(&mut self) {
        self.status = None;
        self.problem = None;
        self.lookup = None;
        self.choices.clear();
        self.editor.confirmation = None;
    }
    pub(super) fn existing_address(&self) -> Option<String> {
        self.provider
            .account
            .label(self.choice)?
            .split_once(" · http")
            .map(|(_, rest)| format!("http{rest}"))
    }
    fn local_probe(&self) -> bool {
        !self.personal
            || self
                .existing_address()
                .is_some_and(|a| a.starts_with("http://"))
    }
    fn is_default(&self) -> bool {
        if self.personal {
            self.provider
                .preferred
                .as_deref()
                .is_some_and(|p| self.provider.account.label(self.choice) == Some(p))
        } else {
            self.editor.original.as_ref().is_some_and(|s| s.default)
        }
    }
    pub(super) fn selection(&self, cx: &App) -> Option<AgentSelection> {
        if self.provider.program_error.is_some()
            || self.lookup.is_some()
            || self.editor.confirmation.is_some()
        {
            return None;
        }
        let name = self.provider.name;
        if self.personal {
            let label = self.provider.account.label(self.choice)?;
            let query = self.query(cx);
            if !query.is_empty() && !label.to_lowercase().contains(&query) {
                return None;
            }
            return Some(AgentSelection::Existing {
                agent: name.into(),
                label: label.into(),
            });
        }
        let (_, url, model) = self.editor.values(cx);
        if [url.as_str(), model.as_str()]
            .iter()
            .any(|s| s.is_empty() || s.contains(char::is_whitespace))
        {
            return None;
        }
        match &self.editor.original {
            Some(saved) if saved.endpoint == url => Some(AgentSelection::Service {
                agent: name.into(),
                service: saved.id,
                endpoint: url,
                model,
            }),
            _ => Some(AgentSelection::Once {
                agent: name.into(),
                url,
                model,
            }),
        }
    }

    fn load(&mut self, next: Option<ModelService>, w: &mut Window, cx: &mut Context<Workbench>) {
        self.reset_status();
        self.editor = Editor::new(next, w, cx);
        if self.editor.original.is_none() {
            self.editor.name.update(cx, |s, cx| s.focus(w, cx));
        }
    }
}

impl Workbench {
    pub(super) fn switch_service(
        &mut self,
        next: Option<ModelService>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending {
            return;
        }
        let Some(form) = self.connection_mut() else {
            return;
        };
        if form.editor.dirty(cx) {
            form.editor.confirmation = Some(Confirmation::Replace(next));
        } else {
            form.load(next, w, cx);
        }
        cx.notify();
    }

    fn save_local_service(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.offline.is_some() {
            return;
        }
        let desk = self.shown.clone();
        let Some(form) = self.connection_mut() else {
            return;
        };
        if form.personal || form.lookup.is_some() || form.editor.confirmation.is_some() {
            return;
        }
        let (title, url, id) = form.editor.values(cx);
        let name = form.provider.name;
        let result = desk.save_service(
            name,
            form.editor.original.as_ref(),
            &title,
            &url,
            &id,
            form.is_default(),
        );
        match result {
            Ok(service) => {
                form.rebind(Provider::probe(&desk, name));
                form.editor.original = Some(service);
                form.status = Some("服务已保存在本机。当前会话未切换。".into());
                form.problem = None;
                w.focus(&self.focus, cx);
            }
            Err(e) => form.problem = Some(e.to_string()),
        }
        cx.notify();
    }

    pub(super) fn clear_stale_default(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.offline.is_some() {
            return;
        }
        let desk = self.shown.clone();
        let Some(form) = self.connection_mut() else {
            return;
        };
        let Some(label) = form.provider.stale_default() else {
            return;
        };
        let name = form.provider.name;
        match desk.clear_existing_default(name, label) {
            Ok(()) => {
                form.reset_status();
                form.rebind(Provider::probe(&desk, name));
                form.status = Some("已清除失效的默认连接，当前会话不变。".into());
            }
            Err(e) => form.problem = Some(e.to_string()),
        }
        cx.notify();
    }

    fn toggle_default_connection(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.offline.is_some() {
            return;
        }
        let desk = self.shown.clone();
        let Some(form) = self.connection_mut() else {
            return;
        };
        if form.selection(cx).is_none() {
            return;
        }
        let name = form.provider.name;
        let clear = form.is_default();
        let result = if form.personal {
            let Some(label) = form.provider.account.label(form.choice) else {
                return;
            };
            if clear {
                desk.clear_existing_default(name, label)
            } else {
                desk.set_default_existing(name, label)
            }
        } else {
            if form.editor.dirty(cx) {
                return;
            }
            let Some(old) = &form.editor.original else {
                return;
            };
            desk.save_service(
                name,
                Some(old),
                &old.name,
                &old.endpoint,
                &old.model,
                !clear,
            )
            .map(|service| form.editor.original = Some(service))
        };
        match result {
            Ok(()) => {
                form.rebind(Provider::probe(&desk, name));
                form.editor.refresh_default(&form.provider);
                form.problem = None;
                form.status = Some(
                    if clear {
                        "已取消本机默认，当前会话不变。"
                    } else {
                        "已设为当前用户在此工作区的本机默认。当前会话不变。"
                    }
                    .to_owned(),
                );
            }
            Err(e) => form.problem = Some(e.to_string()),
        }
        cx.notify();
    }

    fn confirm_service_action(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.offline.is_some() {
            return;
        }
        let desk = self.shown.clone();
        let Some(form) = self.connection_mut() else {
            return;
        };
        match form.editor.confirmation.take() {
            Some(Confirmation::Replace(next)) => form.load(next, w, cx),
            Some(Confirmation::Delete) => {
                let Some(old) = &form.editor.original else {
                    return;
                };
                let name = form.provider.name;
                match desk.delete_service(name, old) {
                    Ok(()) => {
                        form.rebind(Provider::probe(&desk, name));
                        form.load(form.provider.services.first().cloned(), w, cx);
                        form.status = Some("已删除本机服务。会话记录和原程序配置均保留。".into());
                    }
                    Err(e) => form.problem = Some(e.to_string()),
                }
            }
            None => return,
        }
        cx.notify();
    }

    fn test_connection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let desk = self.shown.clone();
        let Some(form) = self.connection_mut() else {
            return;
        };
        if form.lookup.is_some() {
            return;
        }
        let existing = if form.personal {
            let Some(label) = form.provider.account.label(form.choice) else {
                return;
            };
            Some(label.to_owned())
        } else {
            None
        };
        let address = if !form.local_probe() {
            None
        } else if form.personal {
            form.existing_address()
        } else {
            Some(form.editor.endpoint.read(cx).value().to_string())
        };
        let name = form.provider.name;
        let source = form.editor.endpoint.clone();
        form.reset_status();
        form.lookup = Some(cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if let Some(label) = existing {
                        let choices = desk.existing_models(name).map_err(|e| e.to_string())?;
                        if !choices.contains(&label) {
                            return Err("配置已变化，请重新检测。".to_owned());
                        }
                    }
                    address
                        .map(|url| Desk::available_models(&url).map_err(|e| e.to_string()))
                        .transpose()
                })
                .await;
            let _ = this.update_in(cx, |app, w, cx| {
                let Some(form) = app
                    .settings
                    .as_mut()
                    .and_then(|s| s.connections.as_mut())
                    .and_then(|panel| panel.forms.iter_mut().find(|f| f.editor.endpoint == source))
                else {
                    return;
                };
                form.lookup = None;
                match result {
                    Ok(Some(ids)) => {
                        if !form.personal {
                            if let [id] = ids.as_slice()
                                && form.editor.model.read(cx).value().is_empty()
                            {
                                form.editor
                                    .model
                                    .update(cx, |input, cx| input.set_value(id.clone(), w, cx));
                            }
                            form.choices = ids;
                        }
                        form.status = Some("已连通本机服务并取得模型列表。未发送提问。".into());
                    }
                    Ok(None) => {
                        form.status = Some("配置可读取，模型与地址一致。未测试远程连接。".into())
                    }
                    Err(e) => form.problem = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Editor {
    fn refresh_default(&mut self, provider: &Provider) {
        if let Some(old) = &mut self.original
            && let Some(current) = provider.services.iter().find(|s| {
                s.id == old.id
                    && s.endpoint == old.endpoint
                    && s.name == old.name
                    && s.model == old.model
            })
        {
            old.default = current.default;
        }
    }
}
mod view;
