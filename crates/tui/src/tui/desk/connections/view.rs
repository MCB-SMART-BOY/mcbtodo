use super::*;
use ratatui::{
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

fn program(p: &AgentProgram) -> String {
    format!(
        "程序  {}  ·  协议 {}\n路径  {}",
        escaped(&p.name),
        escaped(&p.protocol),
        escaped(&p.program.to_string_lossy())
    )
}

impl Panel {
    pub(super) fn description(&self, op: &Op) -> String {
        let agent = self.agent();
        let previous = self
            .provider()
            .filter(|p| self.target.personal || p.stored.preferred.is_none())
            .and_then(|p| p.stored.default_name())
            .map_or_else(|| "无".to_owned(), escaped);
        match op {
            Op::Discover => String::new(),
            Op::Discard => "放弃未保存的本机服务修改？\n已保存的服务和当前连接不变。".into(),
            Op::Terminal(p) => format!(
                "打开独立终端\n{}\n\n以当前系统账号运行，可使用本机权限和个人登录，可能联网、计费。\n不会传入提问、附件或工作信息。退出后返回此页。",
                program(p)
            ),
            Op::Select(p, choice) => {
                let Some(p) = p else {
                    return "切回本机记录\n关闭当前会话的程序连接，保留未发送文字。".into();
                };
                let model = match choice {
                    AgentSelection::Existing { label, .. } => format!(
                        "已有配置  {}\n可能使用个人登录并联网、计费。",
                        escaped(label)
                    ),
                    AgentSelection::Service {
                        endpoint, model, ..
                    }
                    | AgentSelection::Once {
                        url: endpoint,
                        model,
                        ..
                    } => {
                        format!(
                            "本机地址  {}\n模型 ID  {}",
                            escaped(endpoint),
                            escaped(model)
                        )
                    }
                    _ => "使用原程序的设置。请另行核实上游服务和费用。".into(),
                };
                let warning = if self.editor.as_ref().is_some_and(Editor::unsaved) {
                    "\n确认后将关闭表单、放弃未保存的修改。要保留服务请先取消，再按 Ctrl+S 保存。"
                } else {
                    ""
                };
                format!(
                    "仅为当前会话选择接收方\n{}\n{model}\n\n不会保存服务、修改默认项或发送问题。请重新核对要交付的材料。{warning}",
                    program(p)
                )
            }
            Op::Delete(s) => format!(
                "删除 {agent} 本机服务  {}\n地址  {}\n模型  {}\n当前默认  {previous}\n\n正在使用该服务的会话需要重新选择连接。",
                escaped(&s.name),
                escaped(&s.endpoint),
                escaped(&s.model)
            ),
            Op::Save(old, fields) => {
                let change = old.as_ref().map_or_else(
                    || "新增本机服务".into(),
                    |s| {
                        let impact = if s.endpoint != fields.endpoint() {
                            "\n地址变化会使原有连接失效，请在相关会话中重新选择。"
                        } else {
                            ""
                        };
                        format!(
                            "修改本机服务  {}\n原地址  {}\n原模型  {}{impact}",
                            escaped(&s.name),
                            escaped(&s.endpoint),
                            escaped(&s.model)
                        )
                    },
                );
                let default = if fields.default {
                    "将本服务设为默认"
                } else if old.as_ref().is_some_and(|s| s.default) {
                    "取消本服务默认"
                } else {
                    "保留当前默认项"
                };
                format!(
                    "{agent}  ·  {change}\n\n名称  {}\n地址  {}\n模型  {}\n当前默认  {previous}\n{default}\n保存在本机，不会切换会话或修改原程序配置。",
                    escaped(&fields.name),
                    escaped(fields.endpoint()),
                    escaped(&fields.model)
                )
            }
            Op::Preferred { label, clear } => {
                let change = if *clear {
                    "清除默认项"
                } else {
                    "设为默认连接"
                };
                format!(
                    "{agent}  ·  {change}\n已有配置  {}\n当前默认  {previous}\n当前会话不变，原程序配置不变。",
                    escaped(label)
                )
            }
            Op::Probe { url, existing } => {
                let source = existing
                    .as_deref()
                    .map(|label| format!("\n已有配置  {}", escaped(label)))
                    .unwrap_or_default();
                match url {
                    Some(url) => format!(
                        "{agent}  ·  测试连接{source}\n只向本机回环地址请求模型列表\nGET {}/models\n不发送登录信息或提问。",
                        escaped(url.trim_end_matches('/'))
                    ),
                    None => format!(
                        "{agent}  ·  核对已有配置{source}\n只核对本机配置，无法验证远程服务的可用性。"
                    ),
                }
            }
        }
    }

    fn hint(&self) -> &'static str {
        if self.review.is_some() {
            "↑↓ / PgDn 核对全部内容   y 确认   n / Esc 取消"
        } else if self.editor.is_some() {
            "Tab 换字段   Ctrl+U 清空   Ctrl+T 测试   ↑↓ Enter 选模型   Ctrl+D 默认\nCtrl+S 保存   Ctrl+G / Ctrl+Enter 仅当前会话使用   Esc 返回"
        } else if self.searching {
            "Enter 保留筛选   Ctrl+U 清空   Esc 取消筛选"
        } else if self.tab == 0 {
            "Tab 换页   / 筛选   ↑↓ 移动   Enter 配置、选择或打开终端   r 重新检测   Esc 返回"
        } else {
            "Enter 仅当前会话使用   n 新增   e 编辑   x 删除   d 设置或清除默认   t 测试\nTab 换页   / 筛选   r 重新检测   Esc 返回"
        }
    }

    fn status(&self) -> String {
        if let Some(provider) = self.provider() {
            let original = provider
                .original
                .as_ref()
                .map(|s| format!("原程序默认  {}", escaped(s)));
            let mut lines = vec![format!(
                "本机服务 {}/8  ·  默认连接  {}",
                provider.stored.services.len(),
                provider
                    .stored
                    .default_name()
                    .filter(|_| self.target.personal || provider.stored.preferred.is_none())
                    .map_or("无".into(), escaped)
            )];
            lines.extend(
                provider
                    .storage_error
                    .iter()
                    .chain(&provider.program_error)
                    .chain(&provider.login_error)
                    .map(|s| escaped(s)),
            );
            if let Some(s) = original {
                lines.push(s);
            }
            if provider.login_error.is_some() && self.target.personal {
                lines.push("请在原程序中登录、选择模型后按 r 重新检测。".into());
            }
            lines.join("\n")
        } else {
            let mut info = self.data.program_error.as_deref().map_or_else(
                || {
                    format!(
                        "已检测 {} 个程序  ·  原生协议使用模型设置，独立终端仅供本人操作。",
                        self.data.programs.len()
                    )
                },
                escaped,
            );
            info.push_str("\n在 ~/.config/mcbtodo/shell-agents.toml 配置程序，目录 0700、文件 0600。\n用 mcbtodo agents --templates 核对模板。程序登录和授权在原程序中完成。");
            info
        }
    }

    fn list(&self, frame: &mut Frame<'_>, area: Rect, desk: &Desk, theme: Theme) {
        let rows = self.rows();
        let [list, info] =
            Layout::vertical([Min(2), Length(if area.height > 10 { 5 } else { 2 })]).areas(area);
        let panel = theme.panel(format!(
            " {} · {} / {}  ",
            if self.tab == 0 {
                "全部程序"
            } else {
                "模型与连接"
            },
            (self.row + 1).min(rows.len()),
            rows.len()
        ));
        let space = panel.inner(list);
        frame.render_widget(panel, list);
        if rows.is_empty() {
            frame.render_widget(
                Span::styled(
                    if self.filter.is_empty() {
                        "  暂无连接。按 n 添加本机服务，或按 r 重新检测。"
                    } else {
                        "  没有匹配项。按 Esc 清除筛选。"
                    },
                    theme.muted(),
                ),
                space,
            );
        }
        let skip = (self.row + 1).saturating_sub(usize::from(space.height));
        for (i, row) in rows
            .iter()
            .enumerate()
            .skip(skip)
            .take(usize::from(space.height))
        {
            let current = if self.active(desk, *row) {
                "使用中 "
            } else {
                ""
            };
            let default = if self.default(*row) { "默认 " } else { "" };
            let line = format!(
                " {} {current}{default}{}",
                if i == self.row { "›" } else { " " },
                escaped(&row.title())
            );
            let style = if i == self.row {
                theme.selected()
            } else if matches!(row, Row::Stale(_)) {
                theme.warning()
            } else {
                theme.secondary()
            };
            frame.render_widget(
                Span::styled(line, style),
                Rect::new(space.x, space.y + (i - skip) as u16, space.width, 1),
            );
        }
        frame.render_widget(
            Paragraph::new(self.status())
                .wrap(Wrap { trim: false })
                .style(theme.secondary()),
            info,
        );
    }
}

fn editor(frame: &mut Frame<'_>, area: Rect, editor: &Editor, theme: Theme) {
    let [fields, example, list] = Layout::vertical([Length(4), Length(1), Min(0)]).areas(area);
    for (i, (label, value)) in [
        ("名称", &editor.fields.name),
        ("地址", &editor.fields.url),
        ("模型", &editor.fields.model),
    ]
    .into_iter()
    .enumerate()
    {
        if i >= usize::from(fields.height) {
            break;
        }
        let active = editor.field == i;
        let line = format!(
            "  {label}  {}{}",
            escaped(value),
            if active { "▎" } else { "" }
        );
        let offset = Line::raw(&line)
            .width()
            .saturating_sub(usize::from(area.width)) as u16;
        frame.render_widget(
            Paragraph::new(line).scroll((0, offset)).style(if active {
                theme.selected()
            } else {
                theme.secondary()
            }),
            Rect::new(fields.x, fields.y + i as u16, fields.width, 1),
        );
    }
    if fields.height >= 4 {
        frame.render_widget(
            Span::styled(
                if editor.fields.default {
                    "  [✓] 保存时设为默认"
                } else {
                    "  [ ] 保存时设为默认"
                },
                theme.accent(),
            ),
            Rect::new(fields.x, fields.y + 3, fields.width, 1),
        );
    }
    frame.render_widget(
        Span::styled(
            "  例 http://127.0.0.1:1234/v1  ·  只填本机回环地址，无需密钥",
            theme.muted(),
        ),
        example,
    );
    let panel = theme.panel(" 本机模型列表 ");
    let space = panel.inner(list);
    frame.render_widget(panel, list);
    if editor.models.is_empty() {
        frame.render_widget(
            Span::styled(
                "  可手动填写模型 ID，或按 Ctrl+T 请求模型列表。",
                theme.muted(),
            ),
            space,
        );
    }
    let skip = (editor.selected.unwrap_or(0) + 1).saturating_sub(usize::from(space.height));
    for (i, model) in editor
        .models
        .iter()
        .enumerate()
        .skip(skip)
        .take(usize::from(space.height))
    {
        frame.render_widget(
            Span::styled(
                format!("  {}", escaped(model)),
                if Some(i) == editor.selected {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            Rect::new(space.x, space.y + (i - skip) as u16, space.width, 1),
        );
    }
}

pub(in crate::tui::desk) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(p) = &ui.connections.0 else { return };
    let area = frame.area();
    if p.target != Target::current(&ui.desk) {
        frame.render_widget(
            Span::styled(
                "账号、范围或会话已变化，请返回后重新打开连接设置",
                theme.warning(),
            ),
            area,
        );
        return;
    }
    if p.finder {
        return finder::draw(frame, ui, theme);
    }
    let roomy = area.height >= 15;
    let [top, tabs, filter, body, notice, hint] = Layout::vertical([
        Length(1),
        Length(1),
        Length(u16::from(p.searching || !p.filter.is_empty())),
        Min(1),
        Length(if roomy { 2 } else { 1 }),
        Length(if roomy { 2 } else { 1 }),
    ])
    .areas(area);
    let model = ui
        .desk
        .active_model()
        .filter(|(_, personal)| !*personal || p.target.personal)
        .map(|(label, _)| format!("  ·  {}", escaped(label)))
        .unwrap_or_default();
    frame.render_widget(
        Span::styled(
            format!(
                " 模型与连接  /  {}  ·  当前会话 {}{model}",
                escaped(ui.desk.user_name()),
                escaped(ui.desk.agent_name())
            ),
            theme.title(),
        ),
        top,
    );
    frame.render_widget(
        Line::from(
            [" 1 全部程序 ", " 2 OpenCode ", " 3 Codex "]
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    Span::styled(
                        title,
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
    frame.render_widget(
        Span::styled(
            format!(
                " 筛选  {}{}",
                escaped(&p.filter),
                if p.searching { "▎" } else { "" }
            ),
            theme.accent(),
        ),
        filter,
    );
    if let Some(review) = &p.review {
        review
            .scroll
            .draw(frame, body, " 请核对 ", &review.text, theme);
    } else if let Some(form) = &p.editor {
        editor(frame, body, form, theme);
    } else {
        p.list(frame, body, &ui.desk, theme);
    }
    let (message, style) = if ui.busy {
        ("正在处理本机连接…".into(), theme.accent())
    } else if ui.offline.is_some() {
        (
            "工作区已断开，请按 F5 重连并核对设置".into(),
            theme.warning(),
        )
    } else if let Some(e) = &ui.error {
        (escaped(e), theme.warning())
    } else if let Some(e) = &p.data.invalid {
        (format!("当前连接需重选 · {}", escaped(e)), theme.warning())
    } else {
        (p.notice.clone(), theme.accent())
    };
    frame.render_widget(
        Paragraph::new(message)
            .style(style)
            .wrap(Wrap { trim: false }),
        notice,
    );
    frame.render_widget(
        Paragraph::new(p.hint())
            .style(theme.muted())
            .wrap(Wrap { trim: false }),
        hint,
    );
}
