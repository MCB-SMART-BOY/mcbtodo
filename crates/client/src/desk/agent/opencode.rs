//! Workbench bindings for the OpenCode stdio adapter and existing ACP profiles.
use super::{attachments, failure::Kind, native::Bridge};
use anyhow::Result;
use mcbtodo_agent_opencode::{self as opencode, Host, commands::Entry};
use serde_json::Value;

const _: () = assert!(opencode::APPROVAL_LIMIT == super::native::APPROVAL_LIMIT);

pub(super) fn run(
    io: &mut Bridge<'_>,
    session: Option<&str>,
    prompt: &str,
    model: &str,
) -> Result<()> {
    opencode::run(io, session, prompt, model).map_err(failure)
}
pub(super) fn run_acp(
    io: &mut Bridge<'_>,
    session: Option<&str>,
    prompt: &str,
    model: Option<&str>,
) -> Result<()> {
    opencode::run_acp(io, session, prompt, model).map_err(failure)
}

fn failure(error: anyhow::Error) -> anyhow::Error {
    use opencode::Kind as K;
    let Some(kind) = error.downcast_ref::<K>() else {
        return error;
    };
    let kind = match kind {
        K::Auth => Kind::Auth,
        K::Cancelled => Kind::Cancelled,
        K::Session => Kind::Session,
        K::Model => Kind::Model,
        K::Refusal => Kind::Refusal,
        K::Incomplete => Kind::Incomplete,
        K::Protocol => Kind::Protocol,
        K::Unknown => Kind::Unknown,
    };
    match error.downcast_ref::<&'static str>() {
        Some(stage) => kind.at(stage),
        None => error.context(kind),
    }
}

impl Host for Bridge<'_> {
    fn client_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
    fn cwd(&self) -> &str {
        Bridge::cwd(self)
    }
    fn send(&mut self, frame: Value) -> Result<()> {
        Bridge::send(self, frame)
    }
    fn recv(&mut self) -> Result<Value> {
        Bridge::recv(self)
    }
    fn blocks(&self, prompt: &str, image: bool) -> Result<Vec<Value>> {
        attachments::blocks(prompt, self.attachments, attachments::Wire::Acp { image })
    }
    fn session(&mut self, id: &str) -> Result<()> {
        Bridge::session(self, id)
    }
    fn confirmed_model(&mut self, model: &str) -> Result<()> {
        Bridge::confirmed_model(self, model)
    }
    fn foreground(&self) -> bool {
        Bridge::foreground(self)
    }
    fn replace_completions(&self, entries: Vec<Entry>) {
        self.control().replace_completions(entries)
    }
    fn delta(&mut self, text: &str) -> Result<()> {
        Bridge::delta(self, text)
    }
    fn tool(&mut self, id: &str, name: &str, status: &str, detail: &str) -> Result<()> {
        Bridge::tool(self, id, name, status, detail)
    }
    fn tools_allowed(&self) -> bool {
        self.access.tools
    }
    fn denied(&self) -> bool {
        Bridge::denied(self)
    }
    fn approve(&mut self, id: &str, name: &str, detail: &str) -> Result<bool> {
        Bridge::approve(self, id, name, detail)
    }
    fn cli_failed(&self) -> Result<bool> {
        Bridge::cli_failed(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;

    #[test]
    fn agent_failure_acp_preserves_categories_and_host_errors() {
        use opencode::Kind as K;
        for (kind, code) in [
            (K::Auth, "auth"),
            (K::Cancelled, "cancelled"),
            (K::Session, "session"),
            (K::Model, "model"),
            (K::Refusal, "refusal"),
            (K::Incomplete, "incomplete"),
            (K::Protocol, "protocol"),
            (K::Unknown, "unknown"),
        ] {
            let error = failure(anyhow::Error::new(kind).context("ACP 请求失败"));
            assert_eq!(Desk::agent_failure_code(&error), Some(code));
            assert_eq!(error.to_string(), "ACP 请求失败");
        }
        let err = failure(Kind::Timeout.at("timeout"));
        assert_eq!(Desk::agent_failure_code(&err), Some("timeout"));
    }

    #[test]
    fn opaque_acp_runtime_model_is_valid() -> Result<()> {
        super::super::native::validate_acp_model("$runtime|openai|mcb-test(openai)")
    }
}
