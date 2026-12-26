use super::*;

/// Device state belongs to a particular authenticated account and generation.
/// Keep reads off the event thread, including executable and model discovery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Target {
    root: Id,
    epoch: Id,
    user: Id,
    session: Option<Id>,
    scope: Id,
    chat: Id,
    pub personal: bool,
}

impl Target {
    pub fn current(desk: &Desk) -> Self {
        Self {
            root: desk.view.cursor.root,
            epoch: desk.view.cursor.epoch,
            user: desk.user_id(),
            session: desk.session_id(),
            scope: desk.scope,
            chat: desk.conversation_id(),
            personal: accounts::local_owner(desk),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Stored {
    pub services: Vec<ModelService>,
    pub preferred: Option<String>,
}

impl Stored {
    fn load(desk: &Desk, agent: &str) -> Result<Self> {
        Ok(Self {
            services: desk.services(agent)?,
            preferred: desk.default_existing(agent),
        })
    }

    pub fn default_name(&self) -> Option<&str> {
        self.preferred.as_deref().or_else(|| {
            self.services
                .iter()
                .find(|s| s.default)
                .map(|s| s.name.as_str())
        })
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Provider {
    pub stored: Stored,
    pub storage_error: Option<String>,
    pub program_error: Option<String>,
    pub login_error: Option<String>,
    pub existing: Vec<String>,
    pub original: Option<String>,
    pub profile: Option<(String, String)>,
}

impl Provider {
    fn read(desk: &Desk, agent: &str, personal: bool) -> Self {
        let mut data = Self {
            program_error: desk.native_program(agent).err().map(|e| e.to_string()),
            ..Self::default()
        };
        match Stored::load(desk, agent) {
            Ok(stored) => data.stored = stored,
            Err(e) => {
                data.storage_error = Some(e.to_string());
                return data;
            }
        }
        if !data.stored.services.iter().any(|s| s.default) {
            data.profile = desk.local_model(agent);
        }
        if desk.agent_name() == agent
            && desk.active_service_id().is_none()
            && let (Some((model, false)), Some(endpoint)) =
                (desk.active_model(), desk.active_endpoint())
        {
            data.profile = Some((endpoint.to_owned(), model.to_owned()));
        }
        if !personal {
            data.login_error = Some("仅本机库主可用原程序的个人配置和独立终端".into());
        } else if data.program_error.is_none() {
            let default = desk.existing_model(agent);
            let mut choices = desk.existing_models(agent).unwrap_or_default();
            match default {
                Ok(label) => {
                    choices.retain(|name| *name != label);
                    choices.insert(0, label.clone());
                    data.original = Some(label);
                }
                Err(e) if choices.is_empty() => data.login_error = Some(e.to_string()),
                Err(_) => {}
            }
            data.existing = choices;
        }
        data
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct Catalogue {
    pub programs: Vec<AgentProgram>,
    pub program_error: Option<String>,
    pub providers: [Provider; 2],
    pub invalid: Option<String>,
}

impl Catalogue {
    fn read(desk: &Desk, personal: bool) -> Self {
        let mut data = Self {
            providers: AGENTS.map(|name| Provider::read(desk, name, personal)),
            invalid: desk.validate_active_service().err().map(|e| e.to_string()),
            ..Self::default()
        };
        match desk.agent_programs() {
            Ok(mut programs) => {
                programs.sort_by_key(|p| p.protocol == "tui");
                data.programs = programs;
            }
            Err(e) => data.program_error = Some(e.to_string()),
        }
        data
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(in crate::tui::desk) struct Request {
    pub(super) target: Target,
    pub(super) agent: &'static str,
    pub(super) before: Option<Stored>,
    pub(super) op: Op,
    pub(super) data: Option<Catalogue>,
    pub(super) models: Vec<String>,
    pub(super) saved: Option<Id>,
}

impl Request {
    pub(in crate::tui::desk) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        ensure!(
            Target::current(desk) == self.target,
            "账号、工作范围或会话已变化，请重新打开连接设置"
        );
        let agent = self.agent;
        if let Some(expected) = &self.before {
            ensure!(
                *expected == Stored::load(desk, agent)?,
                "连接或默认设置已在别处更改，请按 r 重新检测"
            );
        }
        match &self.op {
            Op::Discover => {}
            Op::Save(previous, fields) => {
                ensure!(
                    self.target.personal
                        || !fields.default
                        || self.before.as_ref().is_some_and(|s| s.preferred.is_none()),
                    "仅本机库主可替换个人配置的默认连接"
                );
                self.saved = Some(
                    desk.save_service(
                        agent,
                        previous.as_ref(),
                        &fields.name,
                        &fields.url,
                        &fields.model,
                        fields.default,
                    )?
                    .id,
                );
            }
            Op::Delete(previous) => desk.delete_service(agent, previous)?,
            Op::Preferred { label, clear } => {
                ensure!(self.target.personal, "仅本机库主可修改个人配置的默认选择");
                if *clear {
                    desk.clear_existing_default(agent, label)?;
                } else {
                    desk.set_default_existing(agent, label)?;
                }
            }
            Op::Probe { url, existing } => {
                if let Some(label) = existing {
                    ensure!(self.target.personal, "仅本机库主可核对个人配置");
                    ensure!(
                        desk.existing_models(agent)?.contains(label),
                        "原程序配置已变化，请重新检测"
                    );
                }
                if let Some(url) = url {
                    // Only the SDK validates the loopback destination and performs
                    // the explicit GET. No prompt, credentials, proxy or redirects.
                    self.models = Desk::available_models(url)?;
                }
                return Ok(());
            }
            Op::Select(program, selection) => {
                ensure!(!desk.confirm, "请先完成当前计划的核对，再选择连接");
                let Some(program) = program else {
                    ensure!(
                        *selection == AgentSelection::Select("local".into()),
                        "缺少已核对的程序"
                    );
                    return desk.execute(DeskAction::Agent(selection.clone()));
                };
                ensure!(
                    desk.agent_programs()?.contains(program),
                    "程序或协议已变化，请重新检测"
                );
                let valid = match selection {
                    AgentSelection::Select(name) => name == &program.name && direct(program),
                    AgentSelection::Existing { agent, .. } => {
                        self.target.personal && native(program, agent)
                    }
                    AgentSelection::Service { agent, .. } | AgentSelection::Once { agent, .. } => {
                        native(program, agent)
                    }
                    AgentSelection::Model { .. } => false,
                };
                ensure!(valid, "所选程序不支持此连接，或当前账号不可使用个人配置");
                return desk.execute(DeskAction::Agent(selection.clone()));
            }
            Op::Terminal(_) | Op::Discard => bail!("请在当前窗口核对"),
        }
        self.data = Some(Catalogue::read(desk, self.target.personal));
        Ok(())
    }
}

pub(super) fn native(p: &AgentProgram, agent: &str) -> bool {
    AGENTS.contains(&agent) && p.protocol == agent && p.name == agent
}

pub(super) fn direct(p: &AgentProgram) -> bool {
    matches!(p.protocol.as_str(), "acp" | "pi" | "cli" | "text" | "json")
}
