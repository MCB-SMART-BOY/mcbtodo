//! Integration of a fresh Pi RPC turn with the device model binding.
use super::pipes::Pipes;
use anyhow::Result;
use mcbtodo_agent_pi::{PiCommand, PiLaunch, PiRpc};
use serde_json::Value;

impl PiRpc for Pipes<'_> {
    fn send(&mut self, frame: &Value, is_prompt: bool) -> Result<()> {
        self.write_frame(frame, is_prompt)
    }
    fn recv(&mut self) -> Result<Value> {
        self.read_frame()
    }
    fn model(&mut self, id: &str) -> Result<()> {
        self.confirm(id)
    }
    fn delta(&mut self, text: &str) -> Result<()> {
        self.preview(text)
    }
    fn commands(&mut self, commands: &[PiCommand]) -> Result<()> {
        // Builtins are handled by the Pi frontend, not get_commands.
        // Do not expose unexpected extensions as executable suggestions.
        if commands.is_empty() {
            self.control.replace_completions(
                mcbtodo_agent_pi::read_only_commands()
                    .iter()
                    .map(|c| {
                        (
                            c.name.to_owned(),
                            c.help.to_owned(),
                            c.argument_hint.map(str::to_owned),
                        )
                    })
                    .collect(),
            );
        }
        Ok(())
    }
}

pub(super) fn run(io: &mut Pipes<'_>, endpoint: &str, model: &str, prompt: &str) -> Result<String> {
    let launch = PiLaunch::new(endpoint, model)?;
    let reply = launch.run(io, prompt);
    finish(io, reply)
}

pub(super) fn finish(
    io: &mut Pipes<'_>,
    reply: Result<mcbtodo_agent_pi::PiReply>,
) -> Result<String> {
    match reply {
        Ok(answer) => {
            let u = answer.usage;
            io.report(
                u.input,
                u.output,
                u.cache_read,
                u.cache_write,
                u.total_tokens,
            );
            Ok(answer.text)
        }
        Err(error) => {
            io.abort(mcbtodo_agent_pi::abort());
            Err(error)
        }
    }
}
