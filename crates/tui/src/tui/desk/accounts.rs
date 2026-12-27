//! Account choices bind to a reviewed scope snapshot. The UI receives public
//! session handles, never a session secret or an owner return capability.
use super::*;
use crate::tui::daily::escaped;
use anyhow::ensure;
use mcbtodo_client::{
    GrantOutcome,
    desk::{AgentCapability, GrantEdit, ScopeAccess, ScopeRight as Right, WriteStatus},
};
use mcbtodo_domain::workspace::{
    Cursor,
    access::{Grant, SessionInfo, Subject},
};
use std::{collections::BTreeSet, path::PathBuf};
mod inspect;
mod local;
mod view;
use inspect::Info;
pub(super) use local::startup;
pub(super) use view::draw;
type Rights = BTreeSet<Right>;
pub(super) fn local_owner(desk: &Desk) -> bool {
    desk.is_owner() && desk.session_id().is_none() && std::env::var_os("MCB_SESSION").is_none()
}
#[derive(Default)]
pub(super) struct Origin {
    #[cfg(target_os = "linux")]
    owner: Option<mcbtodo_client::desk::WindowOwner>,
}
#[derive(Default)]
pub(super) struct Panel {
    pub(super) show: bool,
    pub(super) return_allowed: bool,
    starting: bool,
    tab: usize,
    index: usize,
    team: Option<Id>,
    outgoing: Option<Id>,
    data: Option<Data>,
    mode: Mode,
    notice: String,
    scroll: ReviewViewport,
}

#[derive(Debug, PartialEq, Eq)]
struct Data {
    at: Cursor,
    scope: Id,
    user: Id,
    observed: Option<ScopeAccess>,
    sessions: Vec<SessionInfo>,
    choices: Vec<(Id, Id)>,
    team: Id,
    roster: Vec<Id>,
    team_grants: Vec<Grant>,
    prefs: local::Prefs,
}
impl Data {
    fn read(desk: &Desk, team: Id) -> Result<Self> {
        let scope = desk.scope;
        let mut data = Self {
            at: desk.view.cursor.clone(),
            scope,
            user: desk.user_id(),
            observed: None,
            sessions: vec![],
            choices: vec![],
            team,
            roster: vec![],
            team_grants: vec![],
            prefs: local::read(desk),
        };
        // The SDK filters grants for ordinary sessions and omits the
        // directory and rosters. Administrative views require separate checks.
        let observed = desk.scope_access()?;
        ensure!(observed.cursor == data.at, "授权列表有新版本，按 r 重读");
        if desk.is_owner() {
            (data.roster, data.team_grants) = desk.team_access_at(&observed, team)?;
            #[cfg(target_os = "linux")]
            if local_owner(desk) {
                data.sessions = desk.member_sessions(&observed)?;
                for snapshot in desk.member_accesses()? {
                    ensure!(snapshot.cursor == data.at, "权限有变化，请重读");
                    for user in snapshot.users.iter().filter(|u| !u.owner) {
                        if snapshot.grants.iter().any(|g| {
                            !g.revoked
                                && g.rights.contains(&Right::Read)
                                && snapshot.covers_user(g, user.id)
                        }) {
                            data.choices.push((snapshot.scope, user.id));
                        }
                    }
                }
            }
        }
        data.observed = Some(observed);
        Ok(data)
    }
    fn current(&self, desk: &Desk) -> bool {
        self.user == desk.user_id() && self.scope == desk.scope && self.at == desk.view.cursor
    }
    fn name(&self, id: Id) -> String {
        self.observed
            .as_ref()
            .and_then(|a| a.users.iter().find(|u| u.id == id))
            .map(|u| format!("{} {}", escaped(&u.name), items::code(id)))
            .unwrap_or_else(|| id.to_string())
    }
}

#[derive(Default)]
enum Mode {
    #[default]
    Browse,
    Inspect(Info),
    Text(Field, String),
    Rights(Subject, Rights),
    Confirm(Edit, String),
}
#[derive(Clone, Copy)]
enum Field {
    New,
    Login,
    Profile(usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Edit {
    Load,
    Create(String),
    Give(Subject, Rights),
    Revoke(Id),
    Roster { remove: Option<Id>, add: Option<Id> },
    Switch(Id, Id),
    Issue(Id, Id),
    Close(Id, Id),
    Owner,
    Preview(PathBuf),
    Login(PathBuf, (Id, String, Id)),
    Capability(AgentCapability, bool),
    Preference(local::Edit),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Request {
    at: Cursor,
    scope: Id,
    user: Id,
    team: Id,
    edit: Edit,
    observed: Option<ScopeAccess>,
    data: Option<Data>,
    notice: String,
    login: Option<(Id, String, Id)>,
}
impl Request {
    fn send(ui: &mut Ui, edit: Edit) -> Action {
        let desk = &ui.desk;
        let p = &mut ui.accounts;
        if ui.offline.is_some() && edit != Edit::Owner {
            ui.error = Some("连接中断，请按 F5 重连".into());
            return Action::Draw;
        }
        let read = matches!(edit, Edit::Load | Edit::Owner);
        if !read && p.data.as_ref().is_none_or(|d| !d.current(desk)) {
            ui.error = Some("工作区已变化，请按 r 重读后重新核对".into());
            p.mode = Mode::Browse;
            return Action::Draw;
        }
        p.notice.clear();
        let observed = if read {
            None
        } else {
            p.data.as_ref().and_then(|d| d.observed.clone())
        };
        Action::Send(Submission::Accounts(Box::new(Self {
            at: desk.view.cursor.clone(),
            scope: desk.scope,
            user: desk.user_id(),
            team: p.team.unwrap_or(desk.scope),
            edit,
            observed,
            data: None,
            notice: String::new(),
            login: None,
        })))
    }
    pub(super) fn changes_identity(&self) -> bool {
        matches!(self.edit, Edit::Owner | Edit::Switch(..) | Edit::Login(..))
    }
    pub(super) fn returning(&self) -> bool {
        self.edit == Edit::Owner
    }
    pub(super) fn run(&mut self, desk: &mut Desk, origin: &mut Origin) -> Result<()> {
        ensure!(
            self.user == desk.user_id() && self.scope == desk.scope,
            "账号或范围已变化"
        );
        if self.edit != Edit::Load {
            ensure!(
                desk.write_status() == WriteStatus::Ready,
                "请先核对未决写入"
            );
            ensure!(
                self.returning() || self.at == desk.view.cursor,
                "工作区已变化，请重读"
            );
        }
        #[cfg(not(target_os = "linux"))]
        let _ = origin;
        let observed = || {
            self.observed
                .as_ref()
                .filter(|_| desk.is_owner())
                .context("需要当前项目的管理凭据")
        };
        let mut committed = false;
        match &self.edit {
            Edit::Load => {}
            Edit::Create(name) => {
                ensure!(local_owner(desk), "仅本机库主可创建新账号");
                desk.add_workspace_member(observed()?, name)?;
                committed = true;
                self.notice = "已创建账号，尚未授权".into();
            }
            Edit::Roster { remove, add } => {
                desk.edit_team_at(observed()?, self.team, *remove, *add)?;
                committed = true;
            }
            Edit::Give(..) | Edit::Revoke(_) => {
                let snapshot = observed()?;
                let outcome = match &self.edit {
                    Edit::Give(Subject::User(user), rights) => desk.update_scope_access(
                        snapshot,
                        GrantEdit::Give {
                            user: *user,
                            rights: rights.clone(),
                        },
                    )?,
                    Edit::Give(Subject::Team(team), rights) => {
                        desk.grant_team_at(snapshot, *team, rights.clone())?
                    }
                    Edit::Revoke(id) => {
                        desk.update_scope_access(snapshot, GrantEdit::Revoke(*id))?
                    }
                    _ => unreachable!(),
                };
                match outcome {
                    GrantOutcome::Acknowledged(_) => committed = true,
                    GrantOutcome::NotSent(e) => bail!("未发送 · {}", notice::cause(e)),
                    GrantOutcome::Rejected(e) => bail!("已拒绝 · {}", notice::cause(e)),
                    _ => bail!("授权结果待核对，未重发。请重读授权列表"),
                }
            }
            #[cfg(target_os = "linux")]
            Edit::Switch(scope, user) | Edit::Issue(scope, user) => {
                ensure!(local_owner(desk), "仅本机库主可签发或切换成员会话");
                let access = desk
                    .member_accesses()?
                    .into_iter()
                    .find(|a| a.scope == *scope && a.cursor == self.at)
                    .context("授权已变化，请重读")?;
                if matches!(self.edit, Edit::Issue(..)) {
                    let (_, file) = desk.issue_member_login_in(&access, *user)?;
                    self.notice = format!(
                        "登录文件已签发，仅本人可读  {}",
                        escaped(&file.display().to_string())
                    );
                    committed = true;
                } else {
                    let owner = desk.window_owner().context("需要本地库主窗口")?;
                    *desk = desk.switch_member_in(&access, *user)?;
                    origin.owner = Some(owner);
                    return Ok(());
                }
            }
            #[cfg(target_os = "linux")]
            Edit::Owner => {
                *desk = desk.switch_owner(origin.owner.as_ref().context("此窗口无原库主身份")?)?;
                origin.owner = None;
                return Ok(());
            }
            #[cfg(target_os = "linux")]
            Edit::Close(user, id) => {
                desk.revoke_member_session(observed()?, *user, *id)?;
                committed = true;
            }
            #[cfg(target_os = "linux")]
            Edit::Preview(path) => {
                self.login = Some(desk.preview_member(path)?);
                return Ok(());
            }
            #[cfg(target_os = "linux")]
            Edit::Login(path, expected) => {
                let owner = desk.window_owner();
                let next = desk.switch_member_login(path, expected)?;
                ensure!(next.session_id() != desk.session_id(), "此窗口已登录该会话");
                *desk = next;
                if owner.is_some() {
                    origin.owner = owner;
                }
                return Ok(());
            }
            Edit::Capability(cap, enabled) => {
                ensure!(inspect::authorized(desk, *cap), "当前身份缺少此项范围权限");
                ensure!(
                    desk.agent_access().enabled(*cap) == Some(!enabled),
                    "本机设置已变更，先重读"
                );
                desk.set_agent_capability(*cap, *enabled)?;
                committed = true;
            }
            Edit::Preference(edit) => {
                local::apply(desk, edit)?;
                committed = true;
            }
            #[cfg(not(target_os = "linux"))]
            _ => bail!("此平台不支持本地成员凭据"),
        }
        if committed && self.notice.is_empty() {
            self.notice = "已保存，请核对最新列表".into();
        }
        match desk.refresh().and_then(|_| Data::read(desk, self.team)) {
            Ok(data) => self.data = Some(data),
            Err(_) if committed => self
                .notice
                .push_str(" · 已写入，重读失败，请刷新，勿重复提交"),
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

pub(super) fn receive(ui: &mut Ui, r: Request) {
    let panel = &mut ui.accounts;
    panel.outgoing = None;
    panel.mode = Mode::Browse;
    if let (Edit::Preview(path), Some(login)) = (r.edit, r.login) {
        panel.mode = Mode::Confirm(
            Edit::Login(path, login.clone()),
            format!(
                "切换到成员 {}  {}\n范围 {}\n仅切换当前窗口",
                escaped(&login.1),
                login.0,
                login.2
            ),
        );
        return;
    }
    panel.data = r.data;
    panel.index = panel
        .index
        .min(panel.lines(&ui.desk).len().saturating_sub(1));
    panel.notice = r.notice;
}

pub(super) fn open(ui: &mut Ui, tab: usize) -> Action {
    ui.mouse.reset();
    ui.accounts = Panel {
        show: true,
        return_allowed: ui.accounts.return_allowed,
        tab,
        ..Panel::default()
    };
    Request::send(ui, Edit::Load)
}

pub(super) fn find(ui: &mut Ui, code: KeyCode) -> Action {
    input(ui, Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

const TABS: [&str; 7] = [
    "成员",
    "授权",
    "团队",
    "切换账号",
    "会话",
    "Agent 权限",
    "个人资料",
];
const CAPS: [&str; 4] = ["发送消息", "附加工作", "起草计划", "请求工具"];
const RIGHTS: [&str; Right::ALL.len()] = [
    "查看",
    "说明",
    "起草",
    "决策",
    "写入",
    "委托",
    "工具",
    "管理",
    "引用目录",
];
fn rights_text(rights: &Rights) -> String {
    Right::ALL
        .iter()
        .zip(RIGHTS)
        .filter_map(|(r, s)| rights.contains(r).then_some(s))
        .collect::<Vec<_>>()
        .join("、")
}
fn confirm(ui: &mut Ui, edit: Edit, text: String) -> Action {
    ui.accounts.scroll = Default::default();
    ui.accounts.mode = Mode::Confirm(edit, text);
    Action::Draw
}
mod input;
pub(super) use input::input;

#[cfg(test)]
#[test]
fn citation_grants_are_distinct_from_management_and_notes() {
    let mut ui = super::tests::board();
    ui.accounts.mode = Mode::Rights(Subject::User(Id::new_v4()), [Right::Read].into());
    for (n, expected) in [('9', "查看、引用目录"), ('8', "管理"), ('9', "引用目录")] {
        input(
            &mut ui,
            Event::Key(KeyEvent::new(KeyCode::Char(n), KeyModifiers::NONE)),
        );
        let Mode::Rights(_, rights) = &ui.accounts.mode else {
            panic!()
        };
        assert_eq!(rights_text(rights), expected);
    }
    input(
        &mut ui,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert!(ui.error.unwrap().contains("查看"));
}
