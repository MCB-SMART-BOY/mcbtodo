use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Fields {
    pub name: String,
    pub url: String,
    pub model: String,
    pub default: bool,
}

impl From<&ModelService> for Fields {
    fn from(s: &ModelService) -> Self {
        Self {
            name: s.name.clone(),
            url: s.endpoint.clone(),
            model: s.model.clone(),
            default: s.default,
        }
    }
}

impl Fields {
    pub fn endpoint(&self) -> &str {
        self.url.trim().trim_end_matches('/')
    }

    pub fn probe(&self) -> Result<Op> {
        let endpoint = self.endpoint();
        ensure!(!endpoint.is_empty(), "请填写本机回环地址");
        Ok(Op::Probe {
            url: Some(endpoint.into()),
            existing: None,
        })
    }

    pub fn choice(&self, name: &str, prior: Option<&ModelService>) -> Result<AgentSelection> {
        let agent = name.to_owned();
        let url = self.endpoint().to_owned();
        let model = self.model.trim().to_owned();
        ensure!(
            !url.is_empty() && !model.is_empty(),
            "请先填写本机回环地址和模型 ID"
        );
        Ok(match prior.filter(|s| s.endpoint == url) {
            Some(s) => AgentSelection::Service {
                agent,
                service: s.id,
                endpoint: url,
                model,
            },
            None => AgentSelection::Once { agent, url, model },
        })
    }
}

pub(super) struct Editor {
    pub previous: Option<ModelService>,
    pub fields: Fields,
    original: Fields,
    pub field: usize,
    pub models: Vec<String>,
    pub selected: Option<usize>,
    replace_url: bool,
}

impl Editor {
    pub fn blank() -> Self {
        let mut editor = Self::new(
            None,
            Fields {
                url: "http://127.0.0.1:1234/v1".into(),
                ..Fields::default()
            },
        );
        editor.replace_url = true;
        editor
    }
    pub fn unsaved(&self) -> bool {
        self.fields != self.original
    }

    pub fn new(previous: Option<ModelService>, fields: Fields) -> Self {
        Self {
            previous,
            original: fields.clone(),
            fields,
            field: 0,
            models: vec![],
            selected: None,
            replace_url: false,
        }
    }

    pub fn detected(&mut self, models: Vec<String>) {
        if let [one] = models.as_slice()
            && self.fields.model.is_empty()
        {
            self.fields.model.clone_from(one);
        }
        self.field = 2;
        self.selected = None;
        self.models = models;
    }

    fn text(&mut self, event: &Event) -> Result<()> {
        let field = match self.field {
            0 => &mut self.fields.name,
            1 => &mut self.fields.url,
            _ => &mut self.fields.model,
        };
        let old = field.clone();
        let replace = self.field == 1
            && self.replace_url
            && (matches!(event, Event::Paste(_))
                || matches!(event, Event::Key(k) if matches!(k.code,Char(_)) && !k.modifiers.intersects(KeyModifiers::ALT|KeyModifiers::CONTROL)));
        if replace {
            let mut first = String::new();
            append(&mut first, event)?;
            *field = first;
            self.replace_url = false;
        } else {
            append(field, event)?;
        }
        if *field != old {
            if self.field == 1 {
                self.replace_url = false;
                self.models.clear();
            }
            self.selected = None;
        }
        Ok(())
    }
}

pub(super) fn append(field: &mut String, event: &Event) -> Result<()> {
    match event {
        Event::Paste(s) => {
            ensure!(
                escaped(s) == *s && s.len() + field.len() <= 1024,
                "请粘贴单行纯文本，限 1024 字节"
            );
            field.push_str(s);
        }
        Event::Key(key) if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if key.code == Char('u') {
                field.clear();
            }
        }
        Event::Key(key) if !key.modifiers.contains(KeyModifiers::ALT) => match key.code {
            Backspace => {
                field.pop();
            }
            Char(c) if !c.is_control() && field.len() + c.len_utf8() <= 1024 => field.push(c),
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

impl Panel {
    pub(super) fn edit(&mut self, event: Event) -> Result<Action> {
        let agent = self.agent();
        let editor = self.editor.as_mut().unwrap();
        let Event::Key(key) = event else {
            editor.text(&event)?;
            return Ok(Action::Draw);
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            Esc if editor.selected.is_some() => editor.selected = None,
            Esc if editor.unsaved() => return Ok(self.review(Op::Discard)),
            Esc => self.editor = None,
            Char('t') if ctrl => {
                let op = editor.fields.probe()?;
                return Ok(self.review(op));
            }
            Char('s') if ctrl => {
                ensure!(!editor.fields.name.trim().is_empty(), "请先填写服务名称");
                editor.fields.choice(agent, editor.previous.as_ref())?;
                let op = Op::Save(editor.previous.clone(), editor.fields.clone());
                return Ok(self.review(op));
            }
            Enter | Char('g') if ctrl => {
                let choice = editor.fields.choice(agent, editor.previous.as_ref())?;
                let op = self.selected(choice)?;
                return Ok(self.review(op));
            }
            Char('d') if ctrl => editor.fields.default = !editor.fields.default,
            Down | Up if !editor.models.is_empty() => {
                let last = editor.models.len() - 1;
                editor.selected = Some(match (key.code, editor.selected) {
                    (Down, Some(i)) => (i + 1).min(last),
                    (Down, None) => 0,
                    (_, Some(i)) => i.saturating_sub(1),
                    (_, None) => last,
                });
            }
            Enter if editor.selected.is_some() => {
                editor
                    .fields
                    .model
                    .clone_from(&editor.models[editor.selected.take().unwrap()]);
                editor.field = 2;
            }
            Enter if editor.field == 1 => {
                let op = editor.fields.probe()?;
                return Ok(self.review(op));
            }
            Tab | Down | Enter | BackTab | Up => {
                let next = if matches!(key.code, BackTab | Up) {
                    2
                } else {
                    1
                };
                editor.field = (editor.field + next) % 3;
                editor.selected = None;
            }
            _ => editor.text(&event)?,
        }
        Ok(Action::Draw)
    }
}
