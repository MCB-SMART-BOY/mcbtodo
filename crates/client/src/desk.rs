//! Shared interactive workbench. Conversation history stays on this device.
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Edit, Id,
    planning::*,
    time::DateTimeSpan,
    workspace::{
        Action, Request, Scope,
        access::{Identity, Right, User},
        service::*,
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::workspace::{Access, request_as};
use std::path::PathBuf;
use std::sync::Arc;

mod access;
pub use access::{AgentAccess, AgentCapability};
mod grants;
pub use grants::{GrantEdit, ScopeAccess};
pub use mcbtodo_domain::workspace::access::Right as ScopeRight;
mod agent;
pub use agent::AgentApproval;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
pub use agent::ModelService;
mod batch;
mod conversations;
use conversations::Chats;
pub use conversations::{Conversation, Tool};
pub mod environment;
pub mod journal;
pub use batch::{place_block, shift_block};
pub use environment::Environment;
#[cfg(all(target_os = "linux", feature = "host"))]
mod startup;
#[cfg(all(target_os = "linux", feature = "host"))]
pub mod workspace;

#[cfg(feature = "host")]
pub use crate::host::{BACKUP_MANIFEST, is_workspace, location, requires_upgrade};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub user: bool,
    pub text: String,
    pub actor: Option<String>,
    /// Model ID confirmed by the native adapter for this reply. An old message
    /// or a program without model confirmation has no attributable model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub plan: Option<Id>,
    pub tools: Vec<Tool>,
}

const NOTE_RECEIPT: &str = "已记在本次会话，未发送给模型。用 /add 标题 新建工作，或输入 下一步。";

impl Message {
    /// Recognize only the local acknowledgement, never an agent echo or tool result.
    pub fn is_note_receipt(&self) -> bool {
        !self.user
            && self.actor.is_none()
            && self.plan.is_none()
            && self.tools.is_empty()
            && self.text == NOTE_RECEIPT
    }
}

mod completion;
#[cfg(all(test, target_os = "linux", feature = "host"))]
mod completion_tests;
mod history;
#[cfg(feature = "host")]
mod recovery;
use completion::Completion;
pub use history::HistoryEntry;
use history::{Direction, History};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Frontend {
    Shell,
    Desktop,
}

#[derive(Clone, Debug)]
pub struct Desk {
    sdk: Option<crate::Client>,
    completion: Completion,
    #[cfg(all(target_os = "linux", feature = "host"))]
    service: Option<Arc<startup::SessionService>>,
    pub scope: Id,
    pub scopes: Vec<Scope>,
    sessions: std::collections::BTreeMap<Id, LocalSession>,
    drafting: bool,
    history: History,
    reviewed: Option<(Id, String, PlanStatus)>,
    paths: Option<WorkspacePaths>,
    access: Access,
    user: Option<User>,
    rights: std::collections::BTreeSet<Right>,
    agent_rules: Option<access::Rules>,
    agent: Option<agent::Adapter>,
    socket: PathBuf,
    frontend: Frontend,
    root: PathBuf,
    date: Option<NaiveDate>,
    pub view: Arc<View>,
    pub zone: Tz,
    pub plans: Vec<PlanSummary>,
    pub plan: Option<DayPlan>,
    pub messages: Vec<Message>,
    chats: Chats,
    stream: Arc<std::sync::Mutex<Option<Message>>>,
    turn: agent::Control,
    pub confirm: bool,
    pub focus: Option<Id>,
}

#[derive(Clone, Debug, Default)]
struct LocalSession {
    completion: Completion,
    drafting: bool,
    history: History,
    agent: Option<agent::Adapter>,
    messages: Vec<Message>,
    chats: Chats,
    focus: Option<Id>,
    plan: Option<Id>,
    date: Option<NaiveDate>,
}

impl Desk {
    /// Open another window on this projection. Unlike a background worker
    /// clone, it must never answer, cancel or replay the original window's work.
    /// Each window polls from its own cursor after the first copy-on-write.
    pub fn independent_view(&self) -> Self {
        let mut window = Self {
            sdk: self.sdk.clone(),
            completion: Completion::default(),
            #[cfg(all(target_os = "linux", feature = "host"))]
            service: self.service.clone(),
            paths: self.paths.clone(),
            socket: self.socket.clone(),
            root: self.root.clone(),
            access: self.access.clone(),
            user: self.user.clone(),
            rights: self.rights.clone(),
            agent_rules: self.agent_rules,
            scope: self.scope,
            scopes: self.scopes.clone(),
            frontend: self.frontend,
            zone: self.zone,
            date: self.date,
            view: Arc::clone(&self.view),
            focus: self.focus,
            plans: self.plans.clone(),
            plan: None,
            sessions: Default::default(),
            history: History::default(),
            drafting: false,
            confirm: false,
            reviewed: None,
            agent: None,
            messages: vec![],
            chats: Chats::default(),
            stream: Default::default(),
            turn: Default::default(),
        };
        // Polling keeps the new, unsaved tab selected while listing archived
        // conversations. Opening a window must not write to the archive.
        window.refresh_chats();
        window
    }

    pub fn from_view(
        socket: PathBuf,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        view: View,
    ) -> Self {
        Self {
            sdk: None,
            completion: Completion::default(),
            #[cfg(all(target_os = "linux", feature = "host"))]
            service: None,
            scope: view.cursor.root,
            scopes: vec![],
            sessions: Default::default(),
            drafting: false,
            history: History::default(),
            reviewed: None,
            paths: None,
            access: Access::local("shell"),
            user: None,
            rights: Right::ALL.into(),
            agent_rules: Some(access::Rules::default()),
            agent: None,
            socket,
            frontend: Frontend::Shell,
            root,
            date,
            zone,
            focus: view.rows.first().map(|r| r.item.id),
            view: Arc::new(view),
            plans: Vec::new(),
            plan: None,
            messages: vec![],
            chats: Chats::default(),
            stream: Default::default(),
            turn: Default::default(),
            confirm: false,
        }
    }
    pub fn open(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
    ) -> Result<Self> {
        Self::open_in(paths, root, zone, date, None)
    }
    pub fn open_in(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        Self::open_projection(paths, root, zone, date, scope, Frontend::Shell)
    }
    fn open_projection(
        paths: &WorkspacePaths,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
        frontend: Frontend,
    ) -> Result<Self> {
        let socket = paths.socket_path();
        let access = Access::load("shell")?;
        let Reply::Capabilities(caps) =
            request_as(&socket, &root, None, &access, Command::Capabilities)?
        else {
            bail!(crate::ClientError::Incompatible)
        };
        let info = caps.identity.clone();
        let sdk = crate::Client::from_capabilities(
            crate::Endpoint::new(&socket, &root),
            access.clone(),
            match frontend {
                Frontend::Desktop => "sdk",
                Frontend::Shell => "shell",
            },
            *caps,
        )?;
        let scope = scope.unwrap_or(info.scope);
        let binding = sdk.bound_session(Some(crate::ScopeId(scope)))?;
        let operation = Box::new(Command::Board {
            calendar: frontend == Frontend::Desktop,
            timezone: zone.name().into(),
            date,
            since: None,
        });
        let Reply::Board(update) = request_as(
            &socket,
            &root,
            Some(&info.cursor),
            &access,
            Command::Scoped { scope, operation },
        )?
        else {
            bail!("expected board")
        };
        binding.cursor(update.view.cursor.clone(), Some(zone))?;
        let mut desk = Self::from_view(socket, root, zone, date, update.view);
        desk.sdk = Some(sdk);
        desk.paths = Some(paths.clone());
        desk.frontend = frontend;
        desk.access = access;
        desk.rights = info.rights;
        desk.user = Some(info.user);
        desk.scope = scope;
        if info.cursor != desk.view.cursor || info.scope != scope {
            desk.refresh_rights()?;
        }
        desk.refresh_agent_access();
        desk.scopes = update.scopes.unwrap_or_default();
        desk.plans = update.plans.unwrap_or_default();
        if let Some(p) = desk.plans.first() {
            desk.plan = Some(desk.ask(PlanRequest::Show { id: p.id })?);
        }
        desk.load_chats();
        desk.restore_completions();
        Ok(desk)
    }
    pub fn user_id(&self) -> Id {
        self.user.as_ref().map_or(Id::nil(), |user| user.id)
    }
    /// Distinguish independent credentials belonging to the same user.
    pub fn session_id(&self) -> Option<Id> {
        self.access.session_id()
    }
    pub fn user_name(&self) -> &str {
        self.user.as_ref().map_or("本地", |user| &user.name)
    }
    pub fn is_owner(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.owner)
    }
    pub fn has_right(&self, right: ScopeRight) -> bool {
        self.rights.contains(&right)
    }
    /// Presentation only. The resident checks every Work request again.
    pub fn can_write_work(&self) -> bool {
        self.rights.contains(&Right::Write)
    }
    pub fn can_draft(&self) -> bool {
        self.rights.contains(&Right::Draft)
    }
    pub fn can_decide(&self) -> bool {
        self.rights.contains(&Right::Decide)
    }
    pub fn drafting(&self) -> bool {
        self.drafting
    }
    fn refresh_rights(&mut self) -> Result<()> {
        // Grants and revocations advance the same cursor as ordinary edits.
        if self.user.as_ref().is_some_and(|u| !u.owner) {
            self.rights = self.identity()?.rights;
            if !self.can_decide() && self.confirm {
                self.cancel();
            }
        }
        Ok(())
    }
    fn sdk_session(&self) -> Result<crate::Session> {
        let session = self
            .sdk
            .as_ref()
            .context("未连接工作区")?
            .bound_session(Some(crate::ScopeId(self.scope)))?;
        ensure!(
            session.context.user.0 == self.user_id()
                && session.context.session.map(|s| s.0) == self.session_id()
                && session.context.root.0 == self.view.cursor.root
                && session.context.epoch.0 == self.view.cursor.epoch,
            crate::ClientError::ContextMismatch
        );
        Ok(session)
    }

    fn read_projection(&self, command: Command) -> Result<Reply> {
        use mcbtodo_protocol::workspace::ExchangeError;
        match self.sdk_session()?.exchange(command) {
            Ok(reply) => Ok(reply),
            // Reconnect must distinguish no listener from an installed
            // service that could not authenticate this particular caller.
            Err(ExchangeError::NotSent(mcbtodo_protocol::ProtocolError::Io(e)))
                if e.kind() == std::io::ErrorKind::NotConnected =>
            {
                Err(mcbtodo_protocol::ProtocolError::Io(e).into())
            }
            Err(e) => Err(crate::ClientError::exchange(e).into()),
        }
    }

    fn identity(&self) -> Result<Identity> {
        let Reply::Identity(info) = self.read_projection(Command::Whoami)? else {
            bail!(crate::ClientError::InvalidResponse)
        };
        ensure!(
            info.scope == self.scope
                && info.session == self.session_id()
                && info.user.id == self.user_id()
                && info.cursor.root == self.view.cursor.root
                && info.cursor.epoch == self.view.cursor.epoch,
            crate::ClientError::ContextMismatch
        );
        ensure!(
            info.rights.contains(&Right::Read),
            crate::ClientError::PermissionDenied
        );
        Ok(info)
    }
    pub fn scope_label(&self) -> String {
        format!(
            "{}{}",
            self.scope_path(self.scope),
            self.project_dates(self.scope)
        )
    }
    pub fn project_dates(&self, id: Id) -> String {
        let Some(project) = self
            .scopes
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.project)
        else {
            return String::new();
        };
        let mut dates = String::new();
        if let Some(span) = project.active {
            dates.push_str(&format!(" · {} 至 {}", span.start(), span.through()));
        }
        if let Some(due) = project.due {
            dates.push_str(&format!(" · {due} 截止"));
        }
        dates
    }
    pub fn scope_path(&self, id: Id) -> String {
        let mut at = Some(id);
        let mut names = Vec::new();
        while let Some(s) = self.scopes.iter().find(|s| Some(s.id) == at) {
            names.push(s.name.as_str());
            at = s.home;
            if names.len() > self.scopes.len() {
                break;
            }
        }
        names.reverse();
        names.join(" / ")
    }
    pub fn enter_scope(&mut self, id: Id) -> Result<()> {
        if id == self.scope {
            return Ok(());
        }
        let saved = self.sessions.get(&id);
        let first_visit = saved.is_none();
        let date = saved.map_or(self.date, |s| s.date);
        let Reply::Board(update) = self.in_scope(
            id,
            Command::Board {
                calendar: self.frontend == Frontend::Desktop,
                timezone: self.zone.name().into(),
                date,
                since: None,
            },
        )?
        else {
            bail!("expected board")
        };
        let plans = update.plans.unwrap_or_default();
        let plan_id = match saved {
            Some(s) => s.plan.filter(|id| plans.iter().any(|p| p.id == *id)),
            None => plans.first().map(|p| p.id),
        };
        let plan = if let Some(plan_id) = plan_id {
            let Reply::Plan(PlanResponse::Plan(p)) = self.in_scope(
                id,
                Command::Plan {
                    timezone: self.zone.name().into(),
                    request: PlanRequest::Show { id: plan_id },
                },
            )?
            else {
                bail!("expected plan")
            };
            Some(*p)
        } else {
            None
        };
        let focus = saved
            .and_then(|s| s.focus)
            .filter(|id| update.view.rows.iter().any(|r| r.item.id == *id))
            .or_else(|| update.view.rows.first().map(|r| r.item.id));
        self.cancel();
        let mut prior = self.sessions.remove(&id).unwrap_or_default();
        std::mem::swap(&mut self.messages, &mut prior.messages);
        std::mem::swap(&mut self.chats, &mut prior.chats);
        std::mem::swap(&mut self.agent, &mut prior.agent);
        std::mem::swap(&mut self.history, &mut prior.history);
        std::mem::swap(&mut self.completion, &mut prior.completion);
        std::mem::swap(&mut self.drafting, &mut prior.drafting);
        prior.focus = self.focus;
        prior.plan = self.plan.as_ref().map(|p| p.id);
        prior.date = self.date;
        self.sessions.insert(self.scope, prior);
        self.view = Arc::new(update.view);
        self.focus = focus;
        self.plan = plan;
        self.plans = plans;
        self.scope = id;
        self.refresh_agent_access();
        if first_visit {
            self.load_chats();
            self.restore_completions();
        }
        self.date = date;
        if let Some(scopes) = update.scopes {
            self.scopes = scopes
        }
        Ok(())
    }
    pub fn groups(&self) -> [Vec<&Row>; 3] {
        self.group_indices()
            .map(|g| g.into_iter().map(|i| &self.view.rows[i]).collect())
    }
    pub fn group_indices(&self) -> [Vec<usize>; 3] {
        self.view.group_indices(self.zone)
    }
    fn call(&self, cmd: Command) -> Result<Reply> {
        self.in_scope(self.scope, cmd)
    }
    fn in_scope(&self, scope: Id, cmd: Command) -> Result<Reply> {
        self.call_as(scope, cmd, &self.access)
    }
    fn call_as(&self, scope: Id, cmd: Command, access: &Access) -> Result<Reply> {
        let cmd = Command::Scoped {
            scope,
            operation: Box::new(cmd),
        };
        Ok(request_as(
            &self.socket,
            &self.root,
            Some(&self.view.cursor),
            access,
            cmd,
        )?)
    }
    fn ask(&self, request: PlanRequest) -> Result<DayPlan> {
        self.ask_as(request, &self.access)
    }
    fn ask_as(&self, request: PlanRequest, access: &Access) -> Result<DayPlan> {
        let Reply::Plan(PlanResponse::Plan(p)) = self.call_as(
            self.scope,
            Command::Plan {
                timezone: self.zone.name().into(),
                request,
            },
            access,
        )?
        else {
            bail!("expected plan")
        };
        Ok(*p)
    }
    fn cancel(&mut self) {
        self.confirm = false;
        self.reviewed = None;
        self.history.cancel();
    }
    pub fn pinned_date(&self) -> Option<NaiveDate> {
        self.date
    }
    pub fn set_day(&mut self, date: Option<NaiveDate>) -> Result<()> {
        let old = std::mem::replace(&mut self.date, date);
        if let Err(e) = self.refresh() {
            self.date = old;
            return Err(e);
        }
        self.cancel();
        Ok(())
    }
    pub fn select_plan(&mut self, id: Id) -> Result<()> {
        let plan = self.ask(PlanRequest::Show { id })?;
        self.cancel();
        self.plan = Some(plan);
        self.drafting = false;
        Ok(())
    }
    pub fn refresh(&mut self) -> Result<bool> {
        let Reply::Board(update) = self.read_projection(Command::Board {
            calendar: self.frontend == Frontend::Desktop,
            timezone: self.zone.name().into(),
            date: self.date,
            since: Some((self.view.cursor.clone(), self.view.date)),
        })?
        else {
            bail!("expected board")
        };
        if update.view.cursor != self.view.cursor {
            self.refresh_rights()?;
        }
        let board = self.apply_board(*update)?;
        Ok(self.finish_completion_refresh() || board)
    }
    /// Poll between commands. Never replace a partially assembled response.
    pub fn poll_workspace(&mut self) -> Result<bool> {
        let reconciled = self.reconcile_completion()?;
        let board = self.refresh()?;
        let permissions = self.refresh_agent_access();
        Ok(self.refresh_chats() || board || permissions || reconciled)
    }

    fn apply_board(&mut self, update: BoardUpdate) -> Result<bool> {
        let BoardUpdate {
            view,
            reset,
            removed,
            scopes,
            plans,
        } = update;
        ensure!(
            (self.view.cursor.root, self.view.cursor.epoch)
                == (view.cursor.root, view.cursor.epoch),
            "工作区已切换，请重新打开"
        );
        if !reset && view.cursor == self.view.cursor {
            return Ok(false);
        }
        // Do not advance the board cursor if its open plan could not be refreshed.
        let incoming = plans
            .as_ref()
            .and_then(|ps| ps.first())
            .filter(|p| !self.plans.iter().any(|old| old.id == p.id));
        // A reset is an authoritative directory. A formerly visible plan can
        // disappear after reassignment. Do not silently select its successor.
        let selected = match self.plan.as_ref() {
            Some(current) if reset => plans
                .as_ref()
                .and_then(|ps| ps.iter().find(|p| p.id == current.id).map(|p| p.id)),
            Some(current) => Some(current.id),
            None if self.drafting => None,
            None => incoming.map(|p| p.id),
        };
        let fresh = selected
            .map(|id| self.ask(PlanRequest::Show { id }))
            .transpose()?;
        if self.view.date != view.date {
            self.cancel();
        } else if self
            .plan
            .as_ref()
            .is_some_and(|old| fresh.as_ref().is_none_or(|p| p.proof != old.proof))
        {
            self.cancel();
            self.say("计划或相关工作已变化，请重新查看差异。");
        }
        if let Some(p) = incoming
            && self.plan.as_ref().is_none_or(|old| old.id != p.id)
        {
            let source = match p.source.as_str() {
                "agent:codex" => "Codex",
                "agent:opencode" => "OpenCode",
                s => s.strip_prefix("agent:").unwrap_or(s),
            };
            self.say(format!("收到来自 {source} 的新计划。"));
            self.messages.last_mut().expect("posted").plan = Some(p.id);
        }
        self.plan = fresh;
        if let Some(scopes) = scopes {
            self.scopes = scopes;
        }
        if let Some(mut changed) = plans {
            if !reset {
                let ids = changed
                    .iter()
                    .map(|p| p.id)
                    .collect::<std::collections::HashSet<_>>();
                changed.extend(self.plans.drain(..).filter(|p| !ids.contains(&p.id)));
            }
            self.plans = changed;
        }
        if reset {
            self.view = Arc::new(view)
        } else {
            let current = Arc::make_mut(&mut self.view);
            current.cursor = view.cursor;
            if !removed.is_empty() || !view.rows.is_empty() {
                let changed: std::collections::HashSet<_> = removed
                    .into_iter()
                    .chain(view.rows.iter().map(|r| r.item.id))
                    .collect();
                current.rows.retain(|r| !changed.contains(&r.item.id));
                current.rows.extend(view.rows);
                current.rows.sort_by(Row::board_order);
            }
        }
        if !self.view.rows.iter().any(|r| Some(r.item.id) == self.focus) {
            self.focus = self.view.rows.first().map(|r| r.item.id)
        }
        Ok(true)
    }
    fn message(&mut self, user: bool, text: String) {
        if self.messages.len() >= 100 {
            self.messages.remove(0);
        }
        self.messages.push(Message {
            plan: None,
            user,
            text,
            tools: Vec::new(),
            actor: None,
            model: None,
        });
    }
    fn say(&mut self, text: impl Into<String>) {
        self.message(false, text.into())
    }
    fn query(&self, query: Query, limit: Option<usize>) -> Result<View> {
        let Reply::View(view) = self.call(Command::Query {
            query,
            timezone: self.zone.name().into(),
            date: Some(self.view.date),
            limit,
        })?
        else {
            bail!("expected workspace view")
        };
        Ok(view)
    }
    fn day_summary(&mut self, query: Query) -> Result<()> {
        let today = matches!(query, Query::Today);
        let count = if today { 25 } else { 5 };
        let view = self.query(query, Some(count + 1))?;
        if view.cursor != self.view.cursor {
            self.refresh()?;
            ensure!(
                view.cursor == self.view.cursor && view.date == self.view.date,
                "工作台已变化，请重新查询"
            );
        }
        let mut answer = if today {
            format!("{} · {} · 安排和截止", view.date, self.zone)
        } else if !self.can_write_work() {
            "可执行工作 · 当前缺少 write 权限，不能直接完成".to_owned()
        } else {
            "可执行工作".to_owned()
        };
        if view.rows.is_empty() {
            answer.push_str(" · 暂无");
        }
        let timeline = today
            .then(|| view.group_indices(self.zone))
            .map(|[_, _, lane]| lane);
        for (index, row) in view.rows.iter().take(count).enumerate() {
            answer.push('\n');
            answer.push_str(&row.item.title);
            if let Some(due) = row.item.due
                && (!today || due == view.date)
            {
                answer.push_str(&format!(" · {due} 截止"));
            }
            if let Some(block) = row.item.block
                && timeline.as_ref().is_some_and(|lane| lane.contains(&index))
            {
                let start = block.start.with_timezone(&self.zone);
                let end = block.end.with_timezone(&self.zone);
                let fmt = if start.date_naive() == end.date_naive() {
                    "%R"
                } else {
                    "%m-%d %R"
                };
                answer.push_str(&format!(" · {}–{}", start.format(fmt), end.format(fmt)));
            }
            if !row.ready {
                answer.push_str(" · 受阻");
            }
        }
        if view.rows.len() > count {
            answer.push_str(&format!("\n仅显示前 {count} 项，请在工作台查看其余工作。"));
        }
        self.say(answer);
        Ok(())
    }
    fn current(&self) -> Result<&DayPlan> {
        self.plan.as_ref().context("请先用 /plan 选择计划")
    }
    fn chosen(&self) -> Result<&Row> {
        self.view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == self.focus)
            .context("请先选择一项工作")
    }
    pub fn focus_title(&self) -> Option<&str> {
        self.chosen().ok().map(|r| r.item.title.as_str())
    }
    fn change(&mut self, request: PlanRequest) -> Result<()> {
        self.change_as(request, self.access.clone(), None)
    }
    fn change_as(
        &mut self,
        request: PlanRequest,
        access: Access,
        replay: Option<Direction>,
    ) -> Result<()> {
        let proposal = matches!(request, PlanRequest::Draft { .. });
        let result = self.ask_as(request, &access).map_err(|err| {
            if let Some((_, zone)) = err.to_string().split_once("revise this plan in ") {
                anyhow::anyhow!("请在草稿原时区 {zone} 调整时间或选择。")
            } else {
                err
            }
        })?;
        if result.status != PlanStatus::Draft {
            self.drafting = false;
            self.record_decision(&result);
        }
        let feedback = match result.status {
            PlanStatus::Draft => format!(
                "已保存草稿，选中 {} / {} 项。/review 查看差异。",
                result.summary().selected,
                result.rows.len()
            ),
            PlanStatus::Applied => "已整批提交。再次 /review 可预览撤回。".into(),
            PlanStatus::Undone => "已整批撤回，保留操作记录。".into(),
        };
        let proposal =
            (result.source.starts_with("agent:") && proposal && result.status == PlanStatus::Draft)
                .then(|| {
                    let mut lines = vec!["共享草稿 · 尚未提交".to_owned()];
                    for row in result.rows.iter().filter(|row| row.selected) {
                        let field = match row.edit {
                            Edit::Due { .. } => "截止日",
                            Edit::Schedule { .. } | Edit::Unschedule { .. } => "时间块",
                            Edit::Rename { .. } => "标题",
                            _ => "变更",
                        };
                        lines.push(format!(
                            "{} · {field}  {} → {}",
                            row.title, row.before, row.after
                        ));
                    }
                    (result.id, lines.join("\n"))
                });
        self.plan = Some(result);
        if let Some(d) = replay {
            self.bind_replay(d)?;
        }
        self.refresh()
            .context("已保存，但刷新失败。请重新查看工作台")?;
        if let Some((id, diff)) = proposal {
            let source = self.agent_name().to_owned();
            self.say(format!("{source} · {diff}"));
            self.messages.last_mut().expect("posted").plan = Some(id);
            return Ok(());
        }
        self.say(feedback);
        Ok(())
    }
    fn write(&mut self, action: Action) -> Result<()> {
        self.perform(action, None)
    }
    fn perform(&mut self, action: Action, direction: Option<Direction>) -> Result<()> {
        if matches!(action, Action::Done { .. } | Action::Reopen { .. }) {
            return self.submit_completion(action, direction);
        }
        let feedback = match &action {
            Action::Edit { .. } => "已更新标题。",
            Action::Due { due: Some(_), .. } => "已设置截止日期。",
            Action::Due { due: None, .. } => "已取消截止日期。",
            Action::Schedule { block: Some(_), .. } => "已更新安排。",
            Action::Schedule { block: None, .. } => "已取消排期。",
            Action::Undo { .. } => "已撤回。",
            _ => "已完成。",
        };
        let req = Request {
            base: self.view.cursor.clone(),
            request_id: Id::new_v4(),
            actions: vec![action.clone()],
        };
        let r = match self.call(Command::Daily {
            request: req,
            timezone: self.zone.name().into(),
            preview: false,
            confirm: None,
        })? {
            Reply::Receipt(r) => r,
            Reply::Review(review) => {
                if self.user.as_ref().is_some_and(|u| !u.owner) {
                    let identity = self.identity()?;
                    ensure!(
                        identity.rights.contains(&Right::Draft),
                        "时段已被占用，未提交。请调整时间或由有 draft 权限的 User 创建计划。"
                    );
                }
                let edit = review.schedule.context("请通过计划复核多项变更")?;
                if let Some(direction) = direction {
                    return self.review_replay("时间冲突", vec![edit], direction);
                }
                self.change(PlanRequest::Draft {
                    source: "时间冲突".into(),
                    edits: vec![edit],
                })?;
                self.drafting = false;
                return self.send_ephemeral("/review");
            }
            _ => bail!("expected receipt or review"),
        };
        if let Some(commit) = r.commit {
            self.record_direct(action, commit, &r, direction);
        }
        self.focus = r
            .created
            .first()
            .or(r.reopened.first())
            .or(r.unlocked.first())
            .copied()
            .or(self.focus);
        self.refresh()
            .context("变更已提交，刷新失败。请重新查看工作台")?;
        self.say(if r.commit.is_none() {
            "未发生变化。".into()
        } else if let Some(direction) = direction {
            direction.message().into()
        } else if !r.created.is_empty() {
            "已添加工作。".into()
        } else {
            self.completion_feedback(r.unlocked.into_iter(), feedback)
        });
        Ok(())
    }

    fn completion_feedback(&self, ids: impl Iterator<Item = Id>, feedback: &str) -> String {
        let ids = ids.collect::<std::collections::HashSet<_>>();
        let visible = self.view.rows.iter().filter(|w| ids.contains(&w.item.id));
        let count = visible.clone().count();
        let unlocked = visible
            .take(4)
            .map(|w| w.item.title.as_str())
            .collect::<Vec<_>>()
            .join("、");
        if unlocked.is_empty() {
            feedback.into()
        } else {
            format!("已完成，解锁 {count} 项工作 · {unlocked}")
        }
    }

    /// Terminals that read one line at a time have no separate UI version.
    /// Reconcile once and never retarget a command typed against an older view.
    pub fn send_line(&mut self, line: &str) -> Result<()> {
        let (cmd, arg) = split(line.trim());
        let targeted = matches!(
            cmd,
            "/done"
                | "/why"
                | "为什么"
                | "/edit"
                | "/time"
                | "/due"
                | "/clear"
                | "/unschedule"
                | "/quick"
        ) || Self::shares_focus(line);
        let plan_edit = matches!(cmd, "/review" | "/confirm" | "/toggle" | "/set")
            || (self.drafting
                && matches!(cmd, "/edit" | "/time" | "/due" | "/clear" | "/unschedule"));
        let target = |desk: &Self| {
            desk.chosen()
                .ok()
                .map(|r| (desk.view.date, r.item.id, r.item.rev, r.ready))
        };
        let prior = targeted.then(|| target(self));
        let selected = |desk: &Self| desk.plan.as_ref().map(|p| (p.id, p.proof.clone()));
        let plan = plan_edit.then(|| selected(self));
        let index = if arg.is_empty() {
            Some(0)
        } else {
            number(arg).ok()
        };
        let position = |desk: &Self| match cmd {
            "/plan" => index.and_then(|i| desk.plans.get(i)).map(|p| p.id),
            "/scope" if !arg.is_empty() => index.and_then(|i| desk.scopes.get(i)).map(|s| s.id),
            _ => None,
        };
        let item = position(self);
        if self.poll_workspace()?
            && (prior.is_some_and(|seen| seen != target(self))
                || plan.is_some_and(|p| p != selected(self))
                || item != position(self))
        {
            self.cancel();
            bail!("工作或计划已变化，请用 /focus 或 /plan 核对后重试");
        }
        self.send(line)?;
        if matches!(cmd, "/chat-title" | "/chat-new" | "/switch") {
            let chat = &self.conversations()[0];
            self.say(format!(
                "当前对话 {} · {} 条 · 输入 {}",
                chat.title,
                chat.count,
                self.agent_name()
            ));
        }
        if cmd == "/scope" && !arg.is_empty() {
            self.say(format!(
                "当前范围 {} · 输入 {}",
                self.scope_label(),
                self.agent_name()
            ));
        }
        if cmd == "/review" || self.confirm {
            let plan = self.current()?;
            let mut diff = String::new();
            for edge in crate::creation_graph(plan) {
                diff.push_str(&format!("本批前置 {edge}\n"));
            }
            for (i, row) in plan.rows.iter().enumerate().filter(|(_, row)| row.selected) {
                let (from, to) = if plan.status == PlanStatus::Applied {
                    (&row.after, &row.before)
                } else {
                    (&row.before, &row.after)
                };
                diff.push_str(&format!(
                    "{} · {} ({}) · {} → {}\n",
                    i + 1,
                    row.title,
                    row.id,
                    from,
                    to
                ));
            }
            for conflict in &plan.conflicts {
                diff.push_str(conflict);
                diff.push('\n');
            }
            if let Some(summary) = self.messages.last_mut() {
                summary.text.insert_str(0, &diff);
            }
        }
        Ok(())
    }

    /// Chat is a local transcript. Only explicit commands can persist a change.
    pub fn send_ephemeral(&mut self, input: &str) -> Result<()> {
        let input = input.trim();
        ensure!(
            !input.is_empty() && input.len() <= 4096,
            "请输入 1 至 4096 字节的内容"
        );
        let (cmd, arg) = split(input);
        let quick = cmd == "/quick";
        let (cmd, arg) = if quick {
            let (op, arg) = split(arg);
            let cmd = match op {
                "edit" => "/edit",
                "due" => "/due",
                "time" => "/time",
                "clear" => "/clear",
                "unschedule" => "/unschedule",
                _ => bail!("请选择 edit、due、time、clear 或 unschedule"),
            };
            (cmd, arg)
        } else {
            (cmd, arg)
        };
        if cmd == "/scope" && !arg.is_empty() {
            let id = if let Ok(id) = arg.parse::<Id>() {
                id
            } else if let Ok(n) = number(arg) {
                self.scopes.get(n).context("范围序号无效")?.id
            } else {
                let mut found = self.scopes.iter().filter(|s| s.name == arg);
                let id = found.next().context("未找到范围")?.id;
                ensure!(found.next().is_none(), "有同名范围，请使用编号或 UUID");
                id
            };
            return self.enter_scope(id);
        }
        let shown = if quick {
            format!("{cmd} {arg}").trim_end().to_owned()
        } else {
            input.to_owned()
        };
        self.message(true, shown);
        let reviewed = self.reviewed.take();
        self.confirm = false;
        // These answers otherwise use only local data. A named session may
        // have lost access since the previous background refresh.
        let mut can_decide = true;
        if self.user.as_ref().is_some_and(|u| !u.owner)
            && matches!(
                cmd,
                "/scopes" | "/scope" | "/focus" | "/review" | "/confirm"
            )
        {
            can_decide = self.identity()?.rights.contains(&Right::Decide);
        }
        match cmd {
            "/notes" => {
                let Reply::ScopeNotes(notes) = self.call(Command::ScopeNotes)? else {
                    bail!("expected scope notes");
                };
                let mut message = format!("{} · 范围说明 {} 份", notes.name, notes.notes.len());
                for note in notes.notes {
                    message.push_str(&format!("\n\n修订 {}\n", note.revision));
                    if let Some(text) = note.text {
                        message.extend(text.chars().filter(|c| !c.is_control() || *c == '\n'));
                    } else {
                        message
                            .push_str(&format!("已省略正文（{} 字节，超出本次预算）", note.bytes));
                    }
                }
                if notes.omitted > 0 {
                    message.push_str(&format!("\n另有 {} 份未列出", notes.omitted));
                }
                self.say(message);
            }
            "/whoami" => {
                let identity = self.identity()?;
                self.rights.clone_from(&identity.rights);
                let session = identity
                    .session
                    .map_or_else(|| "本机".into(), |id| id.to_string());
                let rights = identity
                    .rights
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                self.say(format!(
                    "{} ({}) · 会话 {} · 范围 {} ({}) · 权限 {} · 输入 {}",
                    identity.user.name,
                    identity.user.id,
                    session,
                    self.scope_label(),
                    self.scope,
                    rights,
                    self.agent_name()
                ));
            }
            "/agent" => self.select_chat_agent(arg)?,
            "/agent-access" => self.agent_access_command(arg)?,
            "/ask" => self.ask_agent(arg)?,
            "/focus" => {
                if !arg.is_empty() {
                    let id = arg.parse::<Id>().ok();
                    let mut found = self
                        .view
                        .rows
                        .iter()
                        .filter(|r| id.map_or(r.item.title == arg, |id| r.item.id == id));
                    let row = found.next().context("当前工作台未找到这项工作")?;
                    ensure!(found.next().is_none(), "有同名工作，请用 UUID 选择");
                    self.focus = Some(row.item.id);
                }
                let row = self.chosen()?;
                self.say(format!("当前工作 {} · {}", row.item.title, row.item.id));
            }
            "/scopes" | "/scope" => self.say(
                self.scopes
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        format!(
                            "{} · {}{}  {}",
                            i + 1,
                            self.scope_path(s.id),
                            self.project_dates(s.id),
                            s.id
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "/help" => self.say(HELP),
            "/day" => {
                let date = match arg {
                    "" | "today" => None,
                    _ => Some(arg.parse()?),
                };
                self.set_day(date)?;
                self.say(format!("工作台日期 {} · {}", self.view.date, self.zone));
            }
            "/today" | "今天" | "今天做什么" | "今天做什么？" => {
                self.day_summary(Query::Today)?
            }
            "/next" | "下一步" => self.day_summary(Query::Next)?,
            "/why" | "为什么" => {
                let id = self.chosen()?.item.id;
                let v = self.query(
                    Query::Why {
                        targets: vec![id.to_string()],
                    },
                    None,
                )?;
                let row = v.rows.first().context("工作已变化")?;
                if row.ready {
                    self.say(format!("{} 已可执行。", row.item.title))
                } else if row.blocked_by.is_empty() {
                    self.say(match row.outside_blockers {
                        Some(n) => format!("等待范围外的 {n} 项前置工作。"),
                        None => "当前状态不可执行，请查看工作详情。".into(),
                    })
                } else {
                    let Reply::Resolved { items, .. } = self.call(Command::Resolve {
                        targets: row.blocked_by.iter().take(8).map(Id::to_string).collect(),
                    })?
                    else {
                        bail!("expected prerequisites")
                    };
                    let outside = row
                        .outside_blockers
                        .map(|n| format!("，另有 {n} 项在范围外"))
                        .unwrap_or_default();
                    self.say(format!(
                        "范围内等待 {} 项{outside} · {}",
                        row.blocked_by.len(),
                        items
                            .iter()
                            .map(|w| w.title.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    ));
                }
            }
            "/add" => self.write(Action::Add {
                id: Id::new_v4(),
                home: self.scope,
                title: arg.into(),
                requires: vec![],
            })?,
            "/done" => {
                ensure!(arg.is_empty(), "请直接用 /done 完成当前工作");
                self.complete(self.chosen()?.item.id, &self.view.cursor.clone())?
            }
            "/undo" | "/redo" => {
                ensure!(arg.is_empty(), "请使用 /undo 或 /redo，不需要参数");
                return self.replay(if cmd == "/redo" {
                    Direction::Redo
                } else {
                    Direction::Undo
                });
            }
            "/cancel" => {
                self.history.cancel();
                self.drafting = false;
                self.say("已取消确认，未提交。")
            }
            "/new" => {
                self.drafting = true;
                self.plan = None;
                self.say("下一条编辑将新建草稿，已有计划保留在 /plan。")
            }
            "/plan" => {
                if let Ok(id) = arg.parse::<Id>() {
                    self.select_plan(id)?;
                    self.say("已打开指定计划。");
                    return Ok(());
                }
                let index = if arg.is_empty() { 0 } else { number(arg)? };
                let id = self.plans.get(index).context("没有这份计划")?.id;
                self.select_plan(id)?;
                let list = self
                    .plans
                    .iter()
                    .enumerate()
                    .skip(index)
                    .take(5)
                    .map(|(i, p)| format!("{} · {} ({}/{})", i + 1, p.source, p.selected, p.total))
                    .collect::<Vec<_>>();
                self.say(format!(
                    "查看第 {} 份，共 {} 份。{}",
                    index + 1,
                    self.plans.len(),
                    list.join("  ")
                ));
            }
            "/review" => {
                let p = self.current()?;
                ensure!(p.status != PlanStatus::Undone, "这份计划已撤回");
                ensure!(p.issues.is_empty(), "{}", p.issues.join(" · "));
                if !can_decide {
                    self.say(format!("只读预览 · 已选 {} 项，{} 处时间冲突。当前缺少 decide 权限，请由有权的 User 复核。",p.summary().selected,p.conflicts.len()));
                    return Ok(());
                }
                let verb = if p.status == PlanStatus::Draft {
                    "提交"
                } else {
                    "撤回"
                };
                let text = format!(
                    "将{verb} {} 项，{} 处时间冲突。请核对差异后 /confirm 或 /cancel。",
                    p.summary().selected,
                    p.conflicts.len()
                );
                self.reviewed = Some((p.id, p.proof.clone(), p.status));
                self.confirm = true;
                self.say(text);
            }
            "/confirm" => {
                ensure!(arg.is_empty(), "请只输入 /confirm");
                ensure!(can_decide, "当前缺少 decide 权限，请由有权的 User 复核。");
                let (id, proof, status) = reviewed.context("请先 /review 核对新差异")?;
                self.change(if status == PlanStatus::Draft {
                    PlanRequest::Apply { id, proof }
                } else {
                    PlanRequest::Undo { id, proof }
                })?;
            }
            "/set" | "/toggle" => {
                let (n, value) = split(arg);
                let p = self.current()?;
                ensure!(p.status == PlanStatus::Draft, "仅草稿可调整");
                let mut rows = p.choices();
                let row = rows.get_mut(number(n)?).context("行号超出计划范围")?;
                if cmd == "/toggle" {
                    row.selected = !row.selected
                } else {
                    match &mut row.edit {
                        Edit::Schedule { start, end, .. } => {
                            (*start, *end) = on_date(value, self.view.date)?;
                        }
                        Edit::Due { date, .. } => {
                            *date = if value == "-" {
                                None
                            } else {
                                Some(value.parse()?)
                            }
                        }
                        Edit::Create { title, .. } | Edit::Rename { title, .. } => {
                            *title = value.into()
                        }
                        _ => bail!("仅可调整标题、日期或时段"),
                    }
                }
                self.change(PlanRequest::Revise {
                    id: p.id,
                    proof: p.proof.clone(),
                    rows,
                })?
            }
            "/time" | "/due" | "/clear" | "/edit" | "/unschedule" => {
                let edit = match cmd {
                    "/time" => {
                        let (start, end) = on_date(arg, self.view.date)?;
                        FocusEdit::Schedule { start, end }
                    }
                    "/edit" => FocusEdit::Edit { title: arg.into() },
                    "/clear" | "/unschedule" => {
                        ensure!(arg.is_empty(), "请直接输入 {cmd}");
                        if cmd == "/clear" {
                            FocusEdit::Clear {}
                        } else {
                            FocusEdit::Unschedule {}
                        }
                    }
                    _ => FocusEdit::Due { date: arg.parse()? },
                }
                .bind(self)?;
                if quick || (!self.drafting && self.can_write_work()) {
                    let id = self.chosen()?.item.id;
                    let action = match edit {
                        Edit::Rename { title, .. } => Action::Edit { id, title },
                        Edit::Due { date, .. } => Action::Due { id, due: date },
                        Edit::Unschedule { .. } => Action::Schedule { id, block: None },
                        Edit::Schedule { start, end, .. } => {
                            let span = mcbtodo_domain::edit::parse_block(&start, &end, self.zone)
                                .map_err(anyhow::Error::msg)?;
                            Action::Schedule {
                                id,
                                block: Some(mcbtodo_domain::workspace::TimeBlock {
                                    start: span.start_utc(),
                                    end: span.end_utc(),
                                }),
                            }
                        }
                        _ => unreachable!("only focused edits can be submitted directly"),
                    };
                    self.write(action)?
                } else if let Some(p) = self
                    .plan
                    .as_ref()
                    .filter(|p| self.drafting && p.status == PlanStatus::Draft)
                {
                    let mut rows = p.choices();
                    rows.push(PlanChoice {
                        selected: true,
                        edit,
                    });
                    self.change(PlanRequest::Revise {
                        id: p.id,
                        proof: p.proof.clone(),
                        rows,
                    })?
                } else {
                    self.change(PlanRequest::Draft {
                        source: "工作台".into(),
                        edits: vec![edit],
                    })?
                }
            }
            _ if cmd.starts_with('/') => bail!("未知指令，请输入 /help"),
            _ => self.say(NOTE_RECEIPT),
        }
        Ok(())
    }
}

/// Only the host can bind a suggestion to an object and its observed revision.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum FocusEdit {
    Edit { title: String },
    Due { date: NaiveDate },
    Clear {},
    Unschedule {},
    Schedule { start: String, end: String },
}

impl FocusEdit {
    fn bind(self, desk: &Desk) -> Result<Edit> {
        self.bind_to(&desk.chosen()?.item, desk)
    }
    fn bind_to(self, work: &mcbtodo_domain::workspace::WorkItem, desk: &Desk) -> Result<Edit> {
        let target = work.id.to_string();
        let revision = Some(desk.view.cursor.digest.clone());
        Ok(match self {
            Self::Edit { title } => Edit::Rename {
                target,
                revision,
                title,
            },
            Self::Due { date } => Edit::Due {
                target,
                revision,
                date: Some(date),
            },
            Self::Clear {} => Edit::Due {
                target,
                revision,
                date: None,
            },
            Self::Unschedule {} => {
                let b = work.block.context("当前工作尚未排期")?;
                Edit::Unschedule {
                    target,
                    revision,
                    remove: DateTimeSpan::from_utc(b.start, b.end, desk.zone)?,
                }
            }
            Self::Schedule { start, end } => Edit::Schedule {
                target,
                revision,
                start,
                end,
                replace: work
                    .block
                    .map(|b| DateTimeSpan::from_utc(b.start, b.end, desk.zone))
                    .transpose()?,
                preview: false,
            },
        })
    }
}

const HELP: &str = concat!(
    "/undo 撤回、/redo 重做。单项 /add 标题、/done、/edit 标题、/due 日期、/clear、/time 09:00 10:00、/unschedule。计划与时间冲突需先复核。",
    "/new 新草稿 · /plan 序号 · /toggle 行 · /set 行 新值 · /review · /confirm · /cancel。",
    "查询 /today 所选日安排和截止 · /next 可执行工作 · /why 前置。\n",
    "/sessions 列出对话 · /switch 序号 · /chat-new [标题] · /chat-title 标题。\n",
    "/day 日期或 today 切换日期。/scopes 查看范围，/scope 编号 切换会话，/notes 阅读说明。\n",
    "/whoami 查看主体与权限 · /focus [标题或 UUID] 查看或选择工作。\n",
    "/recover 查看上次未完成的提问，不自动重发。\n",
    "/agent [名称|local] 选择输入。/ask 问题 仅发送问题。\n",
    "/agent-access [send|focus|draft|tools on|off] 查看或限制本机当前范围的 Agent 能力。\n",
    "/ask --focus 问题 附上当前工作和日期，可生成共享草稿。终端普通文字留在本地，图形会话普通文字发给已选程序。"
);

fn number(value: &str) -> Result<usize> {
    value
        .parse::<usize>()?
        .checked_sub(1)
        .context("序号从 1 开始")
}
fn split(s: &str) -> (&str, &str) {
    s.split_once(char::is_whitespace)
        .map_or((s, ""), |(a, b)| (a, b.trim()))
}
fn times(s: &str) -> Result<(String, String)> {
    let (start, end) = split(s);
    ensure!(!end.is_empty(), "请输入 YYYY-MM-DDTHH:MM HH:MM");
    Ok((start.into(), end.into()))
}
fn on_date(s: &str, day: NaiveDate) -> Result<(String, String)> {
    let (mut start, end) = times(s)?;
    if !start.contains('T') {
        start = format!("{day}T{start}");
    }
    Ok((start, end))
}

#[test]
fn identical_text_from_a_user_or_agent_is_not_a_local_receipt() {
    let mut reply = Message {
        text: NOTE_RECEIPT.into(),
        actor: None,
        model: None,
        plan: None,
        tools: vec![],
        user: false,
    };
    assert!(reply.is_note_receipt());
    let previous = serde_json::to_value(&reply).unwrap();
    assert!(previous.get("model").is_none());
    assert_eq!(serde_json::from_value::<Message>(previous).unwrap(), reply);
    reply.user = true;
    assert!(!reply.is_note_receipt());
    reply.user = false;
    reply.actor = Some("codex".into());
    assert!(!reply.is_note_receipt());
    reply.actor = None;
    reply.plan = Some(Id::new_v4());
    assert!(!reply.is_note_receipt());
}

#[test]
fn reset_drops_an_inaccessible_plan_and_never_retargets_confirmation() -> Result<()> {
    use mcbtodo_domain::workspace::Cursor;
    let mut view = View {
        cursor: Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 1,
            digest: "first".into(),
        },
        timezone: "UTC".into(),
        date: "2026-12-19".parse()?,
        rows: vec![],
    };
    let mut desk = Desk::from_view(
        PathBuf::new(),
        PathBuf::new(),
        chrono_tz::UTC,
        None,
        view.clone(),
    );
    let old = DayPlan {
        id: Id::new_v4(),
        status: PlanStatus::Draft,
        source: "shared".into(),
        proof: "first".into(),
        rows: vec![],
        issues: vec![],
        conflicts: vec![],
    };
    let mut replacement = old.summary();
    replacement.id = Id::new_v4();
    desk.plans.push(old.summary());
    desk.plan = Some(old);
    desk.send("/review")?;
    assert!(desk.confirm);
    view.cursor.seq += 1;
    view.cursor.digest = "second".into();
    desk.apply_board(BoardUpdate {
        reset: true,
        view,
        plans: Some(vec![replacement.clone()]),
        scopes: None,
        removed: vec![],
    })?;
    assert_eq!(desk.plans, vec![replacement]);
    assert!(desk.plan.is_none() && !desk.confirm);
    assert!(
        desk.send("/confirm")
            .unwrap_err()
            .to_string()
            .contains("/review")
    );
    Ok(())
}
