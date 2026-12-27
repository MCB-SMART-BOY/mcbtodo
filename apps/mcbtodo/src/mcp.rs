//! Local MCP stdio adapter for the configured Vault.

mod daily;
mod failure;
#[cfg(unix)]
mod run;
mod tools;
#[cfg(unix)]
mod workspace;

use std::{
    io::{self, BufRead, BufWriter, Read as _, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use failure::Failure;
use mcbtodo_client::daemon_client;
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Map, Value, json};

const VERSION: &str = "2026-07-28";
const HANDSHAKE_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];
const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
const MAX_LINE_BYTES: usize = 64 * 1024;
const MIN_TOOL_INTERVAL: Duration = Duration::from_millis(50);

#[cfg(unix)]
pub(crate) fn serve_run(
    target: crate::workspace_cli::Target,
    timezone: Tz,
    paths: &WorkspacePaths,
    scope: mcbtodo_domain::Id,
    item: mcbtodo_domain::Id,
) -> Result<()> {
    let root = target.local_path().map(Path::to_owned).unwrap_or_default();
    let access = run::Access::connect(target, paths, scope, item)?;
    serve_stdio(Access::Run(access), &root, timezone, paths)
}

#[cfg(unix)]
pub(crate) fn serve_workspace(
    target: crate::workspace_cli::Target,
    timezone: Tz,
    paths: &WorkspacePaths,
    allow_plan_decisions: bool,
    scope: Option<mcbtodo_domain::Id>,
    allow_work_changes: bool,
    allow_scope_notes: bool,
) -> Result<()> {
    let root = target.local_path().map(Path::to_owned).unwrap_or_default();
    let access = workspace::Access::connect(
        target,
        paths,
        allow_plan_decisions,
        scope,
        allow_work_changes,
        allow_scope_notes,
    )?;
    serve_stdio(Access::Workspace(access), &root, timezone, paths)
}

#[cfg(unix)]
fn serve_stdio(access: Access, root: &Path, timezone: Tz, paths: &WorkspacePaths) -> Result<()> {
    Server {
        session: Session::Fresh,
        access,
        root,
        timezone,
        paths,
        last_tool_call: None,
    }
    .serve(io::stdin().lock(), io::stdout().lock())
}

pub(crate) fn serve(
    vault_path: &Path,
    timezone: Tz,
    paths: &WorkspacePaths,
    allow_daily_writes: bool,
) -> Result<()> {
    let root = vault_path
        .canonicalize()
        .context("opening the configured MCP Vault")?;
    ensure!(
        root.is_dir(),
        "the configured MCP Vault must be a directory"
    );
    serve_io(
        &root,
        timezone,
        paths,
        allow_daily_writes,
        io::stdin().lock(),
        io::stdout().lock(),
    )
}

fn serve_io(
    root: &Path,
    timezone: Tz,
    paths: &WorkspacePaths,
    allow_daily_writes: bool,
    input: impl BufRead,
    output: impl Write,
) -> Result<()> {
    let default_vault = daemon_client::owns_vault(paths, root)?;
    ensure!(
        !allow_daily_writes || default_vault,
        "--allow-daily-writes requires the Linux daemon's default Vault"
    );
    Server {
        session: Session::Fresh,
        access: Access::Markdown(default_vault.then_some(daily::Access { allow_daily_writes })),
        root,
        timezone,
        paths,
        last_tool_call: None,
    }
    .serve(input, output)
}

impl Server<'_> {
    fn serve(mut self, mut input: impl BufRead, output: impl Write) -> Result<()> {
        let mut output = BufWriter::new(output);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = (&mut input)
                .take((MAX_LINE_BYTES + 1) as u64)
                .read_until(b'\n', &mut line)?;
            if read == 0 {
                return Ok(());
            }
            ensure!(
                read <= MAX_LINE_BYTES,
                "MCP message exceeds the stdio limit"
            );
            if let Some(response) = self.handle(&line) {
                serde_json::to_writer(&mut output, &response)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Session {
    Fresh,
    Modern,
    Initializing,
    Ready,
}

struct Server<'a> {
    session: Session,
    access: Access,
    root: &'a Path,
    timezone: Tz,
    paths: &'a WorkspacePaths,
    last_tool_call: Option<Instant>,
}

enum Access {
    Markdown(Option<daily::Access>),
    #[cfg(unix)]
    Workspace(workspace::Access),
    #[cfg(unix)]
    Run(run::Access),
}

impl Server<'_> {
    // Re-check the selected Vault before a call can cross the daemon boundary.
    // A local session must not gain access if the default path is retargeted.
    fn check_vault(&self) -> Result<(), Failure> {
        match daemon_client::owns_vault(self.paths, self.root) {
            Ok(owned) if owned == matches!(self.access, Access::Markdown(Some(_))) => Ok(()),
            _ => Err(Failure::new(
                mcbtodo_client::workspace::Phase::NotSent,
                "root_changed",
                "reconnect",
                "Vault identity changed. Reopen the MCP connection.",
            )),
        }
    }

    fn handle(&mut self, line: &[u8]) -> Option<Value> {
        let message = match serde_json::from_slice::<Value>(line) {
            Ok(message) => message,
            Err(_) => return Some(rpc_error(&Value::Null, -32700, "Parse error")),
        };
        let id = message.get("id");
        let valid_id = id.is_none_or(|id| id.is_string() || id.is_i64() || id.is_u64());
        let method = message["method"].as_str();
        if !valid_id
            || method.is_none()
            || message["jsonrpc"] != "2.0"
            || message.get("result").is_some()
            || message.get("error").is_some()
        {
            let response_id = id.filter(|_| valid_id).unwrap_or(&Value::Null);
            return Some(rpc_error(response_id, -32600, "Invalid request"));
        }
        let method = method.expect("validated method");
        let params = &message["params"];
        if id.is_none()
            && method == "notifications/initialized"
            && self.session == Session::Initializing
            && (params.is_null() || params.is_object())
        {
            self.session = Session::Ready;
        }
        let id = id?;
        if message
            .get("params")
            .is_some_and(|params| !params.is_object())
        {
            return Some(rpc_error(id, -32602, "Expected an object for params"));
        }
        Some(self.request(id, method, params))
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) -> Value {
        // Keep session negotiation independent of Vault and tool permissions.
        let meta = &params["_meta"];
        if method == "initialize" && self.session == Session::Fresh {
            let Some(version) = params["protocolVersion"].as_str() else {
                return rpc_error(id, -32602, "Expected protocolVersion");
            };
            if !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return rpc_error(id, -32602, "Expected capabilities and clientInfo");
            }
            self.session = Session::Initializing;
            let chosen = if HANDSHAKE_VERSIONS.contains(&version) {
                version
            } else {
                HANDSHAKE_VERSIONS[0]
            };
            return rpc_result(
                id,
                json!({
                    "protocolVersion":chosen, "capabilities":{"tools":{}}, "serverInfo":server_info()
                }),
            );
        }
        let modern = match self.session {
            Session::Initializing if method != "ping" => {
                return rpc_error(id, -32600, "Expected notifications/initialized");
            }
            Session::Initializing | Session::Ready => false,
            Session::Fresh | Session::Modern => true,
        };
        if modern {
            let (Some(version), true) = (
                meta[PROTOCOL_VERSION].as_str(),
                meta[CLIENT_CAPABILITIES].is_object(),
            ) else {
                return rpc_error(
                    id,
                    -32602,
                    &format!("Expected MCP {VERSION} request metadata"),
                );
            };
            if version != VERSION {
                // Only a version identifier belongs in the requested field.
                if mcbtodo_domain::time::parse_date(version).is_err() {
                    return rpc_error(id, -32602, "Expected a YYYY-MM-DD protocol version");
                }
                return json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32022, "message": "Unsupported protocol version",
                    "data": {"supported": [VERSION], "requested": version}
                }});
            }
            self.session = Session::Modern;
        }

        let mut result = match method {
            "server/discover" if modern => json!({
                "supportedVersions": [VERSION],
                "capabilities": {"tools": {}},
            }),
            "ping" => json!({}),
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return rpc_error(id, -32602, "Invalid tools/list cursor");
                }
                let list = match &self.access {
                    #[cfg(unix)]
                    Access::Workspace(access) => access.list(),
                    #[cfg(unix)]
                    Access::Run(_) => run::list(),
                    Access::Markdown(daily) => {
                        let mut list = tools::list();
                        if let Some(access) = daily {
                            list.extend(access.list());
                        }
                        list
                    }
                };
                json!({"tools": list})
            }
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return rpc_error(id, -32602, "Expected a tool name");
                };
                let empty = Map::new();
                let arguments = match params.get("arguments") {
                    Some(Value::Object(arguments)) => arguments,
                    None => &empty,
                    _ => return rpc_error(id, -32602, "Expected an object for tool arguments"),
                };
                let response = match &self.access {
                    #[cfg(unix)]
                    Access::Workspace(access) => access.call(self, name, arguments),
                    #[cfg(unix)]
                    Access::Run(access) => access.call(name, arguments),
                    Access::Markdown(daily) => {
                        if let Some(last) = self.last_tool_call {
                            thread::sleep(MIN_TOOL_INTERVAL.saturating_sub(last.elapsed()));
                        }
                        self.last_tool_call = Some(Instant::now());
                        if let Some(tool) = daily.and_then(|access| access.named(name)) {
                            Some(
                                self.check_vault()
                                    .and_then(|()| tool.run(self.paths, arguments)),
                            )
                        } else {
                            tools::Tool::named(name).map(|tool| tool.run(self, arguments))
                        }
                    }
                };
                let Some(response) = response else {
                    return rpc_error(id, -32602, "Unknown tool");
                };
                match response {
                    Ok(data) => {
                        let mut content = vec![json!({"type": "text", "text": data.to_string()})];
                        if data["outcome"] == "confirmed" && !data["projection_warning"].is_null() {
                            content.push(json!({"type":"text","text":"Write confirmed. Refresh and inspect the work. Do not submit it again."}));
                        }
                        let mut result = json!({"content":content});
                        result["structuredContent"] = data;
                        result
                    }
                    Err(failure) => failure.result(),
                }
            }
            _ => return rpc_error(id, -32601, "Method not found"),
        };
        if modern {
            // Discovery depends on the launcher's authority. Never share its
            // catalog across callers or cache it beyond this process.
            if matches!(method, "server/discover" | "tools/list") {
                result["ttlMs"] = json!(0);
                result["cacheScope"] = json!("private");
            }
            result["resultType"] = json!("complete");
            result["_meta"] = json!({SERVER_INFO: server_info()});
        }
        rpc_result(id, result)
    }
}

fn server_info() -> Value {
    json!({"name": "mcbtodo", "version": env!("CARGO_PKG_VERSION")})
}

fn rpc_result(id: &Value, result: Value) -> Value {
    let mut response = json!({"jsonrpc":"2.0","id":id});
    response["result"] = result;
    response
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

#[cfg(test)]
mod tests;
