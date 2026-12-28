//! Real native clients and a disposable workspace. Only the model endpoint is
//! replayed. A successful tool reply must come back through the actual provider.
pub(crate) mod agents;
use super::{session::Lines, shell::Team, *};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read},
    net::{TcpListener, TcpStream},
};

const PRIMARY: &str = "qwen/qwen3.5-9b";
pub(super) const SECONDARY: &str = "qwen/qwen3.5-27b";
const CODEX: &str = "gpt-5";

pub(super) fn primary(agent: &str) -> &'static str {
    if agent == "codex" { CODEX } else { PRIMARY }
}

pub(crate) fn run(bin_dir: &Path) -> Result<()> {
    let scratch = private_dir(Path::new("/tmp"))?;
    let ws = Workspace::new(bin_dir, scratch.path())?;
    ws.cli(&["workspace", "init", "交流"])?;
    let _daemon = ws.start()?;
    let team = Team::create(&ws)?;
    let endpoint = replay()?;
    let path = ws.paths.config_path().with_file_name("shell-agents.toml");
    let dir = path.parent().context("config directory")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let config = json!({"agents":{
        "codex":{"program":"/usr/bin/codex","model":CODEX,"endpoint":endpoint},
        "opencode":{"program":"/usr/bin/opencode","model":PRIMARY,"endpoint":endpoint}
    }});
    fs::write(path, toml::to_string(&config)?)?;
    vault_root(&ws, &team).context("native Vault root access")?;
    for agent in ["codex", "opencode"] {
        existing(&ws, &team, agent, &endpoint).with_context(|| format!("{agent} existing"))?;
        conversation(&ws, &team.scope, agent).with_context(|| format!("{agent} conversation"))?;
        device_limits(&ws, &team, agent).with_context(|| format!("{agent} access limits"))?;
        collaborate(&ws, &team, agent).with_context(|| format!("{agent} plan"))?;
        println!(
            "{agent}: tool allowed, denied and revoked, stream stopped, history resumed, delegated plan applied and undone"
        );
    }
    // Root gets a separate thread. Queuing an /allow command in an ordinary
    // pipe must not approve anything or consume the next command as an answer.
    let output = ws.input(
        &["shell"],
        Some("/agent codex\n/ask ask-tool\n/allow 1\n/ask history\n"),
    )?;
    let replies = output
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    ensure!(
        replies.len() == 4
            && replies[0]["ok"] == true
            && replies[1]["ok"] == false
            && replies[1]["question_status"] == "unknown"
            && replies[2]["ok"] == false
            && replies[2]["question_status"].is_null()
            && replies[3]["question_status"] == "received"
            && text(&replies[3]["message"])?.contains("没有工具结果"),
        "plain pipe consent or scope leak: {output}"
    );
    // Both original provider histories must survive switching programs.
    let mut io = open(&ws, &team.scope, "codex")?;
    for agent in ["opencode", "codex"] {
        ensure!(io.turn(&format!("/agent {agent}"))?["ok"] == true);
        let restored = ask(&mut io, "history", Action::Read)?;
        ensure!(
            text(&restored["message"])?.contains("已恢复历史"),
            "switched agent lost its thread"
        );
    }
    io.finish()?;
    Ok(())
}

const TEST_KEY: &str = "MCB_PRIVATE_TEST_TOKEN";

// Only the files contain these markers. Never send them in a prompt or echo
// them in a reply, so a previous turn cannot simulate file discovery.
const VAULT_RULE: &str = "mcb-vault-rule-7f2ae0";
const SKILL_NAME: &str = "check-agenda-b28034";
const SKILL_DESCRIPTION: &str = "mcb-vault-skill-b28034";

fn vault_root(ws: &Workspace, team: &Team) -> Result<()> {
    let vault = ws.paths.vault_root();
    let skill = vault.join(".agents/skills").join(SKILL_NAME);
    fs::create_dir_all(&skill)?;
    fs::write(
        vault.join("AGENTS.md"),
        format!("# Agenda\n\n{VAULT_RULE}\n"),
    )?;
    fs::write(
        skill.join("SKILL.md"),
        format!(
            "---\nname: {SKILL_NAME}\ndescription: {SKILL_DESCRIPTION}\n---\n\nReview the day's agenda.\n"
        ),
    )?;
    let owner: Value = serde_json::from_str(&ws.cli(&["whoami"])?)?;
    let root = text(&owner["scope"])?;
    let (guest, identity) = shell::account(ws, root, "root-reviewer")?;
    ws.cli(&[
        "grant",
        text(&identity["user"]["id"])?,
        "--rights",
        "read,tool",
    ])?;
    let before = ws.cli(&["workspace", "head"])?;
    let status = |io: &mut Lines, cmd: &str, expected: &str| -> Result<()> {
        let reply = io.turn(cmd)?;
        ensure!(
            reply["ok"] == true
                && text(&reply["message"])?.contains("/work")
                && text(&reply["message"])?.contains(expected),
            "{cmd}: {reply}"
        );
        Ok(())
    };
    let isolated = |io: &mut Lines| -> Result<()> {
        let answer = ask(io, "vault-probe-isolated", Action::Read)?;
        ensure!(
            text(&answer["message"])?.contains("无规则，无技能"),
            "Vault contents or trusted history visible in isolation: {answer}"
        );
        Ok(())
    };
    let mut io = open(ws, root, "codex")?;
    status(&mut io, "/agent-root", "关闭")?;
    isolated(&mut io)?;
    status(&mut io, "/agent-root trust", "开启")?;
    io.finish()?;

    // Distinguish a named reader of the root from the owner in a child
    // scope. Neither may inherit the owner's trust or enable it themselves.
    for (client, scope) in [(&guest, root), (ws, team.scope.as_str())] {
        let mut io = open(client, scope, "codex")?;
        status(&mut io, "/agent-root", "关闭")?;
        let denied = io.turn("/agent-root trust")?;
        ensure!(denied["ok"] == false, "unexpected Vault access: {denied}");
        isolated(&mut io)?;
        io.finish()?;
    }

    let mut io = open(ws, root, "codex")?;
    status(&mut io, "/agent-root", "开启")?;
    for agent in ["codex", "opencode"] {
        ensure!(io.turn(&format!("/agent {agent}"))?["ok"] == true);
        let answer = ask(&mut io, "vault-probe-trusted", Action::Read)?;
        ensure!(
            text(&answer["message"])?.contains("有规则，有技能"),
            "expected fresh {agent} history with Vault guidance and skill metadata: {answer}"
        );
    }
    status(&mut io, "/agent-root off", "关闭")?;
    isolated(&mut io)?;
    io.finish()?;
    let mut io = open(ws, root, "codex")?;
    status(&mut io, "/agent-root", "关闭")?;
    isolated(&mut io)?;
    io.finish()?;
    ensure!(
        ws.cli(&["workspace", "head"])? == before,
        "Vault head changed"
    );
    println!(
        "codex and opencode: owner-only Vault guidance and skill discovery, isolated after off"
    );
    Ok(())
}

pub(super) fn fixture(ws: &Workspace, agent: &str, endpoint: &str) -> Result<(PathBuf, String)> {
    let home = ws.paths.home_dir();
    let (path, config) = if agent == "codex" {
        (
            home.join(".codex/config.toml"),
            format!(
                "model=\"{CODEX}\"\nmodel_provider=\"sample\"\n[model_providers.sample]\nname=\"Local\"\nwire_api=\"responses\"\nbase_url=\"{endpoint}\"\n"
            ),
        )
    } else {
        (
            home.join(".config/opencode/opencode.json"),
            json!({
                "model":"sample/primary",
                "provider":{"sample":{"npm":"@ai-sdk/openai-compatible","options":{
                    "baseURL":endpoint,"apiKey":TEST_KEY},"models":{
                        "primary":{"modelID":PRIMARY},"secondary":{"modelID":SECONDARY}
                    }}}
            })
            .to_string(),
        )
    };
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, &config)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    if agent == "codex" {
        // This unrelated login must not be forwarded to the custom service.
        let auth = path.with_file_name("auth.json");
        fs::write(&auth, json!({"OPENAI_API_KEY":TEST_KEY}).to_string())?;
        fs::set_permissions(auth, fs::Permissions::from_mode(0o600))?;
    }
    Ok((path, config))
}

fn existing(ws: &Workspace, team: &Team, agent: &str, endpoint: &str) -> Result<()> {
    let (path, config) = fixture(ws, agent, endpoint)?;
    let choose = format!("/agent {agent} --existing");
    let mut peer = open(&team.peer, &team.scope, agent)?;
    let rejected = peer.turn(&choose)?;
    ensure!(
        rejected["ok"] == false && text(&rejected["error"])?.contains("所有者"),
        "peer: {rejected}"
    );
    peer.finish()?;
    let mut io = open(ws, &team.scope, agent)?;
    let selected = io.turn(&choose)?;
    ensure!(
        selected["ok"] == true && text(&selected["message"])?.contains(endpoint),
        "existing: {selected}"
    );
    io.finish()?;
    let mut io = open(ws, &team.scope, agent)?;
    let response = ask(&mut io, "personal-probe", Action::Read)?;
    let model = primary(agent);
    ensure!(
        text(&response["message"])?.ends_with(&format!("仅限对话 · {model}")),
        "personal turn: {response}"
    );
    ensure!(io.turn(&format!("/focus {}", team.item))?["ok"] == true);
    let draft = ask(&mut io, "--focus plan-due", Action::Read)?;
    let id = text(&draft["plan"])?;
    let saved = ws.json(&["--scope", &team.scope, "plan", "show", id])?;
    ensure!(
        saved["status"] == "draft"
            && ws.json(&["show", &team.item])?["rows"][0]["item"]["due"].is_null(),
        "unreviewed plan modified work"
    );
    if agent == "codex" {
        ensure!(
            fs::read(path.with_file_name("auth.json"))?
                == serde_json::to_vec(&json!({"OPENAI_API_KEY":TEST_KEY}))?,
            "login changed"
        );
    }
    ensure!(
        fs::read_to_string(&path)? == config,
        "original settings changed"
    );
    fs::write(&path, config.replace("sample", "changed"))?;
    let refused = ask(&mut io, "personal-probe", Action::Unauthorized)?;
    ensure!(
        text(&refused["error"])?.contains("变化"),
        "changed config: {refused}"
    );
    ensure!(io.turn(&format!("/agent {agent} --local"))?["ok"] == true);
    io.finish()?;
    check_secret(&ws.paths.state_dir())?;
    check_secret(&ws.paths.vault_root())?;
    println!(
        "{agent}: existing model, restart, no borrowed login or persisted token, changed provider blocked"
    );
    Ok(())
}

fn check_secret(path: &Path) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            check_secret(&entry.path())?;
        }
        if entry.file_type()?.is_file() {
            ensure!(
                !fs::read(entry.path())?
                    .windows(TEST_KEY.len())
                    .any(|w| w == TEST_KEY.as_bytes()),
                "token in {:?}",
                entry.path()
            );
        }
    }
    Ok(())
}

fn independent_rights(ws: &Workspace, scope: &str, agent: &str) -> Result<()> {
    let (peer, identity) = shell::account(ws, scope, &format!("{agent}-reviewer"))?;
    let uid = text(&identity["user"]["id"])?;
    let issue = |rights: &str| -> Result<Value> {
        Ok(serde_json::from_str(&ws.cli(&[
            "--scope", scope, "grant", uid, "--rights", rights,
        ])?)?)
    };
    let decision = issue("read,decide")?;
    let mut io = open(&peer, scope, agent)?;
    no_shell(&mut io)?;
    io.finish()?;
    ws.cli(&["revoke", text(&decision["id"])?])?;
    let grant = issue("read,tool")?;
    let mut io = open(&peer, scope, agent)?;
    let allowed = ask(&mut io, "ask-tool", Action::Allow)?;
    ensure!(text(&allowed["message"])?.contains("执行成功"));
    ensure!(io.turn("/plan")?["ok"] == true);
    let preview = io.turn("/review")?;
    ensure!(
        preview["ok"] == true && text(&preview["message"])?.contains("只读预览"),
        "review: {preview}"
    );
    let forbidden = io.turn("/confirm")?;
    ensure!(
        forbidden["ok"] == false && text(&forbidden["error"])?.contains("decide"),
        "tool approval also allowed plan adoption: {forbidden}"
    );
    // The grant disappears between rendering the request and answering.
    io.send("/ask ask-tool")?;
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut revoked = false;
    loop {
        let v = io.receive(deadline)?;
        match v["event"].as_str() {
            Some("progress") => ensure!(
                !list(&v["message"]["tools"])?
                    .iter()
                    .any(|tool| tool["status"] == "completed"),
                "revoked command ran"
            ),
            Some("approval") => {
                ensure!(!revoked);
                ws.cli(&["revoke", text(&grant["id"])?])?;
                revoked = true;
                io.send(format!("/allow {}", v["id"]))?;
            }
            _ => {
                ensure!(
                    revoked && v["ok"] == false && v["question_status"] == "unknown",
                    "late approval accepted: {v}"
                );
                break;
            }
        }
    }
    io.finish()
}

fn open(ws: &Workspace, scope: &str, agent: &str) -> Result<Lines> {
    let mut command = ws.command("mcbtodo");
    command.args([
        "--scope",
        scope,
        "shell",
        "--events",
        "--date",
        "2026-12-18",
    ]);
    let mut io = Lines::spawn(command)?;
    let selected = io.turn(&format!("/agent {agent}"))?;
    ensure!(selected["ok"] == true, "select {agent}: {selected}");
    Ok(io)
}

#[derive(PartialEq)]
enum Action {
    Read,
    Allow,
    Deny,
    Unauthorized,
    Stop,
}

fn ask(io: &mut Lines, prompt: &str, action: Action) -> Result<Value> {
    io.send(format!("/ask {prompt}"))?;
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut controlled = false;
    let mut ran = false;
    let mut denied = false;
    loop {
        let v = io
            .receive(deadline)
            .with_context(|| format!("waiting for {prompt}"))?;
        match v["event"].as_str() {
            Some("progress") => {
                let msg = &v["message"];
                if action == Action::Stop && !controlled && text(&msg["text"])?.contains("正在核对")
                {
                    ensure!(
                        !text(&msg["text"])?.contains("意外完成"),
                        "no partial text before stop"
                    );
                    io.send("/stop")?;
                    controlled = true;
                }
                ran |= list(&msg["tools"])?
                    .iter()
                    .any(|t| t["status"] == "completed");
                denied |= list(&msg["tools"])?.iter().any(|t| t["status"] == "denied");
            }
            Some("approval") => {
                ensure!(
                    !controlled && text(&v["detail"])?.contains("mcb-probe"),
                    "unrequested tool: {v}"
                );
                let choice = match action {
                    Action::Allow => "allow",
                    Action::Deny => "deny",
                    _ => bail!("unexpected tool: {v}"),
                };
                io.send(format!(
                    "/{choice} {}",
                    v["id"].as_u64().context("approval id")?
                ))?;
                controlled = true;
            }
            Some(other) => bail!("unknown event {other}"),
            None => {
                ensure!(
                    v["ok"] == matches!(action, Action::Read | Action::Allow),
                    "{prompt}: {v}"
                );
                ensure!(
                    controlled == matches!(action, Action::Allow | Action::Deny | Action::Stop),
                    "no control event: {prompt}: {v}"
                );
                ensure!(
                    ran == (action == Action::Allow),
                    "tool outcome: {prompt}: {v}"
                );
                ensure!(
                    denied == (action == Action::Deny),
                    "wrong tool denial state: {prompt}: {v}"
                );
                return Ok(v);
            }
        }
    }
}

// The fixture sends an actual shell request when the native client offers
// shell. With no authority or a local block, the model must not see it.
fn no_shell(io: &mut Lines) -> Result<()> {
    let answer = ask(io, "ask-tool", Action::Read)?;
    ensure!(
        text(&answer["message"])?.contains("命令工具已关闭"),
        "unexpected tools: {answer}"
    );
    Ok(())
}

fn device_limits(ws: &Workspace, team: &Team, agent: &str) -> Result<()> {
    let before = ws.cli(&["workspace", "head"])?;
    let mut io = open(ws, &team.scope, agent)?;
    let set = |io: &mut Lines, flag: &str| -> Result<()> {
        let v = io.turn(&format!("/agent-access {flag}"))?;
        ensure!(
            v["ok"] == true && text(&v["message"])?.contains(flag),
            "toggle: {v}"
        );
        Ok(())
    };
    set(&mut io, "send off")?;
    io.finish()?;
    let mut io = open(ws, &team.scope, agent)?;
    let denied = ask(&mut io, "blocked", Action::Unauthorized)?;
    ensure!(denied["question_status"] == "not_sent", "send: {denied}");
    set(&mut io, "send on")?;
    set(&mut io, "focus off")?;
    let denied = ask(&mut io, "--focus blocked", Action::Unauthorized)?;
    ensure!(
        denied["question_status"] == "not_sent",
        "attachment: {denied}"
    );
    set(&mut io, "focus on")?;
    set(&mut io, "draft off")?;
    ensure!(io.turn(&format!("/focus {}", team.item))?["ok"] == true);
    let suggested = ask(&mut io, "--focus plan-due", Action::Read)?;
    ensure!(
        text(&suggested["message"])?.contains("未保存为草案"),
        "draft: {suggested}"
    );
    set(&mut io, "draft on")?;
    let history = ask(&mut io, "check-focus-history", Action::Read)?;
    ensure!(
        text(&history["message"])?.contains("含有工作附件"),
        "missing prior focus: {history}"
    );
    set(&mut io, "focus off")?;
    let redacted = ask(&mut io, "check-focus-history", Action::Read)?;
    ensure!(
        text(&redacted["message"])?.contains("无工作附件"),
        "attachment replay: {redacted}"
    );
    set(&mut io, "focus on")?;
    let resumed = ask(&mut io, "check-focus-history", Action::Read)?;
    ensure!(
        text(&resumed["message"])?.contains("含有工作附件"),
        "original conversation was not resumed: {resumed}"
    );
    // Another process changes the local rule while an approval is pending.
    // Restoring it must not bring the old one-shot approval back to life.
    let mut controls = open(ws, &team.scope, agent)?;
    io.send("/ask ask-tool")?;
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut revoked = false;
    loop {
        let v = io.receive(deadline)?;
        match v["event"].as_str() {
            Some("progress") => ensure!(
                !list(&v["message"]["tools"])?
                    .iter()
                    .any(|t| t["status"] == "completed"),
                "blocked tool ran"
            ),
            Some("approval") => {
                ensure!(!revoked);
                set(&mut controls, "tools off")?;
                set(&mut controls, "tools on")?;
                revoked = true;
                io.send(format!("/allow {}", v["id"]))?;
            }
            _ => {
                ensure!(
                    revoked && v["ok"] == false && v["question_status"] == "unknown",
                    "stale approval: {v}"
                );
                break;
            }
        }
    }
    io.finish()?;
    set(&mut controls, "tools off")?;
    no_shell(&mut controls)?;
    set(&mut controls, "tools on")?;
    controls.finish()?;
    ensure!(
        ws.cli(&["workspace", "head"])? == before,
        "device setting or denied draft modified the Vault"
    );
    println!(
        "{agent}: device limits persisted, suppressed tools and drafts, invalidated live approvals"
    );
    Ok(())
}

fn conversation(ws: &Workspace, scope: &str, agent: &str) -> Result<()> {
    let mut io = open(ws, scope, agent)?;
    let first = ask(&mut io, "history", Action::Read)?;
    ensure!(
        text(&first["message"])?.contains("没有工具结果"),
        "unexpected history: {first}"
    );
    let allowed = ask(&mut io, "ask-tool", Action::Allow)?;
    ensure!(
        text(&allowed["message"])?.contains("执行成功"),
        "tool output missing: {allowed}"
    );
    io.finish()?;
    let mut io = open(ws, scope, agent)?;
    let history = ask(&mut io, "history", Action::Read)?;
    ensure!(
        text(&history["message"])?.contains("已恢复历史"),
        "lost native session: {history}"
    );
    ask(&mut io, "ask-tool", Action::Deny)?;
    ask(&mut io, "slow", Action::Stop)?;
    ensure!(text(&io.turn("/recover")?["message"])?.contains("/ask slow"));
    io.send("/ask slow-crash")?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let frame = io.receive(deadline)?;
        ensure!(
            frame["event"] == "progress",
            "unexpected crash frame: {frame}"
        );
        if text(&frame["message"]["text"])?.contains("正在核对") {
            break;
        }
    }
    let concurrent = ws.input(&["--scope", scope, "shell"], Some("/agent local\n"))?;
    ensure!(
        concurrent.contains("另一窗口"),
        "concurrent turn was accepted"
    );
    drop(io); // A hard kill cannot run Desk's shutdown code.
    let mut io = open(ws, scope, agent)?;
    let previous = io.turn("/recover")?;
    ensure!(
        text(&previous["message"])?.contains("/ask slow-crash"),
        "missing interrupted question: {previous}"
    );
    let recovered = ask(&mut io, "history", Action::Read)?;
    ensure!(
        text(&recovered["message"])?.contains("已恢复历史"),
        "lost history after stop: {recovered}"
    );
    ensure!(io.turn("/chat-new 空白")?["ok"] == true);
    ensure!(io.turn(&format!("/agent {agent}"))?["ok"] == true);
    let fresh = ask(&mut io, "history", Action::Read)?;
    ensure!(
        text(&fresh["message"])?.contains("没有工具结果"),
        "another conversation leaked"
    );
    ensure!(io.turn("/switch 2")?["ok"] == true);
    let original = ask(&mut io, "history", Action::Read)?;
    ensure!(
        text(&original["message"])?.contains("已恢复历史"),
        "lost original conversation"
    );
    io.finish()
}

fn collaborate(ws: &Workspace, t: &Team, agent: &str) -> Result<()> {
    let mut io = open(&t.peer, &t.scope, agent)?;
    no_shell(&mut io)?;
    let focus = io.turn(&format!("/focus {}", t.item))?;
    ensure!(focus["ok"] == true, "focus: {focus}");
    let draft = ask(&mut io, "--focus plan-due", Action::Read)?;
    let id = text(&draft["plan"])?;
    let review = io.turn("/review")?;
    ensure!(
        review["ok"] == true && text(&review["message"])?.contains("2026-12-19"),
        "review: {review}"
    );
    let refused = io.turn("/confirm")?;
    ensure!(
        refused["ok"] == false && text(&refused["error"])?.contains("decide"),
        "delegated user self-approved: {refused}"
    );
    io.finish()?;
    let audit: Value = serde_json::from_str(&ws.cli(&["audit"])?)?;
    let receipt = list(&audit)?.last().context("missing receipt")?;
    ensure!(
        receipt["actor"]["grant"] == t.grant
            && receipt["actor"]["input"] == format!("agent:{agent}")
            && receipt["actor"]["user"] == draft["user"],
        "wrong actor"
    );
    independent_rights(ws, &t.scope, agent).context("independent authority and live revocation")?;
    let due =
        || -> Result<Value> { Ok(ws.json(&["show", &t.item])?["rows"][0]["item"]["due"].take()) };
    let plan = ws.json(&["--scope", &t.scope, "plan", "show", id])?;
    ensure!(plan["status"] == "draft" && due()?.is_null());
    let decide = |verb: &str, plan: &Value| {
        ws.json(&[
            "--scope",
            &t.scope,
            "plan",
            verb,
            id,
            "--proof",
            text(&plan["proof"])?,
        ])
    };
    let accepted = decide("apply", &plan)?;
    ensure!(accepted["status"] == "applied" && due()? == "2026-12-19");
    ensure!(decide("undo", &accepted)?["status"] == "undone" && due()?.is_null());
    Ok(())
}

// One fixture per short-lived smoke process, never a public service.
pub(super) fn replay() -> Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    thread::spawn(move || {
        for (id, mut stream) in listener.incoming().flatten().take(128).enumerate() {
            thread::spawn(move || {
                let _ = serve(&mut stream, id);
            });
        }
    });
    Ok(endpoint)
}

fn serve(io: &mut TcpStream, id: usize) -> Result<()> {
    io.set_read_timeout(Some(Duration::from_secs(8)))?;
    io.set_write_timeout(Some(Duration::from_secs(8)))?;
    let mut reader = BufReader::new(&*io).take(1 << 22);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        ensure!(headers.len() < 16384 && reader.read_line(&mut headers)? > 0);
    }
    if headers.starts_with("GET /v1/models ") {
        let body = json!({"data":[{"id":PRIMARY},{"id":SECONDARY},{"id":CODEX}]}).to_string();
        write!(
            io,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        return Ok(());
    }
    let len: usize = headers
        .lines()
        .find_map(|s| {
            s.to_ascii_lowercase()
                .strip_prefix("content-length:")?
                .trim()
                .parse()
                .ok()
        })
        .context("length")?;
    ensure!(len <= 1 << 22);
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    let req: Value = serde_json::from_slice(&body)?;
    let codex = headers.starts_with("POST /v1/responses ");
    ensure!(codex || headers.starts_with("POST /v1/chat/completions "));
    let messages = list(&req[if codex { "input" } else { "messages" }])?;
    let output = |m: &Value| m["type"] == "function_call_output" || m["role"] == "tool";
    let executed =
        |m: &Value| m["output"].to_string().contains("mcb-probe") || m["content"] == "mcb-probe";
    let result = messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user")
        .find(|m| output(m));
    let remembered = messages.iter().any(|m| output(m) && executed(m));
    let prompt = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    let has_shell = req["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|t| t["function"]["name"] == "shell" || t["name"] == "exec_command");
    let ask = has_shell && prompt.contains("ask-tool") && result.is_none();
    let slow = has_shell && prompt.contains("slow");
    let model = text(&req["model"])?;
    let chunks = if prompt.contains("vault-probe-") {
        let payload = std::str::from_utf8(&body)?;
        if payload.contains("vault-probe-isolated") && payload.contains("vault-probe-trusted") {
            ["跨模式", "历史混用"]
        } else {
            [
                if payload.contains(VAULT_RULE) {
                    "有规则"
                } else {
                    "无规则"
                },
                // Codex lists skill paths. OpenCode advertises descriptions
                // when its permission-gated skill tool is available.
                if payload.contains(SKILL_NAME) || payload.contains(SKILL_DESCRIPTION) {
                    "，有技能"
                } else {
                    "，无技能"
                },
            ]
        }
    } else if prompt.contains("check-focus-history") {
        let attachment = messages
            .iter()
            .any(|m| m["role"] == "user" && m["content"].to_string().contains("plan-due"));
        [
            "上下文",
            if attachment {
                "含有工作附件"
            } else {
                "无工作附件"
            },
        ]
    } else if prompt.contains("personal-probe") {
        let got_key = headers
            .lines()
            .any(|h| h.eq_ignore_ascii_case(&format!("Authorization: Bearer {TEST_KEY}")));
        // A correct request model used to coexist with a misleading "probe"
        // identity in the system prompt generated by the real OpenCode client.
        if has_shell || got_key == codex {
            ["未保护", "登录"]
        } else if !codex
            && messages.iter().any(|m| {
                m["role"] == "system"
                    && m["content"].as_str().is_some_and(|s| {
                        s.lines()
                            .any(|l| matches!(l.trim(), "- Name: probe" | "- Model ID: probe"))
                    })
            })
        {
            ["模型身份", "错误"]
        } else {
            ["仅限对话 · ", model]
        }
    } else if prompt.contains("plan-due") {
        [
            r#"{"message":"建议"#,
            r#"明天截止","edits":[{"action":"due","date":"2026-12-19"}]}"#,
        ]
    } else if !has_shell && prompt.contains("ask-tool") {
        ["命令工具", "已关闭"]
    } else if !has_shell {
        ["Scope", " 演练"] // OpenCode also generates a title in the background.
    } else if slow {
        ["正在核对。", "意外完成。"]
    } else if let Some(reply) = result {
        if executed(reply) {
            ["本次工具", "执行成功。"]
        } else {
            ["工具", "未执行。"]
        }
    } else if remembered {
        ["已恢复历史，", "找到 mcb-probe。"]
    } else {
        ["正在核对。", "没有工具结果。"]
    };
    let events = if codex {
        responses(id, ask, chunks)
    } else {
        completions(id, model, ask, chunks)
    };
    write!(
        io,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )?;
    for (index, event) in events.into_iter().enumerate() {
        if codex {
            writeln!(io, "event: {}", text(&event["type"])?)?;
        }
        write!(io, "data: {event}\n\n")?;
        io.flush()?;
        if !ask && index == if codex { 2 } else { 1 } {
            thread::sleep(Duration::from_millis(if slow { 15_000 } else { 200 }));
        }
    }
    if !codex {
        write!(io, "data: [DONE]\n\n")?;
    }
    Ok(())
}

fn responses(id: usize, ask: bool, chunks: [&str; 2]) -> Vec<Value> {
    let response = json!({"id":format!("resp_{id}")});
    let mut events = vec![json!({"type":"response.created","response":response})];
    let item = if ask {
        json!({"type":"function_call","name":"exec_command","arguments":json!({"cmd":"printf mcb-probe"}).to_string(),"call_id":format!("call_{id}"),"id":format!("fc_{id}")})
    } else {
        let msg = |s: &str| json!({"type":"message","id":format!("msg_{id}"),"role":"assistant","content":[{"type":"output_text","text":s}]});
        events.push(json!({"type":"response.output_item.added","item":msg("")}));
        events.extend(chunks.map(|s| json!({"type":"response.output_text.delta","delta":s})));
        msg(&chunks.concat())
    };
    events.push(json!({"type":"response.output_item.done","item":item}));
    events.push(json!({"type":"response.completed","response":response}));
    events
}

fn completions(id: usize, model: &str, ask: bool, chunks: [&str; 2]) -> Vec<Value> {
    let chunk = |delta: Value, reason: Option<&str>| json!({"id":format!("chatcmpl_{id}"),"object":"chat.completion.chunk","model":model,"created":1797657600,"choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
    let mut events = vec![chunk(json!({"role":"assistant","content":""}), None)];
    let reason = if ask {
        let args =
            json!({"description":"Show a local constant","command":"printf mcb-probe"}).to_string();
        events.push(chunk(json!({"tool_calls":[{"index":0,"id":format!("call_{id}"),"type":"function","function":{"name":"shell","arguments":args}}]}),None));
        "tool_calls"
    } else {
        events.extend(chunks.map(|s| chunk(json!({"content":s}), None)));
        "stop"
    };
    events.push(chunk(json!({}), Some(reason)));
    events
}
