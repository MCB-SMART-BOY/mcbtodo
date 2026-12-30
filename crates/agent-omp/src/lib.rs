//! One isolated Oh My Pi v19.9.0 RPC session. See [upstream](https://github.com/can1357/oh-my-pi/tree/v19.9.0/packages/coding-agent/src/modes/rpc).
//! Independently implemented from rpc-client.ts (start, promptAndWait), rpc-mode.ts,
//! rpc-types.ts and config/models-config-schema-bundle.ts. Upstream MIT notice:
#![doc = include_str!("upstream-license.txt")]

mod frame;
mod session;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
pub use session::OmpSession;
use std::{fmt, fs, net::SocketAddr, path::Path};

#[derive(Debug)]
struct Failure(&'static str);
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OMP RPC ({})", self.0)
    }
}
impl std::error::Error for Failure {}
const INVALID: Failure = Failure("protocol");

/// Host IO errors retain their own classification. Never parse model text.
pub fn failure_code(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Failure>().map(|e| e.0)
}
fn provider_error(error: &Value) -> Failure {
    Failure(match error["httpStatus"].as_u64() {
        Some(401) => "auth",
        Some(408 | 504) => "timeout",
        Some(429) => "rate_limit",
        Some(500..=599) => "service",
        _ => "unknown",
    })
}

pub struct Launch {
    pub program: &'static str,
    pub args: Vec<String>,
}

fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with(['-', '/'])
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/+-".contains(&b))
}

fn loopback_base(base_url: &str) -> Result<&str> {
    let base = base_url.trim_end_matches('/');
    let authority = base.strip_prefix("http://").ok_or(INVALID)?;
    let (socket, path) = authority.split_once('/').unwrap_or((authority, ""));
    let addr = socket.parse::<SocketAddr>().map_err(|_| INVALID)?;
    ensure!(
        addr.ip().is_loopback()
            && addr.port() != 0
            && socket == addr.to_string()
            && path.split('/').all(|s| !matches!(s, "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))),
        INVALID
    );
    Ok(base)
}

fn models(base_url: &str, model: &str) -> Result<Value> {
    let base = loopback_base(base_url)?;
    ensure!(valid_model(model), Failure("model"));
    // v19.9.0 config/provider-endpoint-type.ts probes a custom provider
    // advertising openai-completions. custom-models.ts also accepts api on
    // the declared model, without guessing the server engine via HTTP GETs.
    Ok(json!({"providers":{"mcbtodo":{
    "baseUrl":base,"auth":"none","authHeader":false,
    "models":[{"api":"openai-completions","id":model,"name":model,"reasoning":false,"input":["text"],"supportsTools":false,
    "compat":{"supportsStore":false,"supportsDeveloperRole":false,"supportsReasoningEffort":false,"maxTokensField":"max_tokens"}}]
    }}}))
}

fn settings() -> Value {
    // model-registry.ts #addImplicitDiscoverableProviders registers these
    // three local discovery routes on Linux even with a static custom model.
    json!({
        "disabledProviders":["ollama","llama.cpp","lm-studio"],
        // v19.9.0 AgentSession.#createMagicKeywordNotices otherwise
        // prepends hidden custom messages even with an empty tool roster.
        "magicKeywords":{"enabled":false},
        "usage":{"refreshInterval":"off"},
        "retry":{"enabled":false,"maxRetries":0,"modelFallback":false,"usageAwareFallback":false,"waitForUsageReset":false},
        "compaction":{"enabled":false,"midTurnEnabled":false,"idleEnabled":false,"autoContinue":false},
        "providers":{"cacheWarming":"off","cacheRetention":"none"}
    })
}

/// The caller supplies a fresh private HOME, an empty cwd, clean environment
/// and network isolation. --offline alone is not a firewall.
pub fn prepare(home: &Path, base_url: &str, model: &str) -> Result<Launch> {
    let catalog = models(base_url, model)?;
    let root = home.join(".omp");
    fs::create_dir(&root)?;
    let agent = root.join("agent");
    fs::create_dir(&agent)?;
    // JSON is valid flow-style YAML. No interpolation of the model into YAML.
    fs::write(agent.join("models.yml"), catalog.to_string())?;
    fs::write(agent.join("config.yml"), settings().to_string())?;
    let mut args = vec![
        "--mode".into(),
        "rpc".into(),
        "--model".into(),
        format!("mcbtodo/{model}"),
    ];
    args.extend(
        [
            "--no-tools",
            "--no-extensions",
            "--no-session",
            "--no-skills",
            "--no-rules",
            "--no-context-files",
            "--no-title",
            "--no-lsp",
            "--no-pty",
            "--no-ui",
            "--no-prewalk",
            "--offline",
            "--untrusted-project",
            "--thinking",
            "off",
            "--system-prompt",
            "Answer the user's question directly in plain text. No tools are available.",
        ]
        .map(String::from),
    );
    Ok(Launch {
        program: "/usr/bin/omp",
        args,
    })
}

pub trait OmpIo {
    fn send(&mut self, frame: Value, is_prompt: bool) -> Result<()>;
    fn recv(&mut self) -> Result<Value>;
    fn delta(&mut self, text: &str) -> Result<()>;
    fn command_details(&mut self, _commands: &[Value]) -> Result<()> {
        Ok(())
    }
    fn commands(&mut self, _names: &[String]) -> Result<()> {
        Ok(())
    }
    fn model(&mut self, _model: &str) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub struct Answer {
    pub text: String,
    pub model: String,
    pub commands: Vec<String>,
    pub usage: Option<Value>,
}

pub fn abort_request() -> Value {
    json!({"id":"cancel","type":"abort"})
}

/// Bare builtin names from slash-commands/builtin-session.ts. Both handlers
/// only output a local report. In particular, stats starts a dashboard.
pub fn supports_command(name: &str) -> bool {
    matches!(name, "context" | "tools")
}

fn discover(io: &mut impl OmpIo, commands: &Value) -> Result<Vec<String>> {
    let mut details = vec![];
    let mut names = vec![];
    for c in commands.as_array().ok_or(INVALID)? {
        let name = c["name"].as_str().ok_or(INVALID)?;
        if c["source"] == "builtin" && supports_command(name) {
            names.push(name.to_owned());
            details.push(c.clone());
        }
    }
    io.command_details(&details)?;
    io.commands(&names)?;
    Ok(names)
}

// rpc-mode.ts discards the prompt ticket for a local builtin. No prompt_result
// follows. Hold the output until the server confirms it did not invoke an agent.
fn local_report(
    io: &mut impl OmpIo,
    model: &str,
    mut commands: Vec<String>,
    id: &str,
) -> Result<Answer> {
    let mut text = String::new();
    loop {
        let frame = receive(io, &mut commands, false)?;
        if frame["type"] == "command_output" {
            let part = frame["text"].as_str().ok_or(INVALID)?;
            ensure!(text.len() + part.len() <= frame::LINE, INVALID);
            text.push_str(part);
            continue;
        }
        response(&frame, "prompt", id)?;
        ensure!(frame["data"]["agentInvoked"] == false, INVALID);
        ensure!(!text.trim().is_empty(), Failure("incomplete"));
        io.delta(&text)?;
        return Ok(Answer {
            text,
            model: model.to_owned(),
            commands,
            usage: None,
        });
    }
}

fn receive(
    io: &mut impl OmpIo,
    commands: &mut Vec<String>,
    waiting_for_idle: bool,
) -> Result<Value> {
    loop {
        let f = frame::read(io)?;
        match f["type"].as_str().ok_or(INVALID)? {
            // The host can write abort_request concurrently with this reader.
            // An acknowledged host cancellation terminates either branch.
            "response"
                if f["id"] == "cancel" && f["command"] == "abort" && f["success"] == true =>
            {
                return Err(Failure("cancelled").into());
            }
            "available_commands_update" => {
                *commands = discover(io, &f["commands"])?;
            }
            "notice" if matches!(f["level"].as_str(), Some("info" | "warning")) => {}
            "queue_update" if session::empty_queue(&f) => {}
            // The watcher emits per activity stretch, not per request. An
            // unsolicited notification may cross a get_state or command reply.
            "session_settled" if !waiting_for_idle => {}
            "config_warnings_changed" => {}
            _ => return Ok(f),
        }
    }
}

fn response(f: &Value, command: &str, id: &str) -> Result<()> {
    ensure!(
        f["type"] == "response" && f["command"] == command && f["id"] == id,
        INVALID
    );
    ensure!(f["success"] != false, Failure("unknown"));
    ensure!(f["success"] == true, INVALID);
    Ok(())
}

fn query(
    io: &mut impl OmpIo,
    commands: &mut Vec<String>,
    command: &str,
    id: &str,
) -> Result<Value> {
    let mut request = json!({"type":command,"id":id});
    if command == "negotiate_protocol" {
        request["protocolVersion"] = json!(2);
    }
    io.send(request, false)?;
    let mut frame = receive(io, commands, false)?;
    response(&frame, command, id)?;
    Ok(frame["data"].take())
}

/// One prompt per fresh process. Only discovered read-only reports may use slash syntax.
pub fn run(io: &mut impl OmpIo, model: &str, prompt: &str) -> Result<Answer> {
    run_turn(io, model, prompt, None)
}

fn check_model(state: &Value, model: &str) -> Result<()> {
    let selected = &state["model"];
    ensure!(
        selected["provider"] == "mcbtodo"
            && selected["id"] == model
            && selected["api"] == "openai-completions",
        Failure("model")
    );
    Ok(())
}

// OMP 19.9.0 utils/file-mentions.ts uses ECMAScript /\s/, which
// includes BOM but excludes NEXT LINE (unlike Rust's is_whitespace).
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

// AgentSession.#promptWithMessage automatically reads @paths even with
// --no-tools. Break the match *before* RPC dispatch: backslash is not a
// mention boundary. Never consult the filesystem to disambiguate @names.
fn literal_prompt(input: &str) -> std::borrow::Cow<'_, str> {
    if !input.contains('@') {
        return input.into();
    }
    // A lone quoted "@" has no closing path delimiter after the @.
    let single = input.rfind('\'');
    let double = input.rfind('"');
    let mut out = String::new();
    let mut copied = 0;
    for (at, _) in input.match_indices('@') {
        if input[..at]
            .chars()
            .next_back()
            .is_some_and(|c| !js_space(c) && !r#"([{<"'`"#.contains(c))
        {
            continue;
        }
        let rest = &input[at + 1..];
        // Quoted references can span whitespace. Bare punctuation stripped
        // by extractFileMentions (e.g. a lone @ in parentheses) is harmless.
        // A later @ can itself acquire a backslash. Check the full
        // non-space run so this never turns punctuation into a path.
        let quoted = match rest.as_bytes().first() {
            Some(b'\'') => single,
            Some(b'"') => double,
            _ => None,
        }
        .is_some_and(|end| end > at + 2);
        if rest.starts_with('@')
            || !quoted
                && rest
                    .chars()
                    .take_while(|&c| !js_space(c))
                    .all(|c| r#")]}>.,;:!?"'`"#.contains(c))
        {
            continue;
        }
        out.push_str(&input[copied..at]);
        out.push('\\');
        copied = at;
    }
    if out.is_empty() {
        return input.into();
    }
    out.push_str(&input[copied..]);
    out.into()
}

fn run_turn(
    io: &mut impl OmpIo,
    model: &str,
    prompt: &str,
    mut live: Option<&mut OmpSession>,
) -> Result<Answer> {
    ensure!(valid_model(model), Failure("model"));
    ensure!(
        !prompt.trim().is_empty()
            && !prompt.trim_start().starts_with('!')
            && (!prompt.trim_start().starts_with('/')
                || prompt.strip_prefix('/').is_some_and(supports_command)),
        INVALID
    );
    let literal = literal_prompt(prompt);
    let prompt = literal.as_ref();
    let sequence = live.as_ref().map_or(0, |s| s.sequence());
    let id = |cmd: &str| {
        if sequence == 0 {
            cmd.to_owned()
        } else {
            format!("{cmd}-{sequence}")
        }
    };
    let prompt_id = id("prompt");
    let request = json!({"id":prompt_id,"type":"prompt","message":prompt});
    ensure!(request.to_string().len() < frame::LINE, INVALID);
    let mut commands = vec![];
    if sequence <= 1 {
        let ready = receive(io, &mut commands, false)?;
        ensure!(
            ready["type"] == "ready"
                && ready["protocolVersion"] == 1
                && ready["supportedProtocolVersions"]
                    .as_array()
                    .is_some_and(|v| v.contains(&json!(2)))
                && ready["maxFrameBytes"] == frame::LINE
                && ready["maxReassembledFrameBytes"] == frame::MAX,
            INVALID
        );
        ensure!(
            query(
                io,
                &mut commands,
                "negotiate_protocol",
                &id("negotiate_protocol")
            )?["protocolVersion"]
                == 2,
            INVALID
        );
    }
    let state = query(io, &mut commands, "get_state", &id("get_state"))?;
    check_model(&state, model)?;
    if let Some(session) = live.as_deref_mut() {
        session.verify(&state)?;
    } else {
        ensure!(
            state["isSettled"] == true
                && state["messageCount"] == 0
                && state["advisorEnabled"] == false,
            Failure("session")
        );
    }
    io.model(model)?;
    let catalog = query(
        io,
        &mut commands,
        "get_available_commands",
        &id("get_available_commands"),
    )?;
    commands = discover(io, &catalog["commands"])?;
    let local = prompt.strip_prefix('/');
    if let Some(name) = local {
        ensure!(commands.iter().any(|c| c == name), INVALID);
    }
    io.send(request, true)?;
    let mut answer = if local.is_some() {
        local_report(io, model, commands, &prompt_id)?
    } else {
        chat(io, model, commands, &prompt_id, prompt, live.as_deref_mut())?
    };
    if let Some(session) = live {
        let after = query(io, &mut answer.commands, "get_state", &id("after"))?;
        check_model(&after, model)?;
        session.verify(&after)?;
    }
    Ok(answer)
}

fn chat(
    io: &mut impl OmpIo,
    model: &str,
    mut commands: Vec<String>,
    prompt_id: &str,
    prompt: &str,
    mut live: Option<&mut OmpSession>,
) -> Result<Answer> {
    let mut turn = session::Turn::default();
    let mut ack = false;
    let mut settled = None;
    let mut ended = false;
    let mut final_message = None;
    let mut streamed = String::new();
    let mut message_id = None;
    while !ack || settled != Some(true) {
        let f = receive(io, &mut commands, settled == Some(false))?;
        if let Some(session) = live.as_deref_mut() {
            turn.observe(&f, session, prompt, model)?;
        }
        match f["type"].as_str().ok_or(INVALID)? {
            "response" => {
                response(&f, "prompt", prompt_id)?;
                ensure!(!ack && f["data"]["agentInvoked"] != false, INVALID);
                ack = true;
            }
            "agent_start" | "turn_start" | "turn_end" if !ended => {}
            "agent_end" => {
                ensure!(!ended, INVALID);
                ended = true;
            }
            "message_start" | "message_update" | "message_end" => {
                let m = &f["message"];
                if m["role"] == "user" {
                    continue;
                }
                ensure!(
                    m["role"] == "assistant" && !ended && final_message.is_none(),
                    INVALID
                );
                let id = f["messageId"].as_str().ok_or(INVALID)?;
                ensure!(
                    message_id.get_or_insert_with(|| id.to_owned()) == id,
                    INVALID
                );
                ensure!(
                    m["provider"] == "mcbtodo" && m["model"] == model,
                    Failure("model")
                );
                ensure!(
                    !m["content"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|b| b["type"] == "toolCall")),
                    INVALID
                );
                if f["type"] == "message_update" {
                    let event = &f["assistantMessageEvent"];
                    match event["type"].as_str().ok_or(INVALID)? {
                        "text_delta" => {
                            let text = event["delta"].as_str().ok_or(INVALID)?;
                            streamed.push_str(text);
                            io.delta(text)?;
                        }
                        "start" | "text_start" | "text_end" | "thinking_start"
                        | "thinking_delta" | "thinking_end" | "done" | "error" => {}
                        _ => return Err(INVALID.into()),
                    }
                } else if f["type"] == "message_end" {
                    final_message = Some(f);
                }
            }
            "prompt_result" => {
                ensure!(f["id"] == prompt_id && settled.is_none(), INVALID);
                match f["status"].as_str() {
                    Some("error") => return Err(provider_error(&f["error"]).into()),
                    Some("aborted") => return Err(Failure("cancelled").into()),
                    Some("completed") => ensure!(f["agentInvoked"] == true && ended, INVALID),
                    _ => return Err(INVALID.into()),
                }
                // RpcPromptResultFrame promises a follow-up only for false.
                // For true, go straight to the correlated post-turn get_state.
                settled = Some(f["sessionSettled"].as_bool().ok_or(INVALID)?);
            }
            "session_settled" if settled == Some(false) => settled = Some(true),
            _ => return Err(INVALID.into()),
        }
    }
    let frame = final_message.ok_or(Failure("incomplete"))?;
    let m = &frame["message"];
    match m["stopReason"].as_str() {
        Some("stop") => {}
        Some("length") => return Err(Failure("incomplete").into()),
        Some("aborted") => return Err(Failure("cancelled").into()),
        Some("error") => return Err(Failure("unknown").into()),
        _ => return Err(INVALID.into()),
    }
    let mut text = String::new();
    for block in m["content"].as_array().ok_or(INVALID)? {
        if block["type"] == "text" {
            text.push_str(block["text"].as_str().ok_or(INVALID)?);
        }
    }
    ensure!(!text.trim().is_empty(), Failure("incomplete"));
    let tail = text.strip_prefix(&streamed).ok_or(INVALID)?;
    if !tail.is_empty() {
        io.delta(tail)?;
    }
    let usage = m["usage"].as_object().map(|u| {
        Value::Object(
            u.iter()
                .filter(|(k, v)| {
                    matches!(
                        k.as_str(),
                        "input" | "output" | "cacheRead" | "cacheWrite" | "totalTokens"
                    ) && v.is_number()
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        )
    });
    Ok(Answer {
        text,
        model: model.to_owned(),
        commands,
        usage,
    })
}

#[cfg(test)]
mod tests;
