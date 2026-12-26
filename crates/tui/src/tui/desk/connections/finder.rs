//! Search setting names, program names and model labels. Neither endpoints,
//! chat messages nor profile contents are indexed. Enter only navigates.
use super::*;
use ratatui::{
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    text::Span,
};

const ITEMS: &[(char, &str, &str)] = &[
    (
        '9',
        "外观与侧栏",
        "主题 深色 浅色 配色 夜间 亮色 跟随系统 theme appearance sidebar",
    ),
    (
        '8',
        "日程与排期时段",
        "周历 日历 偏好 休息 工作时间 并行 推荐 空档 安排 schedule calendar hours",
    ),
    ('9', "会话 · 发送消息与换行", "回车 ctrl enter shift send"),
    (
        '9',
        "会话 · 展开工具调用",
        "自动 显示 折叠 默认 命令 结果 tool calls expand",
    ),
    (
        '9',
        "会话 · 上下文侧栏",
        "右侧 工作 显示 context panel sidebar",
    ),
    (
        '9',
        "设置继承与覆盖",
        "设备 用户 工作区 范围 此会话 恢复 默认值 scope vault user device override chat",
    ),
    (
        '0',
        "模型与连接 · 全部程序与独立终端",
        "agent 接入 配置 自定义 shell-agents.toml tui cli acp pi json text",
    ),
    (
        'o',
        "模型与连接 · OpenCode",
        "已有配置 登录 供应商 服务 默认模型 添加 删除 编辑 测试连接 重新检测 local endpoint 本机服务 本地模型",
    ),
    (
        'c',
        "模型与连接 · Codex",
        "已有配置 登录 供应商 服务 默认模型 添加 删除 编辑 测试连接 重新检测 local endpoint 本机服务 本地模型 openai gpt",
    ),
    (
        '6',
        "Agent 能力与权限",
        "工具审批 外发 消息 附件 附上工作 起草 计划 草稿 请求 隐私 permission privacy tools",
    ),
    (
        'i',
        "查看我的范围权限",
        "用户 权限明细 可用 读取 采纳 工作 计划 已授权",
    ),
    ('2', "范围授权与来源", "委托 撤销 管理 撤权 grant revoke"),
    (
        'Y',
        "数据与恢复",
        "存档 个人 留存 回执 核对 草稿 活动 待确认 断线 history receipts recovery",
    ),
    ('?', "键盘快捷键", "热键 键位 按键 shortcut key"),
    ('1', "成员管理", "创建 账号 用户 user"),
    ('3', "团队授权与交接", "退出 加入 名册 成员 team"),
    ('4', "切换账号", "登录文件 签发 用户 login"),
    ('5', "成员会话管理", "撤销 登录文件"),
    (
        '7',
        "个人资料与启动偏好",
        "头像 照片 名称 简介 职位 账号 profile",
    ),
];

enum Hit {
    Setting(char),
    Row(usize, usize),
}

pub(in crate::tui::desk) fn finder(ui: &mut Ui) -> Action {
    let mut p = Panel::new(&ui.desk);
    p.finder = true;
    let load = if ui.offline.is_some() {
        Action::Draw
    } else {
        p.send(Op::Discover)
    };
    ui.connections.0 = Some(p);
    load
}

impl Panel {
    fn matches(&self) -> Vec<(String, Hit)> {
        let query = self.filter.trim().replace('+', " ").to_lowercase();
        let words = query.split_whitespace().collect::<Vec<_>>();
        let accepts = |text: &str| words.iter().all(|w| text.contains(w));
        let mut hits = ITEMS
            .iter()
            .filter_map(|(code, label, tags)| {
                let text = format!("{label} {tags}").to_lowercase();
                let key = *code == '?'
                    && render::HELP
                        .lines()
                        .any(|line| accepts(&line.replace('+', " ").to_lowercase()));
                (accepts(&text) || key).then_some((label.to_string(), Hit::Setting(*code)))
            })
            .collect::<Vec<_>>();
        if !words.is_empty() {
            for (index, program) in self.data.programs.iter().enumerate() {
                let label = format!("{}  ·  {}", program.name, program.protocol);
                if accepts(&label.to_lowercase()) {
                    hits.push((label, Hit::Row(0, index + 1)));
                }
            }
            for (index, p) in self.data.providers.iter().enumerate() {
                let agent = AGENTS[index];
                for (i, s) in p.stored.services.iter().enumerate() {
                    let label = format!("{agent}  ·  {}  ·  {}", s.name, s.model);
                    if accepts(&label.to_lowercase()) {
                        hits.push((label, Hit::Row(index + 1, i)));
                    }
                }
                if !self.target.personal {
                    continue;
                }
                let skip = p.stored.services.len()
                    + usize::from(p.profile.is_some())
                    + usize::from(
                        p.stored
                            .preferred
                            .as_ref()
                            .is_some_and(|label| !p.existing.contains(label)),
                    );
                for (i, existing) in p.existing.iter().enumerate() {
                    let model = existing
                        .split_once(" · http")
                        .map_or(existing.as_str(), |(model, _)| model);
                    let label = format!("{agent}  ·  {model}");
                    if accepts(&label.to_lowercase()) {
                        hits.push((label, Hit::Row(index + 1, i + skip)));
                    }
                }
            }
            hits.sort_by_key(|(label, _)| !label.to_lowercase().contains(&query));
        }
        hits
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let p = ui.connections.0.as_mut().unwrap();
    let key = if let Event::Key(key) = &event {
        Some(key.code)
    } else {
        None
    };
    match key {
        Some(Esc) => ui.connections.0 = None,
        Some(Enter) => {
            let Some((_, hit)) = p.matches().into_iter().nth(p.row) else {
                return Action::Draw;
            };
            let (tab, index) = match hit {
                Hit::Setting('0') => (0, None),
                Hit::Setting('o') => (1, None),
                Hit::Setting('c') => (2, None),
                Hit::Row(tab, index) => (tab, Some(index)),
                Hit::Setting(code) => {
                    ui.connections.0 = None;
                    return accounts::find(ui, Char(code));
                }
            };
            p.finder = false;
            p.change_tab(tab, &ui.desk);
            if let Some(index) = index {
                p.row = index;
            }
        }
        Some(Up) => p.row = p.row.saturating_sub(1),
        Some(Down) => p.row = (p.row + 1).min(p.matches().len().saturating_sub(1)),
        Some(PageUp) => p.row = p.row.saturating_sub(8),
        Some(PageDown) => p.row = (p.row + 8).min(p.matches().len().saturating_sub(1)),
        _ => {
            if let Err(e) = editor::append(&mut p.filter, &event) {
                ui.error = Some(e.to_string());
            }
            p.row = 0;
        }
    }
    Action::Draw
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let p = ui.connections.0.as_ref().unwrap();
    let hits = p.matches();
    let [top, query, body, notice, hint] =
        Layout::vertical([Length(1), Length(1), Min(1), Length(1), Length(1)]).areas(frame.area());
    frame.render_widget(
        Span::styled(
            " 搜索设置  ·  仅检索本机设置项、程序名、服务和模型名",
            theme.title(),
        ),
        top,
    );
    frame.render_widget(
        Span::styled(format!(" › {}▎", escaped(&p.filter)), theme.accent()),
        query,
    );
    let offset = (p.row + 1).saturating_sub(usize::from(body.height));
    if hits.is_empty() {
        frame.render_widget(
            Span::styled(" 没有匹配项，可搜索“模型”“权限”“换行”", theme.muted()),
            body,
        );
    }
    for (line, (i, (label, _))) in body.rows().zip(hits.iter().enumerate().skip(offset)) {
        frame.render_widget(
            Span::styled(
                format!("   {}", escaped(label)),
                if i == p.row {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            line,
        );
    }
    if let Some(e) = ui
        .error
        .as_ref()
        .or(ui.offline.as_ref())
        .or(p.data.program_error.as_ref())
    {
        frame.render_widget(Span::styled(escaped(e), theme.warning()), notice);
    } else if ui.busy {
        frame.render_widget(Span::styled(" 正在读取本机设置…", theme.muted()), notice);
    }
    frame.render_widget(
        Span::styled(
            " ↑↓ 选择   Enter 定位   Ctrl+U 清空   Esc 返回",
            theme.accent(),
        ),
        hint,
    );
}
