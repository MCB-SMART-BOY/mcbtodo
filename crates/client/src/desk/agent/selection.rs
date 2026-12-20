//! Text-only switches are parsed once at the shell boundary. A typed choice
//! cannot smuggle another flag or change a stored default through its label.
use super::{AgentSelection, split};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_domain::Id;

#[derive(Clone, Copy)]
pub(super) enum Choice<'a> {
    Default,
    Local,
    Existing {
        label: &'a str,
        save: bool,
    },
    Model {
        endpoint: &'a str,
        model: &'a str,
        route: Route,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Route {
    Once,
    Save,
    Quick,
    Service(Id),
}

impl<'a> Choice<'a> {
    pub(super) fn text(options: &'a str) -> Result<Self> {
        let (flag, value) = split(options);
        Ok(match (flag, value) {
            ("", "") => Self::Default,
            ("--local", "") => Self::Local,
            ("--save-existing", "") => bail!("请指定已有模型"),
            ("--existing" | "--save-existing", label) => Self::Existing {
                label,
                save: flag == "--save-existing" || label.is_empty(),
            },
            ("--model" | "--service" | "--once" | "--save-model", args) => {
                let (route, args) = match flag {
                    "--service" => {
                        let (id, rest) = split(args);
                        (Route::Service(id.parse().context("服务标识无效")?), rest)
                    }
                    "--once" => (Route::Once, args),
                    "--save-model" => (Route::Save, args),
                    _ => (Route::Quick, args),
                };
                let (endpoint, model) = split(args);
                Self::Model {
                    endpoint,
                    model,
                    route,
                }
            }
            _ => bail!("无法识别模型选项"),
        })
    }

    pub(super) fn typed(choice: &'a AgentSelection) -> Result<(&'a str, Self)> {
        use AgentSelection::*;
        Ok(match choice {
            Select(agent) => (agent, Self::Default),
            Existing { agent, label } => {
                ensure!(!label.is_empty(), "请指定已有模型");
                (agent, Self::Existing { label, save: false })
            }
            Model {
                agent,
                endpoint,
                model,
            } => (
                agent,
                Self::Model {
                    endpoint,
                    model,
                    route: Route::Quick,
                },
            ),
            Service {
                agent,
                service,
                endpoint,
                model,
            } => (
                agent,
                Self::Model {
                    endpoint,
                    model,
                    route: Route::Service(*service),
                },
            ),
            Once { agent, url, model } => (
                agent,
                Self::Model {
                    endpoint: url,
                    model,
                    route: Route::Once,
                },
            ),
        })
    }
}
