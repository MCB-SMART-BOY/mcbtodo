//! Shared interactive workbench. Conversation stays local to the session.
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
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod agent;

pub fn is_workspace(root: &Path) -> Result<bool> {
    mcbtodo_vault::is_workspace(root)
}

#[derive(Clone, Debug)]
pub struct Message {
    pub user: bool,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Desk {
    pub scope: Id,
    pub scopes: Vec<Scope>,
    sessions: std::collections::BTreeMap<Id, LocalSession>,
    reviewed: Option<(Id, String, PlanStatus)>,
    paths: Option<WorkspacePaths>,
    access: Access,
    user: Option<User>,
    agent: Option<agent::Adapter>,
    socket: PathBuf,
    root: PathBuf,
    date: Option<NaiveDate>,
    pub view: Arc<View>,
    pub zone: Tz,
    pub plans: Vec<PlanSummary>,
    pub plan: Option<DayPlan>,
    pub messages: Vec<Message>,
    pub confirm: bool,
    pub focus: Option<Id>,
}

#[derive(Clone, Debug, Default)]
struct LocalSession {
    agent: Option<agent::Adapter>,
    messages: Vec<Message>,
    focus: Option<Id>,
    plan: Option<Id>,
    date: Option<NaiveDate>,
}

impl Desk {
    pub fn from_view(
        socket: PathBuf,
        root: PathBuf,
        zone: Tz,
        date: Option<NaiveDate>,
        view: View,
    ) -> Self {
        Self {
            scope: view.cursor.root,
            scopes: vec![],
            sessions: Default::default(),
            reviewed: None,
            paths: None,
            access: Access::local("shell"),
            user: None,
            agent: None,
            socket,
            root,
            date,
            zone,
            focus: view.rows.first().map(|r| r.item.id),
            view: Arc::new(view),
            plans: Vec::new(),
            plan: None,
            messages: vec![],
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
        let socket = paths.socket_path();
        let access = Access::load("shell")?;
        let Reply::Identity(info) = request_as(&socket, &root, None, &access, Command::Whoami)?
        else {
            bail!("expected shell identity")
        };
        let scope = scope.unwrap_or(info.scope);
        let operation = Box::new(Command::Board {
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
        let mut desk = Self::from_view(socket, root, zone, date, update.view);
        desk.paths = Some(paths.clone());
        desk.access = access;
        desk.user = Some(info.user);
        desk.scope = scope;
        desk.scopes = update.scopes.unwrap_or_default();
        desk.plans = update.plans.unwrap_or_default();
        if let Some(p) = desk.plans.first() {
            desk.plan = Some(desk.ask(PlanRequest::Show { id: p.id })?);
        }
        Ok(desk)
    }
    pub fn user_id(&self) -> Id {
        self.user.as_ref().map_or(Id::nil(), |user| user.id)
    }
    pub fn user_name(&self) -> &str {
        self.user.as_ref().map_or("本地", |user| &user.name)
    }
    fn identity(&self) -> Result<Identity> {
        let Reply::Identity(info) = self.call(Command::Whoami)? else {
            bail!("expected shell identity")
        };
        ensure!(
            info.scope == self.scope && info.user.id == self.user_id(),
            "会话身份已变更，请重新打开"
        );
        ensure!(
            info.rights.contains(&Right::Read),
            "当前范围的读取权限已撤销"
        );
        Ok(info)
    }
    pub fn scope_label(&self) -> String {
        self.scope_path(self.scope)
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
        let date = saved.map_or(self.date, |s| s.date);
        let Reply::Board(update) = self.in_scope(
            id,
            Command::Board {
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
        std::mem::swap(&mut self.agent, &mut prior.agent);
        prior.focus = self.focus;
        prior.plan = self.plan.as_ref().map(|p| p.id);
        prior.date = self.date;
        self.sessions.insert(self.scope, prior);
        self.view = Arc::new(update.view);
        self.focus = focus;
        self.plan = plan;
        self.plans = plans;
        self.scope = id;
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
    }
    pub fn refresh(&mut self) -> Result<bool> {
        let Reply::Board(update) = self.call(Command::Board {
            timezone: self.zone.name().into(),
            date: self.date,
            since: Some((self.view.cursor.clone(), self.view.date)),
        })?
        else {
            bail!("expected board")
        };
        self.apply_board(*update)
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
            None => incoming.map(|p| p.id),
        };
        let fresh = selected
            .map(|id| self.ask(PlanRequest::Show { id }))
            .transpose()?;
        if self.view.date != view.date {
            self.cancel();
            self.say(format!("已切换到 {}，请重新查看安排。", view.date));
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
            self.say(format!("收到 {} 的新计划，输入 /plan 1 查看。", p.source));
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
        self.messages.push(Message { user, text });
    }
    fn say(&mut self, text: impl Into<String>) {
        self.message(false, text.into())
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
        note: Option<String>,
    ) -> Result<()> {
        let result = self.ask_as(request, &access).map_err(|err| {
            if let Some((_, zone)) = err.to_string().split_once("revise this plan in ") {
                anyhow::anyhow!("请在草稿原时区 {zone} 调整时间或选择。")
            } else {
                err
            }
        })?;
        let feedback = match result.status {
            PlanStatus::Draft => format!(
                "已保存草稿，选中 {} / {} 项。/review 查看差异。",
                result.summary().selected,
                result.rows.len()
            ),
            PlanStatus::Applied => "已整批提交。再次 /review 可预览撤回。".into(),
            PlanStatus::Undone => "已整批撤回，保留操作记录。".into(),
        };
        self.plan = Some(result);
        self.refresh()
            .context("已保存，但刷新失败。请重新查看工作台")?;
        self.say(match note {
            Some(note) => format!("{note}\n{feedback}"),
            None => feedback,
        });
        Ok(())
    }
    fn write(&mut self, action: Action) -> Result<()> {
        let req = Request {
            base: self.view.cursor.clone(),
            request_id: Id::new_v4(),
            actions: vec![action],
        };
        let Reply::Receipt(r) = self.call(Command::Work(req))? else {
            bail!("expected receipt")
        };
        self.focus = r
            .created
            .first()
            .or(r.unlocked.first())
            .copied()
            .or(self.focus);
        self.refresh()
            .context("变更已提交，刷新失败。请重新查看工作台")?;
        let ids = r
            .unlocked
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let visible = self.view.rows.iter().filter(|w| ids.contains(&w.item.id));
        let count = visible.clone().count();
        let unlocked = visible
            .take(4)
            .map(|w| w.item.title.as_str())
            .collect::<Vec<_>>()
            .join("、");
        self.say(if !r.created.is_empty() {
            "已添加工作。".into()
        } else if unlocked.is_empty() {
            "已完成。".into()
        } else {
            format!("已完成，解锁 {count} 项工作 · {unlocked}")
        });
        Ok(())
    }

    /// Terminals that read one line at a time have no separate UI version.
    /// Reconcile once and never retarget a command typed against an older view.
    pub fn send_line(&mut self, line: &str) -> Result<()> {
        let (cmd, arg) = split(line.trim());
        let targeted = matches!(
            cmd,
            "/done" | "/why" | "为什么" | "/edit" | "/time" | "/due" | "/clear"
        ) || Self::shares_focus(line);
        let plan_edit = matches!(
            cmd,
            "/review" | "/confirm" | "/toggle" | "/set" | "/edit" | "/time" | "/due" | "/clear"
        );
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
        if self.refresh()?
            && (prior.is_some_and(|seen| seen != target(self))
                || plan.is_some_and(|p| p != selected(self))
                || item != position(self))
        {
            self.cancel();
            bail!("工作或计划已变化，请用 /focus 或 /plan 核对后重试");
        }
        self.send(line)?;
        if cmd == "/scope" && !arg.is_empty() {
            self.say(format!(
                "当前范围 {} · 输入 {}",
                self.scope_label(),
                self.agent_name()
            ));
        }
        if cmd == "/review" {
            let plan = self.current()?;
            let mut diff = String::new();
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
    pub fn send(&mut self, input: &str) -> Result<()> {
        let input = input.trim();
        ensure!(
            !input.is_empty() && input.len() <= 4096,
            "请输入 1 至 4096 字节的内容"
        );
        let (cmd, arg) = split(input);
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
        self.message(true, input.into());
        let reviewed = self.reviewed.take();
        self.confirm = false;
        // These answers otherwise use only local data. A named session may
        // have lost access since the previous background refresh.
        let mut can_decide = true;
        if self.user.as_ref().is_some_and(|u| !u.owner)
            && matches!(
                cmd,
                "/scopes"
                    | "/scope"
                    | "/focus"
                    | "/review"
                    | "/confirm"
                    | "/next"
                    | "下一步"
                    | "今天"
                    | "今天做什么"
                    | "今天做什么？"
            )
        {
            can_decide = self.identity()?.rights.contains(&Right::Decide);
        }
        match cmd {
            "/whoami" => {
                let identity = self.identity()?;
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
            "/agent" => self.select_agent(arg)?,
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
                    .map(|(i, s)| format!("{} · {}  {}", i + 1, self.scope_path(s.id), s.id))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "/help" => self.say(HELP),
            "/day" => {
                let date = match arg {
                    "" | "today" => None,
                    _ => Some(arg.parse()?),
                };
                let old = std::mem::replace(&mut self.date, date);
                if let Err(e) = self.refresh() {
                    self.date = old;
                    return Err(e);
                }
                self.say(format!("工作台日期 {} · {}", self.view.date, self.zone));
            }
            "/next" | "下一步" | "今天" | "今天做什么" | "今天做什么？" => {
                let next = self
                    .view
                    .rows
                    .iter()
                    .filter(|r| r.ready)
                    .take(5)
                    .map(|r| r.item.title.as_str())
                    .collect::<Vec<_>>()
                    .join("、");
                self.say(if next.is_empty() {
                    "当前没有可执行工作。".into()
                } else {
                    format!("可以先做 · {next}")
                });
            }
            "/why" | "为什么" => {
                let id = self.chosen()?.item.id;
                let Reply::View(v) = self.call(Command::Query {
                    query: Query::Why {
                        targets: vec![id.to_string()],
                    },
                    timezone: self.zone.to_string(),
                    date: Some(self.view.date),
                    limit: None,
                })?
                else {
                    bail!("expected details")
                };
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
                self.write(Action::Done {
                    items: vec![self.chosen()?.item.id],
                })?
            }
            "/cancel" => self.say("已取消确认，未提交。"),
            "/new" => {
                self.plan = None;
                self.say("下一条编辑将新建草稿，已有计划保留在 /plan。")
            }
            "/plan" => {
                let index = if arg.is_empty() { 0 } else { number(arg)? };
                let id = self.plans.get(index).context("没有这份计划")?.id;
                self.plan = Some(self.ask(PlanRequest::Show { id })?);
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
                            (*start, *end) = times(value)?;
                        }
                        Edit::Due { date, .. } => {
                            *date = if value == "-" {
                                None
                            } else {
                                Some(value.parse()?)
                            }
                        }
                        Edit::Rename { title, .. } => *title = value.into(),
                        _ => bail!("仅可调整标题、日期或时段"),
                    }
                }
                self.change(PlanRequest::Revise {
                    id: p.id,
                    proof: p.proof.clone(),
                    rows,
                })?
            }
            "/time" | "/due" | "/clear" | "/edit" => {
                let edit = match cmd {
                    "/time" => {
                        let (start, end) = times(arg)?;
                        FocusEdit::Schedule { start, end }
                    }
                    "/edit" => FocusEdit::Edit { title: arg.into() },
                    "/clear" => FocusEdit::Clear {},
                    _ => FocusEdit::Due { date: arg.parse()? },
                }
                .bind(self)?;
                if let Some(p) = self.plan.as_ref().filter(|p| p.status == PlanStatus::Draft) {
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
            _ => self.say("已记在本次会话，未发送给模型。用 /add 标题 新建工作，或输入 下一步。"),
        }
        Ok(())
    }
}

/// Only the host can bind a suggestion to an object and its observed revision.
#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum FocusEdit {
    Edit { title: String },
    Due { date: NaiveDate },
    Clear {},
    Schedule { start: String, end: String },
}

impl FocusEdit {
    fn bind(self, desk: &Desk) -> Result<Edit> {
        let work = &desk.chosen()?.item;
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
    "立即写入 /add 标题、/done。草拟 /edit 标题、/due 日期、/clear、/time 日期T开始 结束。",
    "/new 新草稿 · /plan 序号 · /toggle 行 · /set 行 新值 · /review · /confirm · /cancel。",
    "查询 /why · /next · /day 日期或 today。/scopes 查看范围，/scope 编号 切换会话。\n",
    "/whoami 查看主体与权限 · /focus [标题或 UUID] 查看或选择工作。\n",
    "/agent [名称|local] 选择输入。/ask 问题 仅发送问题。\n",
    "/ask --focus 问题 附上当前工作和日期，可生成共享草稿。普通文字始终留在本地。"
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
