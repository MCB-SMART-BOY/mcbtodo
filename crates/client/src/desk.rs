//! Shared interactive workbench. Conversation history stays on this device.
use crate::workspace::{Target, Workspace};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Edit, Id,
    planning::*,
    time::DateTimeSpan,
    workspace::{
        Action, Scope, TimeBlock,
        access::{Identity, Right, UserView as User},
        service::*,
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::workspace::Access;
use std::path::PathBuf;
use std::sync::Arc;

fn workbench_socket(paths: &WorkspacePaths, access: &Access) -> PathBuf {
    if access.is_remote() {
        PathBuf::new()
    } else {
        paths.socket_path()
    }
}

mod access;
pub use access::{AgentAccess, AgentCapability};
mod grants;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod task_center;
pub use crate::ScopeMember;
#[cfg(target_os = "linux")]
pub use grants::WindowOwner;
pub use grants::{Duty, GrantEdit, ScopeAccess};
pub use mcbtodo_domain::workspace::access::Right as ScopeRight;
pub use mcbtodo_domain::workspace::{
    AgentDelivery, Assignment, Execution, Performer, Run, RunStatus, RunUpdate,
};
mod agent;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
pub use agent::ResourceTurn;
#[cfg(all(target_os = "linux", feature = "native-agent", feature = "host"))]
pub use agent::background::{BackgroundJob, BackgroundState};
pub use agent::{
    AgentApproval, AgentOption, AgentProcessExit, AgentProgram, AgentProject, AgentQuestion,
    AgentQuestions, AgentTurnInfo, ImageUnsupported, ModelService, QuestionProgress, Quota,
    Supplement, TokenUsage, TurnAttachment, TurnMetrics, VaultSkill,
};
mod batch;
mod conversations;
use conversations::Chats;
pub use conversations::{Conversation, EarlierChange, EarlierLine, EarlierText, Tool};
pub mod environment;
pub mod journal;
pub use batch::{place_block, shift_block};
pub use environment::Environment;
#[cfg(all(
    any(
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        windows
    ),
    feature = "host"
))]
mod startup;
#[cfg(all(
    any(
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        windows
    ),
    feature = "host"
))]
pub use startup::RemoteLogin;
#[cfg(all(
    any(
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        windows
    ),
    feature = "host"
))]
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

mod history;
mod operations;
mod snapshot;
mod writes;
pub use operations::*;
#[cfg(feature = "host")]
mod recovery;
pub use history::HistoryEntry;
use history::{Direction, History};
pub use writes::WriteStatus;

/// The service may have changed a plan. Read its state before another
/// decision. A new draft has no service-assigned ID until it is observed.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("计划变更结果尚未确认，请核对计划列表和最新差异，切勿重复提交。")]
pub struct UnconfirmedPlan {
    pub id: Option<Id>,
}

use writes::Writes;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Frontend {
    Shell,
    Terminal,
    Desktop,
}
impl Frontend {
    #[cfg(target_os = "linux")]
    fn can_switch_account(self) -> bool {
        matches!(self, Self::Desktop | Self::Terminal)
    }

    fn calendar(self) -> bool {
        matches!(self, Self::Terminal | Self::Desktop)
    }

    fn input(self) -> &'static str {
        match self {
            Self::Desktop => "sdk",
            Self::Shell | Self::Terminal => "shell",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Desk {
    material: Option<Box<PlanBasis>>,
    sdk: Option<crate::Client>,
    writes: Writes,
    #[cfg(target_os = "linux")]
    login: grants::WindowLogin,
    #[cfg(all(
        any(
            target_os = "linux",
            target_os = "macos",
            target_os = "android",
            windows
        ),
        feature = "host"
    ))]
    service: Option<Arc<startup::SessionService>>,
    pub scope: Id,
    pub scopes: Vec<Scope>,
    sessions: std::collections::BTreeMap<Id, LocalSession>,
    drafting: bool,
    history: History,
    reviewed: Option<Arc<operations::Reviewed>>,
    paths: Option<WorkspacePaths>,
    access: Access,
    user: Option<User>,
    rights: std::collections::BTreeSet<Right>,
    agent_rules: Option<access::Rules>,
    // Polling a device preference must not opt an already-open window into
    // sharing local files. Only a fresh open or explicit trust can do that.
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    accepted_root: Option<Id>,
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
    capture_feedback: bool,
    feedback: Option<Message>,
    chats: Chats,
    stream: Arc<std::sync::Mutex<Option<Message>>>,
    turn: agent::Control,
    question: QuestionProgress,
    question_reply: Option<Arc<agent::QuestionReply>>,
    pub confirm: bool,
    pub focus: Option<Id>,
}

#[derive(Clone, Debug, Default)]
struct LocalSession {
    material: Option<Box<PlanBasis>>,
    writes: Writes,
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
            material: None,
            sdk: self.sdk.clone(),
            writes: Writes::default(),
            #[cfg(target_os = "linux")]
            login: self.login.independent(),
            #[cfg(all(
                any(
                    target_os = "linux",
                    target_os = "macos",
                    target_os = "android",
                    windows
                ),
                feature = "host"
            ))]
            service: self.service.clone(),
            paths: self.paths.clone(),
            socket: self.socket.clone(),
            root: self.root.clone(),
            access: self.access.clone(),
            user: self.user.clone(),
            rights: self.rights.clone(),
            agent_rules: self.agent_rules.clone(),
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            accepted_root: self.accepted_root,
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
            capture_feedback: false,
            feedback: None,
            chats: Chats::default(),
            stream: Default::default(),
            turn: Default::default(),
            question: Default::default(),
            question_reply: None,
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
            material: None,
            sdk: None,
            writes: Writes::default(),
            #[cfg(target_os = "linux")]
            login: Default::default(),
            #[cfg(all(
                any(
                    target_os = "linux",
                    target_os = "macos",
                    target_os = "android",
                    windows
                ),
                feature = "host"
            ))]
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
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            accepted_root: None,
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
            capture_feedback: false,
            feedback: None,
            chats: Chats::default(),
            stream: Default::default(),
            turn: Default::default(),
            question: Default::default(),
            question_reply: None,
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
        Self::open_target(
            paths,
            Target::resolve(paths, Some(&root))?,
            zone,
            date,
            scope,
        )
    }
    pub fn open_target(
        paths: &WorkspacePaths,
        target: Target,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        Self::open_projection(paths, target, zone, date, scope, Frontend::Shell)
    }

    /// The terminal needs the full calendar and relationship projection, but
    /// keeps the shell identity, conversation and outstanding write receipts.
    pub fn terminal(
        paths: &WorkspacePaths,
        target: Target,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
    ) -> Result<Self> {
        #[cfg(all(target_os = "linux", feature = "host"))]
        {
            use std::io::{self, IsTerminal};
            if !target.is_named()
                && io::stdin().is_terminal()
                && io::stdout().is_terminal()
                && let Some(root) = target.local_path()
            {
                return Self::connect_interactive(
                    paths,
                    root.to_owned(),
                    zone,
                    date,
                    scope,
                    Frontend::Terminal,
                );
            }
        }
        Self::open_projection(paths, target, zone, date, scope, Frontend::Terminal)
    }
    fn open_projection(
        paths: &WorkspacePaths,
        target: Target,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
        frontend: Frontend,
    ) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        let input = frontend.input();
        let (root, access) = target.into_parts(input);
        let socket = workbench_socket(paths, &access);
        let connection = crate::Client::open_workbench(&socket, &root, &access, input)?;
        let desk = Self::load_projection(paths, zone, date, scope, frontend, access, connection)?;
        #[cfg(target_os = "linux")]
        let desk = {
            let mut initial = desk;
            if initial.session_id().is_some() {
                initial.login.ticket = std::env::var_os("MCB_SESSION")
                    .map(std::path::absolute)
                    .transpose()?;
            }
            initial
        };
        Ok(desk)
    }

    // The SDK and the scoped projection come from one authenticated
    // connection. A window switch never reloads process-wide credentials.
    fn load_projection(
        paths: &WorkspacePaths,
        zone: Tz,
        date: Option<NaiveDate>,
        scope: Option<Id>,
        frontend: Frontend,
        access: Access,
        (sdk, info): (crate::Client, Identity),
    ) -> Result<Self> {
        let socket = workbench_socket(paths, &access);
        let root = sdk.root_path().to_owned();
        let scope = scope.unwrap_or(info.scope);
        let binding = sdk.bound_session(Some(crate::ScopeId(scope)))?;
        let update = binding.workbench_board(zone, date, frontend.calendar(), None)?;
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
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        desk.load_root_preference();
        desk.scopes = update.scopes.unwrap_or_default();
        desk.plans = update.plans.unwrap_or_default();
        if let Some(p) = desk.plans.first() {
            desk.plan = Some(desk.ask(PlanRequest::Show { id: p.id })?);
        }
        desk.load_chats();
        desk.restore_writes();
        Ok(desk)
    }
    pub fn user_id(&self) -> Id {
        self.user.as_ref().map_or(Id::nil(), |user| user.id)
    }
    /// The connected address, if this window is bound to a TLS service.
    pub fn remote_address(&self) -> Option<std::net::SocketAddr> {
        self.access.remote_target().map(|(address, _, _)| address)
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
    /// Browse the current scope through the common resource interface.
    /// Reuse the window's checked session, never open a local fallback.
    pub fn resource_vault(&self) -> Result<impl crate::vault::Vault + use<>> {
        self.sdk_session()
    }

    #[cfg(all(target_os = "linux", feature = "vault-service"))]
    pub fn sources(&self) -> Result<Vec<crate::vault::Source>> {
        crate::vault::Source::configured(self.source_paths())
    }
    #[cfg(all(target_os = "linux", feature = "vault-service"))]
    pub(crate) fn source_paths(&self) -> Option<(WorkspacePaths, std::path::PathBuf)> {
        let paths = self.paths.as_ref()?;
        let file = if self.is_owner() && self.session_id().is_none() && !self.access.is_remote() {
            "sources.toml".to_owned()
        } else {
            format!(
                "sources.{}.{}.{}.toml",
                self.view.cursor.root,
                self.view.cursor.epoch,
                self.user_id()
            )
        };
        Some((paths.clone(), paths.config_path().with_file_name(file)))
    }
    pub(crate) fn sdk_session(&self) -> Result<crate::Session> {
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
        *session.material.lock().expect("scope material") = self.material.clone();
        Ok(session)
    }

    /// Aggregate the owner's visible homes without changing the current write target.
    pub fn my_week(&self, date: NaiveDate) -> Result<mcbtodo_domain::workspace::service::Week> {
        let result = self
            .sdk_session()?
            .workspace()
            .my_week(self.is_owner(), self.zone, date)?;
        ensure!(
            result.cursor == self.view.cursor,
            "工作区有变化，请刷新再查看一周"
        );
        Ok(result)
    }

    fn scope_notes(&self) -> Result<Box<ScopeNotes>> {
        self.sdk_session()?.notes()
    }

    fn resolve_items(
        &self,
        targets: Vec<String>,
    ) -> Result<(
        Vec<mcbtodo_domain::workspace::WorkItem>,
        mcbtodo_domain::workspace::Cursor,
    )> {
        let (cursor, items) = Workspace::bound(self.sdk_session()?).resolve(targets)?;
        Ok((items, cursor))
    }

    fn identity(&self) -> Result<Identity> {
        self.sdk_session()?.workbench_identity()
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
        ensure!(
            !self.agent_running() && !self.other_chat_running(),
            "请先停止当前助手，再切换工作范围"
        );
        let session = self
            .sdk_session()?
            .client
            .bound_session(Some(crate::ScopeId(id)))?;
        let update = session.workbench_board(self.zone, date, self.frontend.calendar(), None)?;
        let plans = update.plans.unwrap_or_default();
        let plan_id = match saved {
            Some(s) => s.plan.filter(|id| plans.iter().any(|p| p.id == *id)),
            None => plans.first().map(|p| p.id),
        };
        let plan = if let Some(plan_id) = plan_id {
            Some(session.plan_detail(self.zone, PlanRequest::Show { id: plan_id }, None)?)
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
        self.forget_project_agent();
        std::mem::swap(&mut self.agent, &mut prior.agent);
        std::mem::swap(&mut self.history, &mut prior.history);
        std::mem::swap(&mut self.writes, &mut prior.writes);
        std::mem::swap(&mut self.drafting, &mut prior.drafting);
        std::mem::swap(&mut self.material, &mut prior.material);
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
            self.restore_writes();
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
    fn ask(&self, request: PlanRequest) -> Result<DayPlan> {
        self.sdk_session()?.plan_detail(self.zone, request, None)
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
    /// Re-open this plan and review it again before another edit or decision.
    /// A passive board refresh does not count as an explicit recheck.
    pub fn plan_needs_recheck(&self, id: Id) -> bool {
        self.writes.unconfirmed_plans.contains(&id)
    }

    pub fn select_plan(&mut self, id: Id) -> Result<()> {
        let plan = self.ask(PlanRequest::Show { id })?;
        self.writes.unconfirmed_plans.remove(&id);
        self.cancel();
        self.plan = Some(plan);
        self.drafting = false;
        Ok(())
    }
    pub fn refresh(&mut self) -> Result<bool> {
        self.refresh_update(self.board_update()?)
    }

    fn board_update(&self) -> Result<BoardUpdate> {
        self.sdk_session()?.workbench_board(
            self.zone,
            self.date,
            self.frontend.calendar(),
            Some((&self.view.cursor, self.view.date)),
        )
    }

    fn refresh_update(&mut self, update: BoardUpdate) -> Result<bool> {
        if update.view.cursor != self.view.cursor {
            self.refresh_rights()?;
        }
        let board = self.apply_board(update)?;
        Ok(self.finish_write_refresh() || board)
    }
    /// Poll between commands. Never replace a partially assembled response.
    pub fn poll_workspace(&mut self) -> Result<bool> {
        let reconciled = self.reconcile_write()?;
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
            .is_some_and(|old| fresh.as_ref().is_none_or(|p| !same_plan_intent(old, p)))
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
            self.last_reply_mut().expect("posted").plan = Some(p.id);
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
    /// Route transient control and polling feedback outside the conversation.
    /// Recorded chat turns own their archive separately.
    pub fn with_feedback<T>(&mut self, op: impl FnOnce(&mut Self) -> T) -> T {
        let prior = std::mem::replace(&mut self.capture_feedback, true);
        self.feedback = None;
        let result = op(self);
        self.capture_feedback = prior;
        result
    }

    /// Consume the last transient reply, never a prompt or a previous chat item.
    pub fn take_feedback(&mut self) -> Option<String> {
        self.feedback.take().map(|message| message.text)
    }

    fn last_reply_mut(&mut self) -> Option<&mut Message> {
        if self.capture_feedback {
            self.feedback.as_mut()
        } else {
            self.messages.last_mut()
        }
    }

    fn message(&mut self, user: bool, text: String) {
        let message = Message {
            plan: None,
            user,
            text,
            tools: Vec::new(),
            actor: None,
            model: None,
        };
        self.post_message(message);
    }
    fn post_message(&mut self, message: Message) {
        if self.capture_feedback {
            if !message.user {
                self.feedback = Some(message);
            }
            return;
        }
        if self.messages.len() >= 100 {
            self.messages.remove(0);
        }
        self.messages.push(message);
    }
    fn say(&mut self, text: impl Into<String>) {
        self.message(false, text.into())
    }
    fn query(&self, query: Query, limit: Option<usize>) -> Result<View> {
        Workspace::bound(self.sdk_session()?).query(self.zone, query, Some(self.view.date), limit)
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
        for row in view.rows.iter().take(count) {
            answer.push('\n');
            answer.push_str(&row.item.title);
            if let Some(due) = row.item.due
                && (!today || due == view.date)
            {
                answer.push_str(&format!(" · {due} 截止"));
            }
            for block in row.item.blocks_on(view.date, self.zone).filter(|_| today) {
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
        self.change_as(request, None, None)
    }
    fn change_as(
        &mut self,
        request: PlanRequest,
        agent: Option<&str>,
        replay: Option<Direction>,
    ) -> Result<()> {
        self.check_write_ready()?;
        if let PlanRequest::Revise { id, .. }
        | PlanRequest::Apply { id, .. }
        | PlanRequest::Undo { id, .. } = &request
        {
            ensure!(
                !self.plan_needs_recheck(*id),
                UnconfirmedPlan { id: Some(*id) }
            );
        }
        let proposal = matches!(request, PlanRequest::Draft { .. });
        let dependencies = if matches!(request, PlanRequest::Undo { .. }) {
            self.redo_dependencies()?
        } else {
            Default::default()
        };
        let result = self
            .sdk_session()?
            .plan_detail(self.zone, request, agent)
            .map_err(|err| {
                use crate::workspace::{Phase, WorkspaceError};
                if let Some(failure) = err.downcast_ref::<WorkspaceError>() {
                    if failure.phase == Phase::Unknown {
                        self.cancel();
                        let id = failure.plan_id;
                        if let Some(id) = id {
                            self.writes.unconfirmed_plans.insert(id);
                        }
                        return err.context(UnconfirmedPlan { id });
                    }
                    if failure.reason == Some(FailureReason::PlanTimezoneMismatch) {
                        return err.context("请在草稿原时区调整时间或选择。");
                    }
                }
                err
            })?;
        if result.status != PlanStatus::Draft {
            self.drafting = false;
            self.record_decision(&result, dependencies);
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
        self.refresh_after_plan(&feedback);
        if let Some((id, diff)) = proposal {
            let source = self.agent_name().to_owned();
            self.say(format!("{source} · {diff}"));
            self.last_reply_mut().expect("posted").plan = Some(id);
            return Ok(());
        }
        self.say(self.write_notice().unwrap_or(&feedback).to_owned());
        Ok(())
    }
    fn write(&mut self, action: Action) -> Result<()> {
        self.perform(action, None)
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
        let pending = self.pending_write();
        let changed = self.poll_workspace()?;
        if pending.is_some() && pending != self.pending_write() && cmd != "/write-status" {
            bail!(
                "上次操作的核对状态已更新，本次输入没有执行。请使用 /write-status 查看后再操作。"
            );
        }
        if changed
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
                diff.push_str("同时段 · ");
                diff.push_str(&conflict.to_string());
                diff.push('\n');
            }
            if let Some(summary) = self.last_reply_mut() {
                summary.text.insert_str(0, &diff);
            }
        }
        Ok(())
    }

    /// Interpret ephemeral text entered by the user. UI widgets use execute.
    pub fn send_ephemeral(&mut self, input: &str) -> Result<()> {
        if split(input.trim()).0 == "/ask" {
            self.reset_turn_progress();
        }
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
        let reviewed = self.begin_action(shown);
        use DeskAction as Op;
        let operation = match cmd {
            "/write-status" | "/dismiss-write" => {
                if cmd == "/dismiss-write" {
                    let pending = self.pending_write().context("没有待核对的请求")?;
                    ensure!(arg == pending.id().to_string(), "请指定当前待核对请求的 ID");
                    self.dismiss_write(pending)?;
                }
                let notice = if let Some(pending) = self.pending_write() {
                    format!("正在核对请求 {}，请勿重复提交。", pending.id())
                } else {
                    self.write_notice()
                        .unwrap_or("没有待核对的请求。")
                        .to_owned()
                };
                self.say(notice);
                return Ok(());
            }
            "/notes" if arg == "off" => {
                self.material = None;
                self.say("已停止为新草案绑定范围说明。已有计划仍保留原始依据。");
                return Ok(());
            }
            "/notes" => Op::Notes,
            "/whoami" => Op::Whoami,
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            "/agent-tui" => return self.terminal_command(arg),
            "/agent" => return self.select_chat_agent(arg),
            "/agent-access" => return self.agent_access_command(arg),
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            "/agent-cli" => return self.agent_cli_command(arg),
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            "/agent-root" => return self.agent_root_command(arg),
            #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
            "/agent-root" | "/agent-cli" => bail!("本客户端没有启用 Linux 原生 Agent"),
            "/ask" => {
                let (flag, text) = split(arg);
                let focus = flag == "--focus";
                Op::Ask {
                    prompt: if focus { text } else { arg }.to_owned(),
                    focus,
                }
            }
            "/focus" => {
                // A name lookup consults local data. Check the current grant
                // before disclosing whether the target is visible or ambiguous.
                if self.user.as_ref().is_some_and(|u| !u.owner) {
                    self.identity()?;
                }
                let id = if arg.is_empty() {
                    self.chosen()?.item.id
                } else if let Ok(id) = arg.parse::<Id>() {
                    id
                } else {
                    let mut found = self.view.rows.iter().filter(|r| r.item.title == arg);
                    let row = found.next().context("当前工作台未找到这项工作")?;
                    ensure!(found.next().is_none(), "有同名工作，请用 UUID 选择");
                    row.item.id
                };
                Op::Focus(id)
            }
            "/scopes" | "/scope" => Op::Scopes,
            "/help" => Op::Help,
            "/day" => Op::Day(match arg {
                "" | "today" => None,
                _ => Some(arg.parse()?),
            }),
            "/today" | "今天" | "今天做什么" | "今天做什么？" => Op::Today,
            "/next" | "下一步" => Op::Next,
            "/why" | "为什么" => Op::Why,
            "/add" => Op::Add(arg.into()),
            "/done" => {
                ensure!(arg.is_empty(), "请直接用 /done 完成当前工作");
                Op::Done
            }
            "/undo" | "/redo" => {
                ensure!(arg.is_empty(), "请使用 /undo 或 /redo，不需要参数");
                if cmd == "/redo" { Op::Redo } else { Op::Undo }
            }
            "/cancel" => Op::Cancel,
            "/new" => Op::NewPlan,
            "/plan" => match arg.parse::<Id>() {
                Ok(id) => Op::Plan(id),
                Err(_) => Op::PlanAt(if arg.is_empty() { 0 } else { number(arg)? }),
            },
            "/review" => Op::Review,
            "/confirm" => {
                ensure!(arg.is_empty(), "请只输入 /confirm");
                Op::Confirm
            }
            "/toggle" => Op::Toggle(number(split(arg).0)?),
            "/set" => {
                let (n, value) = split(arg);
                let row = number(n)?;
                Op::plan_row(self.current()?, row, value)?
            }
            "/time" => Op::schedule(arg)?,
            "/due" => Op::Due(Some(arg.parse()?)),
            "/edit" => Op::Rename(arg.into()),
            "/clear" | "/unschedule" => {
                ensure!(arg.is_empty(), "请直接输入 {cmd}");
                if cmd == "/clear" {
                    Op::Due(None)
                } else {
                    Op::Unschedule
                }
            }
            _ if cmd.starts_with('/') => bail!("未知指令，请输入 /help"),
            _ => {
                self.say(NOTE_RECEIPT);
                return Ok(());
            }
        };
        self.dispatch_action(operation, quick, reviewed)
    }
}

/// Only the host can bind a suggestion to an object and its observed revision.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum FocusEdit {
    Edit {
        title: String,
    },
    Due {
        date: NaiveDate,
    },
    Clear {},
    Unschedule {
        remove: Option<TimeBlock>,
    },
    Schedule {
        start: String,
        end: String,
        replace: Option<TimeBlock>,
    },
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
            Self::Unschedule { remove } => Edit::Unschedule {
                target,
                revision,
                remove: Self::original(work, remove, desk.zone)?.context("当前工作尚未排期")?,
            },
            Self::Schedule {
                start,
                end,
                replace,
            } => Edit::Schedule {
                target,
                revision,
                start,
                end,
                replace: Self::original(work, replace, desk.zone)?,
                preview: false,
            },
        })
    }

    /// A model may quote a complete attached interval but cannot nominate
    /// another item. Never fall back to the first of several appointments.
    fn original(
        work: &mcbtodo_domain::workspace::WorkItem,
        requested: Option<TimeBlock>,
        zone: Tz,
    ) -> Result<Option<DateTimeSpan>> {
        let old = if let Some(slot) = requested {
            ensure!(
                work.blocks().any(|b| b == slot),
                "原时段已变化或不属于当前工作，请重新核对。"
            );
            Some(slot)
        } else {
            ensure!(
                work.extra_blocks.is_empty(),
                "这项工作有多个时段，请在工作详情选择原时段，或在建议中给出完整的原起止时间。"
            );
            work.block
        };
        Ok(old
            .map(|b| DateTimeSpan::from_utc(b.start, b.end, zone))
            .transpose()?)
    }
}

const HELP: &str = concat!(
    "/undo 撤回、/redo 重做。单项 /add 标题、/done、/edit 标题、/due 日期、/clear、/time 09:00 10:00、/unschedule。同一时段可并行安排。共享计划需先复核。",
    "/new 新草稿 · /plan 序号 · /toggle 行 · /set 行 新值 · /review · /confirm · /cancel。",
    "查询 /today 所选日安排和截止 · /next 可执行工作 · /why 前置。\n",
    "/sessions 列出对话 · /switch 序号 · /chat-new [标题] · /chat-title 标题。\n",
    "/day 日期或 today 切换日期。/scopes 查看范围，/scope 编号 切换会话，/notes 阅读说明并绑定后续草案，/notes off 停止为新草案绑定。\n",
    "/whoami 查看主体与权限 · /focus [标题或 UUID] 查看或选择工作。\n",
    "/write-status 查看最近一次写入状态。手动核实后 /dismiss-write 请求ID 停止核对，原请求仍可能生效。\n",
    "/recover 查看上次未完成的提问，不自动重发。\n",
    "/agent [名称|local] 选择输入。/ask 问题 不附加当前工作。\n",
    "/agent-tui [名称] 查看或打开独立终端，使用个人账号，不发送工作或对话。\n",
    "/agent-access [send|focus|draft|tools on|off] 查看或限制本机当前范围的 Agent 能力。\n",
    "/agent-cli [read|write|off] 在可信根范围启用原生 CLI，写入逐次审批，附上工作时只读。\n",
    "/agent-root [trust|off] 查看、信任或关闭本机原生 Agent 的 Vault 根目录只读访问（Linux，根范围所有者）。\n",
    "/ask --focus 问题 附上当前工作和日期，可生成共享草稿。mcbtodo shell 普通文字留在本地。TUI 和图形会话选用 Agent 后，普通文字发给所选程序。"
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
        basis: None,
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
