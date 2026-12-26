//! Read-only details reflect the current authenticated window. Never derive
//! effective rights from the visible grants: a session can narrow them.
use super::*;

pub(super) enum Info {
    Rights,
    Recovery(bool),
    Keys,
}

pub(super) fn authorized(desk: &Desk, cap: AgentCapability) -> bool {
    match cap {
        AgentCapability::Draft => desk.can_draft(),
        AgentCapability::Tools => desk.has_right(Right::Tool),
        _ => true,
    }
}

impl Info {
    pub(super) fn content(&self, ui: &Ui) -> (&'static str, String, &'static str) {
        match self {
            Self::Rights => (
                " 我的范围权限与授权来源 ",
                rights(ui),
                "↑↓ / PgDn 滚动   Esc 返回",
            ),
            Self::Keys => (" 快捷键 ", render::HELP.into(), "↑↓ / PgDn 滚动   Esc 返回"),
            Self::Recovery(expanded) => (
                " 数据与恢复 ",
                recovery(ui, *expanded),
                "d 展开或收起草稿清单   Enter 查看活动   Esc 返回",
            ),
        }
    }
}

fn rights(ui: &Ui) -> String {
    let desk = &ui.desk;
    let origin = if ui.offline.is_some() {
        "离线 · 待核实"
    } else if local_owner(desk) {
        "本机管理凭据"
    } else if desk.is_owner() {
        "管理会话"
    } else {
        "普通会话 · 范围授权"
    };
    let mut lines = vec![
        format!("{}  ·  {origin}", escaped(desk.user_name())),
        format!("范围  {}  {}", escaped(&desk.scope_label()), desk.scope),
    ];
    for right in Right::ALL {
        let label = match right {
            Right::Read => "查看工作",
            Right::Notes => "读取范围说明",
            Right::Draft => "草拟共享计划",
            Right::Decide => "调整、采纳与撤回计划",
            Right::Write => "直接编辑工作",
            Right::Delegate => "委托已有权限",
            Right::Tool => "批准 Agent 工具",
            Right::Manage => "管理工作区",
            Right::Citations => "查看本范围收录的引用目录（目标另需授权）",
        };
        let status = if ui.offline.is_some() {
            "待核实"
        } else if desk.has_right(right) {
            "已授权"
        } else {
            "未授权"
        };
        lines.push(format!("  {status}   {label}"));
    }
    let access = desk.agent_access();
    lines.push("\n本机 Agent 限制  ·  对此身份在本范围的所有会话生效".into());
    if access.enabled(AgentCapability::Send).is_none() {
        lines.push("无法读取本机设置，外发已停止。".into());
    }
    if !access.send {
        lines.push("先允许向 Agent 发送消息，才能附上工作或接收工具请求。".into());
    }
    if !access.focus {
        lines.push("只有明确附上工作时才能将建议保存为共享计划草稿。".into());
    }
    if desk.active_model().is_some_and(|(_, personal)| personal) {
        lines.push("当前会话使用个人配置，工具请求不可用。".into());
    } else {
        lines.push("工具请求还需要本机模型或支持审批的 ACP，并且每次都要核对。".into());
    }
    lines.push("关闭外发无法撤回已发送内容。独立终端使用系统账号权限。".into());
    lines.push("\n当前范围的授权来源".into());
    let Some(data) = ui
        .accounts
        .data
        .as_ref()
        .filter(|d| d.current(desk) && ui.offline.is_none())
    else {
        lines.push("列表待核实，请返回后重读。".into());
        return lines.join("\n");
    };
    if let Some(snapshot) = &data.observed {
        if snapshot.grants.is_empty() {
            lines.push("没有可列出的授权。".into());
        }
        for grant in &snapshot.grants {
            let target = view::subject(data, desk, grant.subject);
            let via = grant.parent.map_or_else(
                || "直接授权".into(),
                |parent| format!("经授权 {parent} 转授"),
            );
            lines.push(format!(
                "\n{}  ·  {via}\n{} → {target}\n权限  {}",
                grant.id,
                data.name(grant.issuer),
                rights_text(&grant.rights)
            ));
            if let Subject::Team(team) = grant.subject {
                if let Some(members) = snapshot.rosters.get(&team) {
                    lines.push(format!(
                        "直接成员  {}",
                        members
                            .iter()
                            .map(|id| data.name(*id))
                            .collect::<Vec<_>>()
                            .join("、")
                    ));
                } else if !desk.is_owner() {
                    lines.push("通过此团队取得授权，名册仅对管理者可见。".into());
                }
            }
        }
    }
    lines.join("\n")
}

fn recovery(ui: &Ui, expanded: bool) -> String {
    let desk = &ui.desk;
    let chats = desk.conversations();
    let mut lines = vec![
        format!(
            "{}  ·  {}",
            escaped(desk.user_name()),
            items::code(desk.user_id())
        ),
        format!(
            "当前范围已载入 {} 个会话、{} 条消息。会话与共享执行分开保存。",
            chats.len(),
            chats.iter().map(|c| c.count).sum::<usize>()
        ),
        if ui.offline.is_some() {
            "工作区连接中断，请先重连。".into()
        } else {
            match desk.write_status() {
                WriteStatus::Ready => "当前没有待确认的工作区写入。".into(),
                WriteStatus::Pending(p) => format!("工作区写入回执待确认  {}", p.id()),
                WriteStatus::SavedAwaitingRefresh => "写入已保存，仍需刷新。".into(),
            }
        },
    ];
    for notice in [desk.write_notice(), desk.conversation_warning()]
        .into_iter()
        .flatten()
    {
        lines.push(escaped(notice));
    }
    let mut labels = ui
        .drafts
        .iter()
        .filter(|((user, _, _), draft)| *user == desk.user_id() && !draft.text.is_empty())
        .map(|((_, scope, chat), _)| {
            format!(
                "范围 {}  ·  会话 {}",
                items::code(*scope),
                items::code(*chat)
            )
        })
        .collect::<Vec<_>>();
    labels.sort();
    if ui.composer.as_ref().is_some_and(|c| !c.text.is_empty()) {
        labels.push("当前输入框".into());
    }
    if ui.library.unsaved() {
        labels.push("手账或目录中的文档草稿组".into());
    }
    if ui.connections.unsaved() {
        labels.push("本机服务修改".into());
    }
    lines.push(format!("\n本窗口未提交的输入  ·  {} 组", labels.len()));
    if expanded {
        lines.extend(labels);
    }
    lines.push("草稿仅保存在当前窗口。查看活动不会重发请求。".into());
    lines.join("\n")
}
