//! The sandbox runs the ordinary native binary. Treat its socket requests as
//! untrusted even after a shell command has passed the provider's own review.
mod dynamic;
mod summary;
mod transport;

use super::{APPROVAL_LIMIT, Bridge, Desk};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_domain::{
    Id,
    planning::{PlanRequest, PlanResponse, PlanStatus},
    workspace::{
        Action, Cursor,
        access::Right,
        service::{Command, Query, Reply},
    },
};
use mcbtodo_protocol::workspace::{self, ExchangeError, Failure, FailureCode, FailureReason};
use std::time::{Duration, Instant};

pub(super) struct Channel {
    transport: transport::Transport,
    writes: WriteState,
    cursor: Cursor,
    budget: usize,
    dispatched: bool,
}

impl Channel {
    pub(super) fn new(desk: &Desk, writes: bool) -> Result<Self> {
        Ok(Self {
            transport: transport::Transport::new(desk.zone)?,
            writes: WriteState {
                enabled: writes,
                unconfirmed: false,
            },
            cursor: desk.view.cursor.clone(),
            budget: 192,
            dispatched: false,
        })
    }

    pub(super) fn write_unconfirmed(&self) -> bool {
        self.writes.unconfirmed
    }

    pub(super) fn mount(&self, command: &mut std::process::Command) -> Result<()> {
        self.transport.mount(command)
    }

    pub(super) fn start_turn(&mut self) {
        self.dispatched = true;
    }
}

fn scoped(cmd: Command, scope: Id) -> Result<Command> {
    Ok(match cmd {
        Command::Scoped {
            scope: requested,
            operation,
        } => {
            ensure!(
                scope == requested && !matches!(*operation, Command::Scoped { .. }),
                "不能切换工作范围"
            );
            *operation
        }
        cmd => cmd,
    })
}

#[derive(PartialEq, Debug)]
enum Mode {
    Read,
    Daily,
    Draft,
    Decide,
}

fn classify(cmd: &Command, zone: &str, scope: Id) -> Result<Mode> {
    Ok(match cmd {
        Command::Capabilities | Command::Head | Command::Resolve { .. } => Mode::Read,
        Command::Query { timezone, .. } if timezone == zone => Mode::Read,
        Command::Daily {
            timezone,
            request,
            preview,
            ..
        } if timezone == zone => {
            // Filing and scheduling together is a desktop-only transaction.
            // A valid resident command does not by itself grant agent access.
            ensure!(
                !matches!(
                    request.actions.as_slice(),
                    [
                        Action::Inbox { present: false, .. },
                        Action::Schedule { .. }
                    ]
                ),
                "请在工作台核对收件和排期，或分开提交这两项操作"
            );
            ensure!(
                request.actions.iter().all(|a| match a {
                    Action::Add { home, .. } => *home == scope,
                    Action::Inbox { .. }
                    | Action::Schedule { .. }
                    | Action::Segments { .. }
                    | Action::Edit { .. }
                    | Action::Due { .. }
                    | Action::Done { .. }
                    | Action::Require { .. }
                    | Action::Reopen { .. }
                    | Action::Undo { .. } => true,
                    _ => false,
                }),
                "只允许当前范围内的日常工作操作"
            );
            if *preview { Mode::Read } else { Mode::Daily }
        }
        Command::Plan { timezone, request } if timezone == zone => match request {
            PlanRequest::Show { .. } | PlanRequest::List => Mode::Read,
            PlanRequest::Draft { source, .. } if source == "CLI" => Mode::Draft,
            PlanRequest::Apply { .. } | PlanRequest::Undo { .. } => Mode::Decide,
            _ => bail!("只支持查看、创建、采纳和撤回计划"),
        },
        _ => bail!("此操作未开放给会话。请使用当前时区的日常命令"),
    })
}

// CLI reads inside an agent process must not acquire the workbench's
// private execution labels, recorder identities or free-text outcomes.
fn agent_reply(mut reply: Reply) -> Reply {
    match &mut reply {
        Reply::View(view) => view.omit_execution(),
        Reply::Resolved { items, .. } => {
            for item in items {
                item.execution = Default::default();
            }
        }
        _ => {}
    }
    reply
}

fn exchange(session: &crate::Session, command: Command) -> Result<Reply, ExchangeError> {
    // A CLI bridge has no Workspace wrapper. Carry the scope read across
    // that boundary just like an ordinary SDK or MCP proposal.
    let command = match command {
        Command::Plan {
            timezone,
            request: PlanRequest::Draft { source, edits },
        } => {
            let request = match session.material.lock().expect("scope material").clone() {
                Some(basis) => PlanRequest::DraftFromNotes {
                    source,
                    edits,
                    basis,
                },
                None => PlanRequest::Draft { source, edits },
            };
            Command::Plan { timezone, request }
        }
        other => other,
    };
    let expected = match &command {
        Command::Plan { request, .. } => {
            Some(crate::plans::expected::Expected::for_request(request))
        }
        _ => None,
    };
    let reply = session.exchange(command)?;
    match expected {
        Some(plan) => plan.check(reply).map(Reply::Plan).map_err(|_| {
            ExchangeError::Unknown(mcbtodo_protocol::ProtocolError::Workspace(
                "invalid plan response".into(),
            ))
        }),
        None => Ok(agent_reply(reply)),
    }
}

// Once an authorized write loses its reply the bridge may still service
// reads, but may not admit any more writes in this turn.
struct WriteState {
    enabled: bool,
    // Sticky even when subsequent reads succeed. Disabling writes alone
    // (e.g. a failed refresh after a confirmed plan) is not uncertainty.
    unconfirmed: bool,
}

fn relay(error: ExchangeError, id: Option<Id>, mode: &Mode, state: &mut WriteState) -> Failure {
    if *mode != Mode::Read && matches!(error, ExchangeError::Unknown(_)) {
        state.enabled = false;
        state.unconfirmed = true;
    }
    match error {
        ExchangeError::Rejected(f) => f,
        ExchangeError::NotSent(_) => Failure::rejected(FailureCode::Unavailable, id),
        ExchangeError::Unknown(mcbtodo_protocol::ProtocolError::WorkspaceFailure(f)) => f,
        ExchangeError::Unknown(_) => Failure::unknown(FailureCode::Unavailable, id),
    }
}

// The outer error path runs only before forwarding a mutation. A failed
// preview may reject the command, but has not committed that command.
fn preflight(error: &anyhow::Error, id: Option<Id>) -> Failure {
    if let Some(reason) = error.downcast_ref::<FailureReason>() {
        return Failure::rejected(reason.code(), id).with_reason(*reason);
    }
    match error.downcast_ref::<ExchangeError>() {
        Some(ExchangeError::Rejected(f)) => Failure::from_owner(id, Some(f.code), f.reason),
        Some(_) => Failure::rejected(FailureCode::Unavailable, id),
        None => Failure::rejected(FailureCode::PermissionDenied, id),
    }
}

// Quotes make headings or line breaks in task titles unambiguous. Never
// silently shorten an approval. The same byte ceiling applies in the UI.
fn quoted(text: &str) -> Result<String> {
    Ok(serde_json::to_string(text)?)
}

fn plan_review(session: &crate::Session, timezone: &str, request: &PlanRequest) -> Result<String> {
    let (id, proof) = match request {
        PlanRequest::Draft { edits, .. } => return summary::draft(timezone, edits),
        PlanRequest::Apply { id, proof } | PlanRequest::Undo { id, proof } => (id, proof),
        _ => bail!("不支持的计划操作"),
    };
    let Reply::Plan(PlanResponse::Plan(plan)) = exchange(
        session,
        Command::Plan {
            timezone: timezone.into(),
            request: PlanRequest::Show { id: *id },
        },
    )?
    else {
        bail!("未取得计划预览");
    };
    let undo = matches!(request, PlanRequest::Undo { .. });
    let expected = if undo {
        PlanStatus::Applied
    } else {
        PlanStatus::Draft
    };
    ensure!(plan.status == expected, FailureReason::PlanDecided);
    ensure!(
        !proof.is_empty() && plan.proof == *proof,
        FailureReason::StalePlanProof
    );
    ensure!(plan.issues.is_empty(), FailureReason::PlanBlocked);
    summary::decision(&plan, timezone, undo)
}

impl Bridge<'_> {
    pub(in crate::desk::agent) fn cli_failed(&self) -> Result<bool> {
        self.cli
            .as_ref()
            .map_or(Ok(false), |cli| cli.transport.failed())
    }

    pub(super) fn expected_cursor(&self) -> &Cursor {
        if let Some(base) = &self.run_base {
            return base;
        }
        self.cli
            .as_ref()
            .map_or(&self.desk.view.cursor, |cli| &cli.cursor)
    }

    fn cli_session(&self, mode: &Mode) -> Result<crate::Session> {
        self.desk.turn.check()?;
        self.desk.validate_active_service()?;
        ensure!(
            !self.denied && self.desk.trusted_agent_root(self.access)?.is_some(),
            "本轮未授权"
        );
        let writable = self
            .desk
            .cli_access(self.access)
            .context("当前服务或授权不允许 CLI")?;
        let info = self.desk.identity()?;
        ensure!(
            info.rights.contains(&Right::Tool) && info.rights.contains(&Right::Read),
            "CLI 权限已撤销"
        );
        if mode != &Mode::Read {
            ensure!(
                writable && !self.focus && self.cli.as_ref().is_some_and(|c| c.writes.enabled),
                "本轮 CLI 仅可查询"
            );
            ensure!(
                &info.cursor == self.expected_cursor(),
                FailureReason::StaleVersion
            );
            let needed = match mode {
                Mode::Draft => Right::Draft,
                Mode::Decide => Right::Decide,
                _ => Right::Write,
            };
            ensure!(
                info.rights.contains(&needed) && (*mode == Mode::Daily || self.access.draft),
                "未授权此操作"
            );
        }
        let mut session = self.desk.sdk_session()?;
        session.client = session.client.with_input("cli");
        Ok(session)
    }

    fn cli_review(
        &mut self,
        id: &str,
        cmd: &Command,
        session: &crate::Session,
    ) -> Result<Option<Reply>> {
        let detail = match cmd {
            Command::Daily {
                request,
                timezone,
                confirm,
                ..
            } => {
                ensure!(
                    &request.base == self.expected_cursor(),
                    FailureReason::StaleVersion
                );
                let preview = exchange(
                    session,
                    Command::Daily {
                        request: request.clone(),
                        timezone: timezone.clone(),
                        preview: true,
                        confirm: None,
                    },
                )?;
                let Reply::Review(review) = preview else {
                    bail!("未取得操作预览");
                };
                // Overlaps are advisory. Keep batch and explicit proof checks
                // in addition to the local approval required for every write.
                let batch = request.actions.iter().any(|a| matches!(a, Action::Done {items} | Action::Reopen {items} if items.len() > 1));
                if (batch || confirm.is_some()) && confirm.as_ref() != Some(&review.proof) {
                    return Ok(Some(Reply::Review(review)));
                }
                ensure!(
                    review.base == request.base && review.request_id == request.request_id,
                    "预览与请求不符"
                );
                summary::daily(&request.actions, timezone, &review, &self.desk.view)?
            }
            Command::Plan { request, timezone } => plan_review(session, timezone, request)?,
            _ => bail!("非日常写入"),
        };
        ensure!(
            detail.len() <= APPROVAL_LIMIT,
            "操作过长，无法完整显示，请在工作台审阅"
        );
        let name = "mcbtodo · 变更确认";
        self.tool(id, name, "running", &detail)?;
        ensure!(self.approve(id, name, &detail)?, "已拒绝写入");
        Ok(None)
    }

    fn preview_cli(
        &mut self,
        id: &str,
        actions: &[Action],
        review: &mcbtodo_domain::workspace::service::DailyReview,
    ) -> Result<()> {
        let summary = summary::daily(actions, self.desk.zone.name(), review, &self.desk.view)?;
        let detail = format!("仅预览，未提交更改\n{summary}");
        self.tool(
            id,
            "mcbtodo · 预览",
            "completed",
            if detail.len() <= APPROVAL_LIMIT {
                &detail
            } else {
                "仅预览，未提交更改。内容过长，请在工作台核对。"
            },
        )
    }

    fn dispatch_cli(&mut self, cmd: Command) -> Result<Result<Reply, Failure>> {
        let cmd = scoped(cmd, self.desk.scope)?;
        let mode = classify(&cmd, self.desk.zone.name(), self.desk.scope)?;
        let key = workspace::request_id(&cmd);
        let session = self.cli_session(&mode)?;
        let id = format!("cli-{}", Id::new_v4());
        if mode == Mode::Read {
            let calendar = match &cmd {
                Command::Query {
                    query: Query::Calendar { through },
                    limit,
                    ..
                } => Some((Some(*through), *limit)),
                Command::Query {
                    query: Query::Today,
                    limit,
                    ..
                } => Some((None, *limit)),
                _ => None,
            };
            let actions = match &cmd {
                Command::Daily { request, .. } => Some(request.actions.clone()),
                _ => None,
            };
            let result = exchange(&session, cmd)
                .map_err(|e| relay(e, key, &mode, &mut self.cli.as_mut().unwrap().writes));
            if let (Some((through, limit)), Ok(Reply::View(view))) = (calendar, &result)
                && let Some(summary) = summary::calendar(view, through.unwrap_or(view.date), limit)
            {
                self.tool(&id, "mcbtodo · 日历统计", "completed", &summary)?;
            }
            if let (Some(actions), Ok(Reply::Review(review))) = (actions, &result) {
                self.preview_cli(&id, &actions, review)?;
            }
            return Ok(result);
        }
        // The native CLI waits up to 60s for one exchange. Expire pending
        // decisions first; a late click must never authorize a lost caller.
        let turn_deadline = self.deadline;
        self.deadline = turn_deadline.min(Instant::now() + Duration::from_secs(48));
        let review = self.cli_review(&id, &cmd, &session);
        self.deadline = turn_deadline;
        if let Some(reply) = review? {
            if let (Command::Daily { request, .. }, Reply::Review(review)) = (&cmd, &reply) {
                self.preview_cli(&id, &request.actions, review)?;
            }
            return Ok(Ok(reply));
        }
        let session = self.cli_session(&mode)?;
        let result = exchange(&session, cmd)
            .map_err(|e| relay(e, key, &mode, &mut self.cli.as_mut().unwrap().writes));
        let mut status = "failed";
        let mut detail = "未收到可核对的写入回执，请先读回检查。".to_owned();
        let mut name = "mcbtodo · 变更确认";
        match &result {
            Ok(Reply::Receipt(r)) => {
                self.cli.as_mut().unwrap().cursor = r.cursor.clone();
                status = "completed";
                name = if r.commit.is_some() {
                    "mcbtodo · 写入回执"
                } else {
                    "mcbtodo · 无变更"
                };
                detail = summary::receipt(r);
            }
            Ok(Reply::Plan(PlanResponse::Plan(plan))) => {
                // The matching plan is already acknowledged. A subsequent
                // read cannot downgrade it to a rejection or authorize writes.
                status = "completed";
                name = "mcbtodo · 计划回执";
                detail = summary::plan_receipt(plan);
                match self.desk.identity() {
                    Ok(next)
                        if self.expected_cursor().seq.checked_add(1) == Some(next.cursor.seq) =>
                    {
                        self.cli.as_mut().unwrap().cursor = next.cursor;
                    }
                    _ => {
                        self.cli.as_mut().unwrap().writes.enabled = false;
                        detail.push_str(" · 已保存，当前会话暂停写入，请刷新后核对。");
                    }
                }
            }
            Ok(Reply::Review(_)) => {
                detail = "仍需审阅，未提交".into();
            }
            Err(e) => {
                if self.cli.as_ref().is_some_and(Channel::write_unconfirmed) {
                    status = "unknown";
                }
                detail = e.to_string();
            }
            _ => {}
        }
        let Some(tool) = self.tools.iter_mut().find(|tool| tool.id == id) else {
            self.cli.as_mut().unwrap().writes.enabled = false;
            return Ok(result);
        };
        tool.status = status.into();
        tool.name = name.into();
        let (title, body) = tool.detail.split_once('\n').unwrap_or((&tool.detail, ""));
        tool.detail = format!("{title}\n{detail}\n{body}");
        self.publish();
        Ok(result)
    }

    pub(super) fn poll_cli(&mut self) -> Result<()> {
        let Some(cli) = self.cli.as_mut() else {
            return Ok(());
        };
        if !cli.dispatched {
            return Ok(());
        }
        let Some((mut socket, cmd)) = cli.transport.accept(cli.cursor.root, cli.cursor.epoch)?
        else {
            return Ok(());
        };
        cli.budget = cli.budget.checked_sub(1).context("单轮 CLI 请求过多")?;
        let id = workspace::request_id(&cmd);
        let response = match self.dispatch_cli(cmd) {
            Ok(response) => response,
            Err(e) => {
                let failure = preflight(&e, id);
                let _ = workspace::write_result(&mut socket, Err(failure));
                return Err(e);
            }
        };
        workspace::write_result(&mut socket, response)
            .context("CLI 回执未送达，请先核对当前工作区")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::Request;

    #[test]
    fn preview_rejections_retain_the_reason_and_uncertain_writes_stop_the_turn() {
        let id = Some(Id::new_v4());
        for reason in [
            FailureReason::StaleVersion,
            FailureReason::PlanBlocked,
            FailureReason::StalePlanProof,
        ] {
            let error = anyhow::Error::new(reason).context("private");
            let rejected = preflight(&error, id);
            assert_eq!(
                (rejected.code, rejected.reason, rejected.request_id),
                (reason.code(), Some(reason), id)
            );
        }
        let mut state = WriteState {
            enabled: true,
            unconfirmed: false,
        };
        let conflict = ExchangeError::Rejected(Failure::rejected(FailureCode::Conflict, id));
        assert_eq!(
            relay(conflict, id, &Mode::Daily, &mut state).code,
            FailureCode::Conflict
        );
        assert!(state.enabled && !state.unconfirmed);
        let lost =
            ExchangeError::Unknown(mcbtodo_protocol::ProtocolError::Workspace("private".into()));
        let unknown = relay(lost, id, &Mode::Daily, &mut state);
        assert!(!format!("{unknown:?}").contains("private"));
        assert!(!state.enabled && state.unconfirmed);
        assert_eq!(unknown.request_id, id);
        assert_eq!(
            serde_json::to_value(unknown).unwrap()["decision"],
            "unknown"
        );
    }

    #[test]
    fn write_unconfirmed_distinguishes_preview_not_sent_and_lost_plan_receipt() {
        use mcbtodo_protocol::ProtocolError;
        let mut state = WriteState {
            enabled: true,
            unconfirmed: false,
        };
        let id = Some(Id::new_v4());
        let private = || ProtocolError::Workspace("private-fixture".into());

        // Even a preview can have a request ID. Its failure is not a write.
        let read = relay(
            ExchangeError::Unknown(private()),
            id,
            &Mode::Read,
            &mut state,
        );
        assert_eq!(read.request_id, id);
        assert!(state.enabled && !state.unconfirmed);
        let preview = preflight(&anyhow::Error::new(ExchangeError::Unknown(private())), id);
        assert_eq!(
            serde_json::to_value(preview).unwrap()["decision"],
            "rejected"
        );
        let not_sent = relay(
            ExchangeError::NotSent(private()),
            id,
            &Mode::Daily,
            &mut state,
        );
        assert_eq!(
            serde_json::to_value(not_sent).unwrap()["decision"],
            "rejected"
        );
        assert!(state.enabled && !state.unconfirmed);

        // Plan mutations do not carry a daily request ID. Preserve the
        // owner's closed failure code even when the receipt is uncertain.
        let owner = Failure::unknown(FailureCode::Unavailable, None);
        let lost = ExchangeError::Unknown(ProtocolError::WorkspaceFailure(owner));
        let result = relay(lost, None, &Mode::Draft, &mut state);
        assert_eq!(result.request_id, None);
        assert_eq!(result.code, FailureCode::Unavailable);
        assert_eq!(serde_json::to_value(result).unwrap()["decision"], "unknown");
        assert!(!state.enabled && state.unconfirmed);
        let later = relay(
            ExchangeError::Unknown(private()),
            id,
            &Mode::Read,
            &mut state,
        );
        assert!(!format!("{later:?}").contains("private-fixture"));
        assert!(!state.enabled && state.unconfirmed);
    }

    #[test]
    fn cli_reads_and_focus_prompts_never_expose_execution_history() -> Result<()> {
        use mcbtodo_domain::workspace::{
            Assignment, Execution, Performer, WorkItem,
            service::{Row, View},
        };
        let root = Id::new_v4();
        let id = Id::new_v4();
        let item = WorkItem {
            id,
            home: root,
            rev: 2,
            title: "shared title".into(),
            status: Default::default(),
            block: None,
            due: None,
            inbox: false,
            extra_blocks: vec![],
            execution: Execution {
                assigned_by: Some(Id::new_v4()),
                assignment: Assignment {
                    executor: Some(Performer::Person("private label".into())),
                    ..Default::default()
                },
                runs: vec![],
            },
        };
        let cursor = Cursor {
            root,
            epoch: Id::new_v4(),
            seq: 1,
            digest: "current".into(),
        };
        let view = View {
            cursor: cursor.clone(),
            timezone: "UTC".into(),
            date: "2026-01-01".parse()?,
            rows: vec![Row {
                item: item.clone(),
                requires: vec![],
                dependents: vec![],
                blocked_by: vec![],
                outside_blockers: None,
                ready: true,
                today: false,
                overdue: false,
                yesterday: false,
                unscheduled: true,
            }],
        };
        let mut desk = Desk::from_view(
            Default::default(),
            Default::default(),
            chrono_tz::UTC,
            None,
            view.clone(),
        );
        desk.focus = Some(id);
        let prompt = String::from_utf8(desk.payload("hello", true)?)?;
        assert!(prompt.contains("shared title") && !prompt.contains("private label"));
        for reply in [
            Reply::View(view),
            Reply::Resolved {
                cursor: cursor.clone(),
                items: vec![item.clone()],
            },
        ] {
            assert!(serde_json::to_string(&reply)?.contains("private label"));
            let public = serde_json::to_string(&agent_reply(reply))?;
            assert!(
                public.contains("shared title")
                    && !public.contains("execution")
                    && !public.contains("private label")
            );
        }
        for preview in [true, false] {
            let cmd = Command::Daily {
                request: Request {
                    base: cursor.clone(),
                    request_id: Id::new_v4(),
                    actions: vec![Action::Assign {
                        id,
                        assignment: item.execution.assignment.clone(),
                    }],
                },
                timezone: "UTC".into(),
                preview,
                confirm: None,
            };
            assert!(classify(&cmd, "UTC", root).is_err());
        }
        Ok(())
    }

    #[test]
    fn session_limits_scope_timezone_and_command_family() {
        let root = Id::new_v4();
        let query = Command::Query {
            timezone: "Asia/Shanghai".into(),
            query: Query::Review,
            date: None,
            limit: None,
        };
        let wrap = |scope, op| Command::Scoped {
            scope,
            operation: Box::new(op),
        };
        assert_eq!(classify(&query, "Asia/Shanghai", root).unwrap(), Mode::Read);
        assert!(classify(&query, "UTC", root).is_err());
        assert!(scoped(wrap(Id::new_v4(), query.clone()), root).is_err());
        assert!(scoped(wrap(root, wrap(root, query.clone())), root).is_err());
        assert_eq!(scoped(wrap(root, query.clone()), root).unwrap(), query);
        for cmd in [
            Command::Show,
            Command::Status,
            Command::Resource { id: root },
            Command::Whoami,
        ] {
            assert!(classify(&cmd, "UTC", root).is_err());
        }
    }

    #[test]
    fn combined_inbox_schedule_is_not_part_of_agent_cli() {
        let scope = Id::new_v4();
        let id = Id::new_v4();
        let check = |actions, preview| {
            classify(
                &Command::Daily {
                    request: Request {
                        request_id: Id::new_v4(),
                        base: Cursor {
                            root: scope,
                            epoch: Id::new_v4(),
                            seq: 1,
                            digest: String::new(),
                        },
                        actions,
                    },
                    timezone: "UTC".into(),
                    preview,
                    confirm: None,
                },
                "UTC",
                scope,
            )
        };
        let file = Action::Inbox { id, present: false };
        let schedule = Action::Schedule {
            id,
            block: Some(mcbtodo_domain::workspace::TimeBlock {
                start: "2026-05-01T09:00:00Z".parse().unwrap(),
                end: "2026-05-01T10:00:00Z".parse().unwrap(),
            }),
        };
        for preview in [true, false] {
            assert!(check(vec![file.clone(), schedule.clone()], preview).is_err());
            assert!(check(vec![file.clone()], preview).is_ok());
            assert!(check(vec![schedule.clone()], preview).is_ok());
            assert!(
                check(
                    vec![
                        Action::Add {
                            id,
                            home: scope,
                            title: "事项".into(),
                            requires: vec![]
                        },
                        Action::Inbox { id, present: true }
                    ],
                    preview
                )
                .is_ok()
            );
        }
    }

    #[test]
    fn drafts_and_daily_writes_require_review_but_not_queries() {
        let scope = Id::new_v4();
        let request = Request {
            request_id: Id::new_v4(),
            base: Cursor {
                root: scope,
                epoch: Id::new_v4(),
                seq: 0,
                digest: String::new(),
            },
            actions: vec![Action::Add {
                id: Id::new_v4(),
                home: scope,
                title: "review".into(),
                requires: vec![],
            }],
        };
        let daily = |preview| Command::Daily {
            request: request.clone(),
            timezone: "UTC".into(),
            preview,
            confirm: None,
        };
        let mode = |cmd| classify(&cmd, "UTC", scope);
        assert_eq!(mode(daily(true)).unwrap(), Mode::Read);
        assert_eq!(mode(daily(false)).unwrap(), Mode::Daily);
        assert!(classify(&daily(false), "UTC", Id::new_v4()).is_err());
        assert!(mode(Command::Apply(request.clone())).is_err());
        assert!(mode(Command::Work(request)).is_err());
        let plan = |request| {
            mode(Command::Plan {
                timezone: "UTC".into(),
                request,
            })
        };
        assert_eq!(plan(PlanRequest::List).unwrap(), Mode::Read);
        assert_eq!(
            plan(PlanRequest::Draft {
                source: "CLI".into(),
                edits: vec![]
            })
            .unwrap(),
            Mode::Draft
        );
        assert!(
            plan(PlanRequest::Draft {
                source: "other".into(),
                edits: vec![]
            })
            .is_err()
        );
        assert_eq!(
            plan(PlanRequest::Apply {
                id: scope,
                proof: "example".into()
            })
            .unwrap(),
            Mode::Decide
        );
    }
}
