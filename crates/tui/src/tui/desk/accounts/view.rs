use super::*;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::Paragraph,
};

pub(super) const PROFILE: [&str; 6] = [
    "显示名称 · 32 字",
    "职位 · 48 字",
    "个人简介 · 120 字",
    "文字头像 · 1–8",
    "启动时选择账号",
    "导入照片 · PNG/JPEG 路径",
];
pub(super) fn subject(data: &Data, desk: &Desk, s: Subject) -> String {
    match s {
        Subject::User(u) => data.name(u),
        Subject::Team(t) => format!("团队 {} {}", escaped(&desk.scope_path(t)), items::code(t)),
    }
}
impl Panel {
    fn title(&self, desk: &Desk) -> String {
        let title = if self.starting {
            "启动时选择账号"
        } else {
            "账号与设置"
        };
        let display = self
            .data
            .as_ref()
            .map(|d| d.prefs.display())
            .unwrap_or_default();
        format!(
            " {title}    {} {}   ·   {}    {}",
            if display.is_empty() {
                escaped(desk.user_name())
            } else {
                format!("{} ({})", escaped(display), escaped(desk.user_name()))
            },
            items::code(desk.user_id()),
            escaped(&desk.scope_label()),
            if self.return_allowed && !desk.is_owner() {
                "o 返回本机库主"
            } else {
                ""
            }
        )
    }
    pub(super) fn lines(&self, desk: &Desk) -> Vec<String> {
        let Some(data) = &self.data else {
            return vec![];
        };
        let a = data.observed.as_ref();
        let users = a.map_or(&[][..], |a| a.users.as_slice());
        match self.tab {
            0 => users
                .iter()
                .map(|u| {
                    let rights: Rights = a
                        .into_iter()
                        .flat_map(|a| {
                            a.grants
                                .iter()
                                .filter(|g| !g.revoked && a.covers_user(g, u.id))
                                .flat_map(|g| g.rights.iter().copied())
                        })
                        .collect();
                    format!(
                        "{}    {}",
                        data.name(u.id),
                        if u.owner {
                            "本机库主".into()
                        } else if rights.is_empty() {
                            "未授权".into()
                        } else {
                            rights_text(&rights)
                        }
                    )
                })
                .collect(),
            1 => a
                .into_iter()
                .flat_map(|a| a.grants.iter())
                .map(|g| {
                    format!(
                        "{}   {}   {}",
                        items::code(g.id),
                        subject(data, desk, g.subject),
                        rights_text(&g.rights)
                    )
                })
                .collect(),
            2 => users
                .iter()
                .map(|u| {
                    format!(
                        "{} {} {}",
                        if data.roster.contains(&u.id) {
                            "●"
                        } else {
                            "○"
                        },
                        data.name(u.id),
                        if Some(u.id) == self.outgoing {
                            "待交接"
                        } else {
                            ""
                        }
                    )
                })
                .collect(),
            3 => data
                .choices
                .iter()
                .map(|(scope, id)| {
                    format!(
                        "{}    {} {}",
                        data.name(*id),
                        escaped(&desk.scope_path(*scope)),
                        items::code(*scope)
                    )
                })
                .collect(),
            4 => data
                .sessions
                .iter()
                .map(|s| format!("{}    会话 {}", data.name(s.user), s.id))
                .collect(),
            5 => {
                let caps = desk.agent_access();
                AgentCapability::ALL
                    .iter()
                    .zip(CAPS)
                    .zip([caps.send, caps.focus, caps.draft, caps.tools])
                    .map(|((cap, name), on)| {
                        if !inspect::authorized(desk, *cap) {
                            return format!("{name}   未授权     按 i 查看范围权限");
                        }
                        format!(
                            "{name}   本机 {}    实际 {}",
                            match caps.enabled(*cap) {
                                Some(true) => "开",
                                Some(false) => "关",
                                None => "未知",
                            },
                            if on { "可用" } else { "受限" }
                        )
                    })
                    .collect()
            }
            _ => PROFILE
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != 4 || local_owner(desk))
                .map(|(i, name)| format!("{name}    {}", escaped(&data.prefs.field(i))))
                .collect(),
        }
    }
}
pub(in crate::tui::desk) fn draw(f: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let desk = &ui.desk;
    let p = &ui.accounts;
    let big = area.height >= 11;
    let [top, tabs, extra, body, notice, hint] = Layout::vertical([
        Length(1),
        Length(1),
        Length(if big && p.tab == 2 { 2 } else { 0 }),
        Min(1),
        Length(if big { 2 } else { 1 }),
        Length(1),
    ])
    .areas(area);
    f.render_widget(Span::styled(p.title(desk), theme.title()), top);
    if area.width < 104 {
        f.render_widget(
            Span::styled(
                format!(" {}  ·  Tab 换页 · 8 日程 · 9 偏好 · 0 连接", TABS[p.tab]),
                theme.accent(),
            ),
            tabs,
        );
    } else {
        f.render_widget(
            Line::from(
                TABS.iter()
                    .chain(["日程", "偏好", "连接"].iter())
                    .enumerate()
                    .map(|(i, t)| {
                        Span::styled(
                            format!(" {} {} ", (i + 1) % 10, t),
                            if i == p.tab {
                                theme.selected()
                            } else {
                                theme.muted()
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
            ),
            tabs,
        );
    }
    if p.tab == 2
        && let Some(data) = &p.data
    {
        let names = data
            .team_grants
            .iter()
            .map(|g| {
                format!(
                    "{} ({})",
                    escaped(&desk.scope_path(g.scope)),
                    rights_text(&g.rights)
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        f.render_widget(
            Paragraph::new(format!(
                " 团队  {}  {}   ← → 切换团队\n 授权项目  {}",
                escaped(&desk.scope_path(data.team)),
                items::code(data.team),
                names
            ))
            .style(theme.accent()),
            extra,
        );
    }
    let help = match &p.mode {
        Mode::Browse => {
            let rows = p.lines(desk);
            let start = p
                .index
                .saturating_sub(usize::from(body.height) / 2)
                .min(rows.len().saturating_sub(usize::from(body.height)));
            if rows.is_empty() {
                f.render_widget(
                    Span::styled(
                        if ui.busy {
                            " 正在读取…"
                        } else {
                            " 当前身份下暂无可用记录"
                        },
                        theme.muted(),
                    ),
                    body,
                );
            }
            for (rect, (i, row)) in body.rows().zip(rows.iter().enumerate().skip(start)) {
                let selected = p.index == i;
                f.render_widget(
                    Span::styled(
                        format!("{} {row}", if selected { "›" } else { " " }),
                        if selected {
                            theme.selected()
                        } else {
                            theme.secondary()
                        },
                    ),
                    rect,
                );
            }
            if p.starting {
                "Enter 选成员   l 登录文件   0 继续使用本机库主   r 重读"
            } else {
                match p.tab {
                    0 if !desk.is_owner() => "i 查看我的权限和来源   Tab 换页   r 重读   Esc 返回",
                    0 if !local_owner(desk) => "g 管理授权   i 权限与来源   r 重读   Esc 返回",
                    0 => "n 创建账号   g 授权   Enter 切换账号   Tab 换页   r 重读   Esc 返回",
                    1 if desk.is_owner() => {
                        "i 查看授权来源   x 撤销所选授权   Tab 换页   r 重读   Esc 返回"
                    }
                    1 => "i 查看授权来源   Tab 换页   r 重读   Esc 返回",
                    2 if !desk.is_owner() => "i 查看团队授权来源   名册仅管理者可见   Esc 返回",
                    2 => "←→ 团队   + 加入   - 移除   Space 标记退出者   Enter 交接   g 团队授权",
                    3 | 4 if !local_owner(desk) => "l 登录文件   i 我的范围权限   Esc 返回",
                    3 => "Enter 切换账号   f 签发登录文件   l 登录文件   o 返回原库主",
                    4 => "x 撤销会话，保留项目授权   r 重读   Esc 返回",
                    5 => "i 我的范围权限   Enter 切换本机限制   8 日程   9 偏好   Esc 返回",
                    _ => "Enter 修改本机资料或启动偏好   r 重读   Esc 返回",
                }
            }
        }
        Mode::Inspect(info) => {
            let (title, text, keys) = info.content(ui);
            p.scroll.draw(f, body, title, &text, theme);
            keys
        }
        Mode::Text(field, value) => {
            let title = match field {
                Field::New => " 创建账号 ",
                Field::Login => " 成员登录文件路径 ",
                Field::Profile(i) => PROFILE[*i],
            };
            let [a, b] = Layout::vertical([Length(1), Min(1)]).areas(body);
            f.render_widget(Span::styled(title, theme.title()), a);
            let text = Line::styled(format!(" › {value}▏"), theme.accent());
            let scroll = text.width().saturating_sub(usize::from(b.width)) as u16;
            f.render_widget(Paragraph::new(text).scroll((0, scroll)), b);
            "Enter 核对   Ctrl+U 清空   Esc 取消"
        }
        Mode::Rights(subject_id, set) => {
            let name = p
                .data
                .as_ref()
                .map(|d| subject(d, desk, *subject_id))
                .unwrap_or_default();
            let mut text = format!("授权给 {name}\n");
            for (i, (r, name)) in Right::ALL.iter().zip(RIGHTS).enumerate() {
                text.push_str(&format!(
                    "{}  [{}]  {}  {}\n",
                    i + 1,
                    if set.contains(r) { "x" } else { " " },
                    name,
                    r
                ));
            }
            text.push_str("引用目录仅限归属范围收录的引用。读取目标需另行授权。");
            p.scroll.draw(f, body, " 选择权限 ", &text, theme);
            "1–9 切换权限   ↑↓ 滚动   Enter 核对   Esc 取消"
        }
        Mode::Confirm(_, text) => {
            p.scroll.draw(f, body, " 核对后再提交 ", text, theme);
            "y 确认   ↑↓ 滚动   Esc 取消"
        }
    };
    let note = if let Some(e) = ui.error.as_ref().or(ui.offline.as_ref()) {
        escaped(e)
    } else if p.data.as_ref().is_some_and(|d| !d.current(desk)) {
        "工作区已变化 · r 重读".into()
    } else if p.notice.is_empty() && matches!(p.mode, Mode::Browse) && !p.starting {
        "Ctrl+F 搜索设置   i 我的权限与授权来源   Y 数据与恢复   ? 快捷键".into()
    } else {
        p.notice.clone()
    };
    f.render_widget(
        Paragraph::new(note)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .style(theme.warning()),
        notice,
    );
    f.render_widget(Span::styled(help, theme.accent()), hint);
}
