use super::{
    Failure, PiLaunch, PiReply, PiRpc, command_metadata, is_read_only_command, request, session,
    turn,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;

/// One in-memory, exclusive Pi RPC connection. The host owns the child and
/// must discard both on error. No transcript is stored or replayed here.
pub struct PiSession {
    launch: PiLaunch,
    connection: Option<Connection>,
}

impl PiSession {
    pub(super) fn new(launch: PiLaunch) -> Self {
        Self {
            launch,
            connection: Some(Connection::new(true)),
        }
    }

    pub fn run(&mut self, io: &mut impl PiRpc, prompt: &str) -> Result<PiReply> {
        // Fail closed even if host code unwinds during a callback.
        let mut connection = self
            .connection
            .take()
            .context(Failure("session", "Pi 连接已失效"))?;
        let reply = connection.run(&self.launch, io, prompt)?;
        self.connection = Some(connection);
        Ok(reply)
    }
}

pub(super) fn single(launch: &PiLaunch, io: &mut impl PiRpc, prompt: &str) -> Result<PiReply> {
    Connection::new(false).run(launch, io, prompt)
}

pub(super) struct Binding {
    pub id: String,
    pub messages: u64,
    pub turns: u64,
}

struct Connection {
    retained: bool,
    binding: Option<Binding>,
    sequence: u64,
}

const CHANGED: Failure = Failure("session", "Pi 会话身份或上下文已改变");

impl Connection {
    fn new(retained: bool) -> Self {
        Self {
            retained,
            binding: None,
            sequence: 0,
        }
    }

    fn next_id(&mut self) -> Result<String> {
        self.sequence = self.sequence.checked_add(1).context(CHANGED)?;
        // The host may send the standalone req_6 abort once, then discard this child.
        let prefix = if self.retained { "live" } else { "req" };
        Ok(format!("{prefix}_{}", self.sequence))
    }

    fn verify(&mut self, launch: &PiLaunch, io: &mut impl PiRpc) -> Result<()> {
        let state = request(io, json!({"id":self.next_id()?,"type":"get_state"}))?;
        let model = &state["model"];
        ensure!(
            model["provider"] == "mcbtodo"
                && model["id"] == launch.model
                && model["api"] == "openai-completions"
                && model["baseUrl"] == launch.endpoint,
            Failure("model", "Pi 未选中指定的本机模型")
        );
        ensure!(
            state["isStreaming"] == false
                && state["isCompacting"] == false
                && state["sessionFile"].is_null()
                && state["messageCount"] == self.binding.as_ref().map_or(0, |b| b.messages)
                && state["pendingMessageCount"] == 0,
            Failure("session", "Pi 会话并非空闲临时会话")
        );

        if self.retained {
            let id = state["sessionId"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .context(CHANGED)?;
            ensure!(state["sessionName"].is_null(), CHANGED);
            match &self.binding {
                Some(binding) => {
                    ensure!(binding.id == id, CHANGED);
                    if binding.turns > 0 {
                        ensure!(state["autoCompactionEnabled"] == false, CHANGED);
                    }
                }
                None => {
                    self.binding = Some(Binding {
                        id: id.into(),
                        messages: 0,
                        turns: 0,
                    })
                }
            }
        }
        Ok(())
    }

    fn run(&mut self, launch: &PiLaunch, io: &mut impl PiRpc, prompt: &str) -> Result<PiReply> {
        let session_query = is_read_only_command(prompt);
        ensure!(
            session_query
                || (!prompt.trim().is_empty() && !prompt.trim_start().starts_with(['/', '!'])),
            "Pi 只支持文字提问或无参数的 /session"
        );
        self.verify(launch, io)?;
        io.model(&launch.model)?;
        let data = request(io, json!({"id":self.next_id()?,"type":"get_commands"}))?;
        let commands = data["commands"]
            .as_array()
            .context(Failure("protocol", "Pi 命令列表无效"))?
            .iter()
            .map(command_metadata)
            .collect::<Result<Vec<_>>>()?;
        io.commands(&commands)?;
        ensure!(
            commands.is_empty(),
            Failure("protocol", "Pi 临时会话加载了额外命令")
        );
        if session_query {
            return session::stats(io, &launch.model, &self.next_id()?, self.binding.as_ref());
        }
        request(
            io,
            json!({"id":self.next_id()?,"type":"set_auto_retry","enabled":false}),
        )?;
        request(
            io,
            json!({"id":self.next_id()?,"type":"set_auto_compaction","enabled":false}),
        )?;

        let (reply, added) = turn::run(io, prompt, &launch.model, &self.next_id()?)?;
        if let Some(binding) = self.binding.as_mut() {
            binding.messages = binding.messages.checked_add(added).context(CHANGED)?;
            binding.turns = binding.turns.checked_add(1).context(CHANGED)?;
            self.verify(launch, io)?;
        }
        Ok(reply)
    }
}
