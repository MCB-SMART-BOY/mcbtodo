//! Oh My Pi uses its own ready event, protocol negotiation and prompt result.
use super::pipes::Pipes;
use anyhow::Result;
use mcbtodo_agent_omp::OmpIo;
use serde_json::Value;

impl OmpIo for Pipes<'_> {
    fn send(&mut self, frame: Value, is_prompt: bool) -> Result<()> {
        self.write_frame(&frame, is_prompt)
    }
    fn recv(&mut self) -> Result<Value> {
        self.read_frame()
    }
    fn model(&mut self, model: &str) -> Result<()> {
        self.confirm(model)
    }
    fn delta(&mut self, text: &str) -> Result<()> {
        self.preview(text)
    }
    fn command_details(&mut self, commands: &[Value]) -> Result<()> {
        self.control.replace_completions(
            commands
                .iter()
                .filter_map(|item| {
                    let name = item["name"].as_str()?;
                    let description = item["description"].as_str().unwrap_or_default();
                    Some((format!("/{name}"), description.to_owned(), None))
                })
                .collect(),
        );
        Ok(())
    }
}

pub(super) fn run(io: &mut Pipes<'_>, model: &str, prompt: &str) -> Result<String> {
    let reply = mcbtodo_agent_omp::run(io, model, prompt);
    finish(io, reply)
}

pub(super) fn finish(
    io: &mut Pipes<'_>,
    reply: Result<mcbtodo_agent_omp::Answer>,
) -> Result<String> {
    match reply {
        Ok(answer) => {
            if let Some(u) = answer.usage
                && let (Some(input), Some(output), Some(total)) = (
                    u["input"].as_u64(),
                    u["output"].as_u64(),
                    u["totalTokens"].as_u64(),
                )
            {
                io.report(
                    input,
                    output,
                    u["cacheRead"].as_u64().unwrap_or_default(),
                    u["cacheWrite"].as_u64().unwrap_or_default(),
                    total,
                );
            }
            Ok(answer.text)
        }
        Err(error) => {
            io.abort(mcbtodo_agent_omp::abort_request());
            Err(error)
        }
    }
}
