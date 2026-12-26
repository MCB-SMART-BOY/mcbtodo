use super::*;
use crossterm::event::KeyCode::*;
pub(in crate::tui::desk) fn input(ui: &mut Ui, event: Event) -> Action {
    if let Event::Paste(text) = event {
        if let Mode::Text(_, s) = &mut ui.accounts.mode
            && text.len() + s.len() <= 4096
            && escaped(&text) == text
        {
            s.push_str(&text);
        }
        return Action::Draw;
    }
    let Event::Key(key) = event else {
        return Action::Draw;
    };
    if key.kind != KeyEventKind::Press {
        return Action::Draw;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let code = key.code;
    ui.error = None;
    let panel = &mut ui.accounts;
    if code == Esc {
        if matches!(panel.mode, Mode::Browse) {
            if !panel.starting {
                panel.show = false;
                panel.data = None;
            }
        } else {
            panel.mode = Mode::Browse;
        }
        return Action::Draw;
    }
    match &mut panel.mode {
        Mode::Inspect(info) => {
            if matches!(info, Info::Recovery(_)) && code == Enter {
                panel.mode = Mode::Browse;
                panel.show = false;
                return items::activity::open(ui);
            }
            if let Info::Recovery(expanded) = info
                && code == Char('d')
            {
                *expanded = !*expanded;
                panel.scroll = Default::default();
            } else {
                panel.scroll.scroll(code);
            }
            return Action::Draw;
        }
        Mode::Confirm(edit, _) => {
            if code == Char('y') && key.modifiers.is_empty() {
                if !panel.scroll.at_end() {
                    return fail(ui, "请先滚动到末尾核对全部内容");
                }
                let op = edit.clone();
                panel.mode = Mode::Browse;
                return Request::send(ui, op);
            }
            panel.scroll.scroll(code);
            return Action::Draw;
        }
        Mode::Text(f, s) => {
            match code {
                Char('u') if ctrl => s.clear(),
                Char(c) if !ctrl && !c.is_control() && s.len() + c.len_utf8() <= 4096 => s.push(c),
                Backspace => {
                    s.pop();
                }
                Enter => {
                    let value = s.trim().to_string();
                    match *f {
                        Field::New => {
                            return confirm(
                                ui,
                                Edit::Create(value.clone()),
                                format!("新账号  {value}\n不会自动获得任何项目权限"),
                            );
                        }
                        Field::Login => return Request::send(ui, Edit::Preview(value.into())),
                        Field::Profile(i) => {
                            if let Some(d) = &panel.data {
                                let change = d.prefs.edit(i, value.clone());
                                return match change {
                                    Ok(e) => confirm(
                                        ui,
                                        Edit::Preference(e),
                                        format!(
                                            "修改本机资料  {}\n{value}{}",
                                            view::PROFILE[i],
                                            if i == 3 {
                                                "\n改为文字头像会清除本机照片"
                                            } else if i == 5 {
                                                "\n将裁成 144 × 144 像素头像，与桌面端共用，仅保存在本机"
                                            } else {
                                                ""
                                            }
                                        ),
                                    ),
                                    Err(e) => fail(ui, e),
                                };
                            }
                        }
                    }
                }
                _ => {}
            }
            return Action::Draw;
        }
        Mode::Rights(subject, set) => {
            if let Char(n @ '1'..='9') = code
                && let Some(&r) = super::Right::ALL.get(n as usize - '1' as usize)
            {
                if !set.remove(&r) {
                    if r == super::Right::Manage {
                        set.clear();
                    } else if r != super::Right::Delegate {
                        set.remove(&super::Right::Manage);
                    }
                    set.insert(r);
                }
            } else if code == Enter {
                let dest = *subject;
                let rights = set.clone();
                if !super::Right::valid_set(&rights, ui.desk.scope == ui.desk.view.cursor.root) {
                    return fail(ui, "普通授权须包含查看。管理仅限根范围，且只能另加委托");
                }
                let target = match dest {
                    Subject::User(id) => {
                        format!("成员 {}  {id}", panel.data.as_ref().unwrap().name(id))
                    }
                    Subject::Team(id) => format!(
                        "团队 {}  {id}\n将影响现在和未来的直接成员",
                        escaped(&ui.desk.scope_path(id))
                    ),
                };
                let text = format!(
                    "范围 {}  {}\n{target}\n授予 {}",
                    escaped(&ui.desk.scope_label()),
                    ui.desk.scope,
                    rights_text(&rights)
                );
                return confirm(ui, Edit::Give(dest, rights), text);
            } else {
                panel.scroll.scroll(code);
            }
            return Action::Draw;
        }
        Mode::Browse => {}
    }
    if ctrl {
        if !panel.starting && code == Char('f') {
            return connections::finder(ui);
        }
        return Action::Draw;
    }
    match code {
        Char('o') if panel.return_allowed && !ui.desk.is_owner() => {
            return confirm(ui, Edit::Owner, "重新验证并返回本窗口的原库主".into());
        }
        Char('0') if panel.starting => {
            panel.show = false;
            panel.starting = false;
            panel.data = None;
            return Action::Draw;
        }
        Char('8') if !panel.starting => return calendar::settings(ui),
        Char('9') if !panel.starting => return preferences::open(ui),
        Char('0') if !panel.starting => return connections::open(ui),
        Char('i' | 'Y' | '?') if !panel.starting => {
            panel.mode = Mode::Inspect(match code {
                Char('i') => Info::Rights,
                Char('Y') => Info::Recovery(false),
                _ => Info::Keys,
            });
            panel.scroll = Default::default();
            return Action::Draw;
        }
        Char('r') => return Request::send(ui, Edit::Load),
        F(5) => return Action::Send(Submission::Reconnect),
        Char('l') => {
            panel.mode = Mode::Text(Field::Login, String::new());
            return Action::Draw;
        }
        Tab | BackTab | Char('1'..='7') if !panel.starting => {
            panel.tab = match code {
                Char(c) => c as usize - '1' as usize,
                BackTab => (panel.tab + 6) % 7,
                _ => (panel.tab + 1) % 7,
            };
            panel.index = 0;
            panel.outgoing = None;
            panel.notice.clear();
            return Action::Draw;
        }
        _ => {}
    }
    let Some(data) = &panel.data else {
        return Action::Draw;
    };
    if !data.current(&ui.desk) {
        return fail(ui, "工作区已变化，请按 r 重读");
    }
    let desk = &ui.desk;
    let index = panel.index;
    let count = panel.lines(desk).len();
    let user = data.observed.as_ref().and_then(|a| a.users.get(index));
    let chosen = user.map(|u| u.id);
    let pick = match panel.tab {
        0 => chosen
            .filter(|id| data.choices.contains(&(desk.scope, *id)))
            .map(|id| (desk.scope, id)),
        3 => data.choices.get(index).copied(),
        _ => None,
    };
    let (edit, text) = match (panel.tab, code) {
        (0, Char('n')) if local_owner(desk) && data.observed.is_some() => {
            panel.mode = Mode::Text(Field::New, String::new());
            return Action::Draw;
        }
        (0 | 2, Char('g')) if desk.is_owner() && data.observed.is_some() => {
            let target = if panel.tab == 2 {
                Subject::Team(data.team)
            } else if let Some(u) = user.filter(|u| !u.owner) {
                Subject::User(u.id)
            } else {
                return fail(ui, "请先选择其他成员");
            };
            panel.mode = Mode::Rights(target, [super::Right::Read].into());
            panel.scroll = Default::default();
            return Action::Draw;
        }
        (1, Char('x'))
            if desk.is_owner()
                && let Some(g) = data.observed.as_ref().and_then(|a| a.grants.get(index)) =>
        {
            let who = match g.subject {
                Subject::User(u) => data.name(u),
                Subject::Team(t) => format!("团队 {}", escaped(&desk.scope_path(t))),
            };
            (
                Edit::Revoke(g.id),
                format!(
                    "撤销 {who} 的授权 {}\n范围 {}\n{}\n经此授权转授的权限也可能失效",
                    g.id,
                    g.scope,
                    rights_text(&g.rights)
                ),
            )
        }
        (2, Left | Right) if desk.is_owner() && !desk.scopes.is_empty() => {
            let n = desk.scopes.len();
            let pos = desk
                .scopes
                .iter()
                .position(|s| s.id == data.team)
                .unwrap_or_default();
            ui.accounts.team =
                Some(desk.scopes[(pos + if code == Left { n - 1 } else { 1 }) % n].id);
            return Request::send(ui, Edit::Load);
        }
        (2, Char(' '))
            if let Some(id) = chosen
                && data.roster.contains(&id) =>
        {
            panel.outgoing = Some(id);
            return Action::Draw;
        }
        (2, Char('+' | '-') | Enter) if let Some(id) = chosen => {
            let old = match code {
                Char('-') => Some(id),
                Enter => panel.outgoing,
                _ => None,
            };
            let new = (code != Char('-')).then_some(id);
            if old.is_some_and(|id| !data.roster.contains(&id))
                || new.is_some_and(|id| data.roster.contains(&id))
                || (code == Enter && old.is_none())
            {
                return fail(ui, "请核对名册，交接前用空格标记一名现任成员，再选择新成员");
            }
            let changes = data
                .team_grants
                .iter()
                .map(|g| {
                    format!(
                        "{}  {}",
                        escaped(&desk.scope_path(g.scope)),
                        rights_text(&g.rights)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let name = |id: Option<Id>| {
                id.map_or_else(|| "无".into(), |id| format!("{} {id}", data.name(id)))
            };
            (
                Edit::Roster {
                    remove: old,
                    add: new,
                },
                format!(
                    "团队 {} {}\n退出 {}\n加入 {}\n团队授权涉及以下范围\n{changes}\n退出者经本团队获得和转授的权限会失效，独立授权保留",
                    escaped(&desk.scope_path(data.team)),
                    data.team,
                    name(old),
                    name(new)
                ),
            )
        }
        (0 | 3, Enter | Char('f'))
            if local_owner(desk)
                && let Some((scope, id)) = pick =>
        {
            let (edit, action) = if code == Char('f') {
                (
                    Edit::Issue(scope, id),
                    "签发可重复使用的登录文件，持有人能以该账号登录，须妥善保管",
                )
            } else {
                (Edit::Switch(scope, id), "本窗口切换账号，使用临时成员会话")
            };
            (
                edit,
                format!(
                    "{action}\n{}  {id}\n范围 {}  {scope}",
                    data.name(id),
                    escaped(&desk.scope_path(scope))
                ),
            )
        }
        (4, Char('x')) if let Some(s) = data.sessions.get(index) => (
            Edit::Close(s.user, s.id),
            format!(
                "撤销 {} 的会话 {}\n保留账号及项目授权",
                data.name(s.user),
                s.id
            ),
        ),
        (5, Enter) => {
            let cap = AgentCapability::ALL[index];
            if !inspect::authorized(desk, cap) {
                return fail(ui, "当前身份缺少此项范围权限，按 i 查看");
            }
            let Some(flag) = desk.agent_access().enabled(cap) else {
                return fail(ui, "无法读取本机权限");
            };
            (
                Edit::Capability(cap, !flag),
                format!(
                    "{}本范围本机 Agent 设置「{}」\n不改变项目授权，不会立即发送消息",
                    if flag { "关闭" } else { "开启" },
                    CAPS[index]
                ),
            )
        }
        (6, Enter) if index == 4 && local_owner(desk) => {
            let edit = match data.prefs.edit(4, String::new()) {
                Ok(e) => e,
                Err(e) => return fail(ui, e),
            };
            (
                Edit::Preference(edit),
                format!(
                    "{}启动时选择账号\n仅本机此库，与桌面端共用。此选项不提供访问控制",
                    if data.prefs.field(4) == "开" {
                        "关闭"
                    } else {
                        "开启"
                    }
                ),
            )
        }
        (6, Enter) if index < 6 => {
            let index = if index == 4 { 5 } else { index };
            panel.mode = Mode::Text(
                Field::Profile(index),
                if matches!(index, 3 | 5) {
                    String::new()
                } else {
                    data.prefs.field(index)
                },
            );
            return Action::Draw;
        }
        _ => {
            super::super::super::workbench::move_cursor(&mut panel.index, count, code);
            return Action::Draw;
        }
    };
    confirm(ui, edit, text)
}
fn fail(ui: &mut Ui, msg: impl ToString) -> Action {
    ui.error = Some(msg.to_string());
    Action::Draw
}
