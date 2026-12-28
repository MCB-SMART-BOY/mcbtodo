//! One named executor on one assigned item. This catalog never includes
//! the generic workspace tools. The owner service checks every operation.
use super::{
    Failure,
    daily::{Tool, read, write},
    workspace,
};
use anyhow::{Result, ensure};
use mcbtodo_client::workspace::{
    AssignedRun, OperationEffect, Phase, RunOperation, ToolSession, WorkspaceError,
};
use mcbtodo_domain::{Id, workspace::access::Right};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Map, Value, json};

const TOOLS: &[Tool] = &[
    read(
        "run_status",
        "Check this assignment, its scope, readiness and current base. Start only when can_start is true. When can_finish is true, run identifies your active attempt.",
        &[],
        &[],
    ),
    write(
        "run_start",
        "Record a start on the assigned item. Save new request_id and run UUIDs before calling. Begin external work only after confirming this start. This tool does not launch a process.",
        &["base", "request_id", "run"],
        &[],
    ),
    write(
        "run_finish",
        "Report a result on your active run. Use a fresh request_id. Success sends the result for human review without completing the work. Share only a safe summary.",
        &["base", "request_id", "run", "success", "result"],
        &[],
    ),
    write(
        "run_stop",
        "Record that your active run stopped and why. Use a fresh request_id. This does not terminate any external process.",
        &["base", "request_id", "run", "reason"],
        &[],
    ),
    read(
        "run_receipt",
        "Check the original request_id, run and operation on this assignment. A missing receipt is inconclusive. Never resubmit automatically.",
        &["request_id", "run", "operation"],
        &[],
    ),
];

pub(super) fn list() -> Vec<Value> {
    TOOLS.iter().map(|tool| tool.description(field)).collect()
}

fn field(key: &str) -> Value {
    match key {
        "request_id" | "run" => json!({"type":"string","format":"uuid"}),
        "operation" => json!({"type":"string","enum":["start","finish","stop"]}),
        "success" => json!({"type":"boolean"}),
        "result" | "reason" => json!({
            "type":"string","minLength":1,
            "description":"Nonblank text without NUL, at most 8192 UTF-8 bytes. Exclude credentials and private conversations."
        }),
        _ => workspace::field(key),
    }
}

pub(super) struct Access {
    session: Box<ToolSession>,
    item: Id,
}

impl Access {
    pub(super) fn connect(
        target: crate::workspace_cli::Target,
        paths: &WorkspacePaths,
        scope: Id,
        item: Id,
    ) -> Result<Self> {
        ensure!(
            target.is_named() && !scope.is_nil() && !item.is_nil(),
            "the run channel requires a named session, scope and work item"
        );
        let session = Box::new(ToolSession::open(paths, target, Some(scope))?);
        let who = session.workspace().whoami()?;
        ensure!(
            !who.user.owner
                && who.session.is_some()
                && who.scope == scope
                && who.rights.contains(&Right::Read)
                && who.rights.contains(&Right::Write),
            "the run channel requires a non-management session with read and write access"
        );
        Ok(Self { session, item })
    }

    pub(super) fn call(
        &self,
        name: &str,
        args: &Map<String, Value>,
    ) -> Option<Result<Value, Failure>> {
        let tool = TOOLS.iter().find(|t| t.name == name)?;
        Some(
            tool.validate(args)
                .and_then(|()| self.execute(tool.name, args)),
        )
    }

    fn execute(&self, name: &str, args: &Map<String, Value>) -> Result<Value, Failure> {
        let mut client = self.session.workspace();
        let read_error = |error| {
            workspace::workspace_error(error, OperationEffect::ReadOnly, self.session.scope(), None)
        };
        if name == "run_status" {
            return Ok(json!(client.run_status(self.item).map_err(read_error)?));
        }

        let id = |key: &'static str| {
            args[key]
                .as_str()
                .and_then(|s| Id::parse_str(s).ok())
                .filter(|v| !v.is_nil())
                .ok_or_else(|| Failure::invalid(key))
        };
        let request_id = id("request_id")?;
        let run = id("run")?;
        if name == "run_receipt" {
            let operation: RunOperation = serde_json::from_value(args["operation"].clone())
                .map_err(|_| Failure::invalid("operation"))?;
            return match client
                .run_receipt(self.item, request_id, run, operation)
                .map_err(read_error)?
            {
                Some(receipt) => Ok(json!(receipt)),
                None => Err(uncertain(
                    request_id,
                    run,
                    operation,
                    json!("receipt_unavailable"),
                )),
            };
        }

        let base =
            serde_json::from_value(args["base"].clone()).map_err(|_| Failure::invalid("base"))?;
        let text = |key: &'static str| {
            args[key]
                .as_str()
                .filter(|v| !v.trim().is_empty() && v.len() <= 8192 && !v.contains('\0'))
                .map(str::to_owned)
                .ok_or_else(|| Failure::invalid(key))
        };
        let action = match name {
            "run_start" => AssignedRun::Start,
            "run_finish" => AssignedRun::Finish {
                success: args["success"]
                    .as_bool()
                    .ok_or_else(|| Failure::invalid("success"))?,
                result: text("result")?,
            },
            "run_stop" => AssignedRun::Stop {
                reason: text("reason")?,
            },
            _ => unreachable!("validated run catalog"),
        };
        let operation = action.operation();
        let receipt = client
            .submit_run(self.item, base, request_id, run, action)
            .map_err(|error| {
                let Some(e) = error.downcast_ref::<WorkspaceError>() else {
                    return uncertain(request_id, run, operation, json!("invalid_response"));
                };
                if e.phase == Phase::Unknown {
                    let code = e
                        .code
                        .map_or_else(|| json!(e.cause.as_str()), |code| json!(code));
                    return uncertain(request_id, run, operation, code);
                }
                workspace::workspace_error(
                    error,
                    OperationEffect::Receipt(request_id),
                    self.session.scope(),
                    None,
                )
            })?;
        Ok(json!(receipt))
    }
}

fn uncertain(request_id: Id, run: Id, operation: RunOperation, code: Value) -> Failure {
    let mut failure = Failure::new(
        Phase::Unknown,
        code,
        "check_receipt",
        "Use run_receipt with the original request_id, run, operation and same session. Ask the owner if still unresolved.",
    );
    failure.data["request_id"] = json!(request_id);
    failure.data["run"] = json!(run);
    failure.data["operation"] = json!(operation);
    failure
}
