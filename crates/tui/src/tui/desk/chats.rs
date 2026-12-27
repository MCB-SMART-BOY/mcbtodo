//! The picker carries typed thread/model choices. Editing a title, browsing
//! archived conversations and switching models never submit the composer.
use super::*;
use crate::tui::daily::escaped;
use crossterm::event::KeyCode::*;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    text::Span,
};
use std::collections::HashSet;

// Same first match as the desktop. A trailing space accepts an argument.
pub(super) fn completion(text: &str) -> Option<&'static str> {
    const COMMANDS: &[&str] = &[
        "/today",
        "/attach",
        "/next",
        "/why",
        "/focus ",
        "/agent ",
        "/agent-tui ",
        "/agent-root",
        "/agent-cli",
        "/ask ",
        "/ask --focus ",
        "/chat-new ",
        "/chat-title ",
        "/switch ",
        "/sessions",
        "/notes",
        "/whoami",
        "/add ",
        "/edit ",
        "/time ",
        "/due ",
        "/done",
        "/undo",
        "/redo",
        "/new",
        "/cancel",
        "/plan",
        "/review",
        "/help",
        "/agent-access",
        "/write-status",
        "/recover",
        "/unschedule",
        "/clear",
        "/scopes",
        "/scope ",
        "/day ",
        "/toggle ",
        "/set ",
    ];
    let prefix = text.trim_start();
    if !prefix.starts_with('/') || prefix.contains(char::is_whitespace) {
        return None;
    }
    COMMANDS
        .iter()
        .copied()
        .find(|&cmd| cmd != prefix && cmd.starts_with(prefix))
}
#[derive(Default)]
pub(super) struct Chats {
    state: Option<Panel>,
    pins: HashSet<Id>,
}
struct Panel {
    mode: Mode,
    query: String,
    index: usize,
}
enum Mode {
    Chats,
    Rename(Id),
    Models(Vec<(String, AgentSelection)>),
    Raw(ReviewViewport),
    Interrupted(ReviewViewport),
    Preview(ReviewViewport),
}
impl Chats {
    pub(super) fn open(&self) -> bool {
        self.state.is_some()
    }
}
fn models(ui: &Ui) -> Result<Mode> {
    let agent = ui.desk.agent_name().to_owned();
    anyhow::ensure!(agent != "local", "请先按 F2 选择支持模型切换的连接");
    let mut choices = vec![];
    for service in ui.desk.services(&agent).unwrap_or_default() {
        choices.push((
            format!("{} · {}", escaped(&service.name), escaped(&service.model)),
            AgentSelection::Service {
                agent: agent.clone(),
                service: service.id,
                endpoint: service.endpoint,
                model: service.model,
            },
        ));
    }
    let local = if ui.desk.is_owner() && ui.desk.session_id().is_none() {
        ui.desk.existing_models(&agent)
    } else {
        Ok(vec![])
    };
    if choices.is_empty()
        && let Err(e) = local
    {
        return Err(e);
    }
    choices.extend(local.unwrap_or_default().into_iter().map(|label| {
        (
            format!("已有配置 · {}", escaped(&label)),
            AgentSelection::Existing {
                agent: agent.clone(),
                label,
            },
        )
    }));
    anyhow::ensure!(!choices.is_empty(), "当前程序没有可切换的模型");
    Ok(Mode::Models(choices))
}
pub(super) fn interrupted(ui: &mut Ui) -> Action {
    ui.chats.state = Some(Panel {
        mode: Mode::Interrupted(Default::default()),
        index: 0,
        query: String::new(),
    });
    Action::Draw
}
pub(super) fn open(ui: &mut Ui, key: KeyCode) -> Action {
    let mode = match key {
        F(1) => Mode::Preview(Default::default()),
        F(3) => Mode::Chats,
        F(4) => Mode::Raw(Default::default()),
        _ => match models(ui) {
            Ok(m) => m,
            Err(e) => {
                ui.error = Some(e.to_string());
                return Action::Draw;
            }
        },
    };
    ui.chats.state = Some(Panel {
        mode,
        index: 0,
        query: String::new(),
    });
    Action::Draw
}
fn rows(ui: &Ui, p: &Panel) -> Vec<(String, DeskAction)> {
    let query = p.query.to_lowercase();
    let mut choices = match &p.mode {
        Mode::Models(models) => models
            .iter()
            .map(|(name, selection)| (name.clone(), DeskAction::Agent(selection.clone())))
            .collect::<Vec<_>>(),
        Mode::Chats => {
            let mut entries = ui.desk.conversations();
            entries.sort_by_key(|c| !ui.chats.pins.contains(&c.id));
            entries
                .into_iter()
                .map(|c| {
                    let active = if c.id == ui.desk.conversation_id() {
                        "●"
                    } else {
                        " "
                    };
                    let pin = if ui.chats.pins.contains(&c.id) {
                        "★"
                    } else {
                        " "
                    };
                    let label = format!(
                        "{active}{pin} {}  {}  ·  {} 条",
                        items::code(c.id),
                        escaped(&c.title),
                        c.count
                    );
                    (label, DeskAction::Switch(c.id))
                })
                .collect()
        }
        _ => return vec![],
    };
    choices.retain(|(s, _)| s.to_lowercase().contains(&query));
    choices
}
// Each copyable part is separate, so copying a reply never includes another
// message, a tool argument, or a draft. Index zero is the full transcript.
fn parts(messages: &[Message]) -> Vec<(&str, &str)> {
    messages
        .iter()
        .flat_map(|m| {
            let label = if m.user {
                "用户"
            } else {
                m.actor.as_deref().unwrap_or("工作台")
            };
            std::iter::once((label, m.text.as_str()))
                .chain(m.tools.iter().map(|t| (t.name.as_str(), t.detail.as_str())))
        })
        .collect()
}
pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(mut p) = ui.chats.state.take() else {
        return Action::Draw;
    };
    let code = match event {
        Event::Key(k) if k.kind == KeyEventKind::Press => {
            if matches!(k.code, Esc | F(1) | F(3) | F(4)) {
                return Action::Draw;
            }
            if k.modifiers.contains(KeyModifiers::CONTROL) {
                match k.code {
                    Char('y') if matches!(p.mode, Mode::Raw(_)) => {
                        p.query = match parts(&ui.desk.messages).get(p.index.wrapping_sub(1)) {
                            Some((_, body)) => match render::copy_text(body) {
                                Ok(()) => "已请求复制，请核对剪贴板".into(),
                                Err(e) => e.to_string(),
                            },
                            None => "先按 Tab 选择一条消息或工具记录".into(),
                        };
                    }
                    Char('u') => {
                        p.query.clear();
                        p.index = 0;
                    }
                    Char('p') if matches!(p.mode, Mode::Chats) => {
                        if let Some((_, DeskAction::Switch(id))) = rows(ui, &p).get(p.index) {
                            if !ui.chats.pins.remove(id) {
                                ui.chats.pins.insert(*id);
                            }
                            p.index = rows(ui, &p)
                                .iter()
                                .position(|(_, a)| a == &DeskAction::Switch(*id))
                                .unwrap_or(0);
                        }
                    }
                    Char('e') if matches!(p.mode, Mode::Chats) => {
                        p.mode = Mode::Rename(ui.desk.conversation_id());
                        p.query = String::new();
                        p.index = 0;
                    }
                    _ => {}
                }
                Null
            } else {
                k.code
            }
        }
        Event::Paste(s)
            if !matches!(
                p.mode,
                Mode::Raw(_) | Mode::Preview(_) | Mode::Interrupted(_)
            ) && p.query.len() + s.len() <= 256
                && escaped(&s) == s =>
        {
            p.query.push_str(&s);
            p.index = 0;
            Null
        }
        _ => Null,
    };
    if matches!(p.mode, Mode::Raw(_)) && matches!(code, Tab | BackTab | Left | Right) {
        let n = 1 + parts(&ui.desk.messages).len();
        p.index = (p.index
            + if matches!(code, Tab | Right) {
                1
            } else {
                n - 1
            })
            % n;
        p.mode = Mode::Raw(Default::default());
        p.query.clear();
    } else if let Mode::Raw(v) | Mode::Preview(v) | Mode::Interrupted(v) = &p.mode {
        v.scroll(code);
    } else {
        match code {
            Enter if ui.offline.is_none() => {
                if let Mode::Rename(id) = p.mode {
                    if id == ui.desk.conversation_id() && !p.query.trim().is_empty() {
                        return Action::control(DeskAction::ChatTitle(p.query.trim().to_owned()));
                    }
                } else if let Some((_, action)) = rows(ui, &p).get(p.index) {
                    if *action == DeskAction::Switch(ui.desk.conversation_id()) {
                        return Action::Draw;
                    }
                    return Action::control(action.clone());
                }
            }
            Char(ch) if !ch.is_control() && p.query.len() + ch.len_utf8() <= 256 => {
                p.query.push(ch);
                p.index = 0;
            }
            Backspace => {
                p.query.pop();
                p.index = 0;
            }
            _ => {
                let n = rows(ui, &p).len();
                super::super::workbench::move_cursor(&mut p.index, n, code);
            }
        }
    }
    ui.chats.state = Some(p);
    Action::Draw
}
pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(p) = &ui.chats.state else { return };
    let (title, keys) = match &p.mode {
        Mode::Chats => (
            "会话列表",
            "Enter 切换  Ctrl+P 置顶或取消  Ctrl+E 当前会话改名  Esc 返回",
        ),
        Mode::Rename(_) => ("当前会话的新标题", "Enter 保存标题  Esc 返回"),
        Mode::Models(_) => (
            "当前会话 · 选择模型",
            "Enter 切换当前会话的接收方  Esc 返回",
        ),
        Mode::Interrupted(view) => {
            let text = attachments::interrupted_text(ui)
                .lines()
                .map(escaped)
                .collect::<Vec<_>>()
                .join("\n");
            return view.draw(
                frame,
                frame.area(),
                " 未完成的提问 · 只读核对 · Esc 返回 ",
                &text,
                theme,
            );
        }
        Mode::Preview(view) => {
            return view.draw(
                frame,
                frame.area(),
                " 发送预览与权限 · PgDn 继续 · Esc 返回编辑 ",
                &attachments::preview(ui),
                theme,
            );
        }
        Mode::Raw(view) => {
            let [body, keys] = Layout::vertical([Min(1), Length(1)]).areas(frame.area());
            let hint = if p.query.is_empty() {
                "Tab / ← → 分条查看消息和工具 · Ctrl+Y 复制选中原文 · Esc 返回"
            } else {
                &p.query
            };
            frame.render_widget(Span::styled(hint, theme.accent()), keys);
            let entries = parts(&ui.desk.messages);
            if let Some((name, part)) = entries.get(p.index.wrapping_sub(1)) {
                let title = format!(" {} / {} · {} ", p.index, entries.len(), escaped(name));
                let text = part.lines().map(escaped).collect::<Vec<_>>().join("\n");
                return view.draw(frame, body, &title, &text, theme);
            }
            let mut text = vec![];
            for m in &ui.desk.messages {
                text.push(if m.user {
                    "› 用户".into()
                } else {
                    "‹ 回复".into()
                });
                if let Some(model) = &m.model {
                    text.push(format!("模型 · {}", escaped(model)));
                }
                if let Some(id) = m.plan {
                    text.push(format!("计划 · {id}"));
                }
                text.extend(m.text.lines().map(escaped));
                for t in &m.tools {
                    text.push(format!(
                        "  {}  {}  {}",
                        escaped(&t.name),
                        escaped(&t.status),
                        escaped(&t.detail)
                    ));
                }
            }
            return view.draw(
                frame,
                body,
                " 会话原始记录 · ↑↓ 滚动 · Esc 返回 ",
                &text.join("\n"),
                theme,
            );
        }
    };
    let [head, query, list, hint] =
        Layout::vertical([Length(1), Length(1), Min(1), Length(1)]).areas(frame.area());
    frame.render_widget(
        Span::styled(
            format!(" {title} · {}", escaped(&ui.desk.scope_label())),
            theme.title(),
        ),
        head,
    );
    frame.render_widget(
        Span::styled(format!(" › {}▏", p.query), theme.accent()),
        query,
    );
    let results = rows(ui, p);
    let start = p
        .index
        .saturating_sub(list.height as usize / 2)
        .min(results.len().saturating_sub(list.height as usize));
    for (r, (i, (title, _))) in list.rows().zip(results.into_iter().enumerate().skip(start)) {
        frame.render_widget(
            Span::styled(
                format!(" {} {title}", if i == p.index { "›" } else { " " }),
                if i == p.index {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            r,
        );
    }
    frame.render_widget(Span::styled(keys, theme.muted()), hint);
}

pub(super) fn message(
    frame: &mut Frame<'_>,
    rect: ratatui::layout::Rect,
    text: &str,
    cursor: usize,
) {
    if rect.is_empty() {
        return;
    }
    let before = &text[..cursor];
    let current = before.matches('\n').count();
    let column = ratatui::text::Line::raw(before.rsplit('\n').next().unwrap_or("")).width() as u16;
    let x = column.saturating_sub(rect.width - 1);
    let start = current.saturating_sub(usize::from(rect.height) - 1);
    for (r, (i, s)) in rect.rows().zip(text.split('\n').enumerate().skip(start)) {
        let offset = if i == current { x } else { 0 };
        frame.render_widget(ratatui::widgets::Paragraph::new(s).scroll((0, offset)), r);
    }
    frame.set_cursor_position((rect.x + (column - x), rect.y + (current - start) as u16));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key, screen};
    #[test]
    fn command_completion_only_updates_a_prefix_in_the_chat() {
        let mut ui = board();
        ui.open_chat();
        ui.compose("/to");
        assert!(screen(&ui, 80, 18).contains("Tab 补全 /today"));
        assert_eq!(key(&mut ui, Tab), Action::Draw);
        let editor = ui.composer.as_ref().unwrap();
        assert_eq!(editor.text, "/today");
        assert_eq!(editor.cursor, 6);
        assert_eq!(completion("/ask 草稿"), None);
        assert_eq!(completion(" /ask"), Some("/ask "));
        assert_eq!(completion("草稿"), None);
    }
    #[test]
    fn preview_and_copy_target_only_the_named_part_and_preserve_input() {
        let mut ui = board();
        ui.desk.messages = vec![Message {
            user: false,
            actor: Some("reader".into()),
            model: Some("model".into()),
            text: "答复".into(),
            plan: None,
            tools: vec![mcbtodo_client::desk::Tool {
                id: "tool-1".into(),
                name: "查看".into(),
                detail: "第一行\n第二行".into(),
                status: "completed".into(),
            }],
        }];
        ui.open_chat();
        ui.handle(Event::Paste("待发文字".into()));
        key(&mut ui, F(1));
        let s = screen(&ui, 90, 19);
        assert!(s.contains("发送预览") && s.contains("待发文字") && s.contains("本机记录"));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        key(&mut ui, Esc);
        key(&mut ui, F(4));
        key(&mut ui, BackTab);
        let s = screen(&ui, 90, 19);
        assert!(s.contains("第二行") && !s.contains("答复"));
        ui.handle(Event::Key(KeyEvent::new(Char('y'), KeyModifiers::CONTROL)));
        assert!(screen(&ui, 90, 19).contains("手动选择"));
        key(&mut ui, Left);
        assert!(screen(&ui, 90, 19).contains("答复"));
        key(&mut ui, Esc);
        assert_eq!(ui.composer.unwrap().text, "待发文字");
    }
    #[test]
    fn chat_picker_actions_never_consume_the_unsent_question() {
        let mut ui = board();
        ui.open_chat();
        ui.handle(Event::Paste("未发送".into()));
        key(&mut ui, F(3));
        assert!(screen(&ui, 70, 20).contains("会话列表"));
        ui.handle(Event::Key(KeyEvent::new(Char('p'), KeyModifiers::CONTROL)));
        assert!(screen(&ui, 70, 20).contains("★"));
        ui.handle(Event::Key(KeyEvent::new(Char('e'), KeyModifiers::CONTROL)));
        ui.handle(Event::Paste("核对物料".into()));
        let action = key(&mut ui, Enter);
        assert_eq!(
            action,
            Action::control(DeskAction::ChatTitle("核对物料".into()))
        );
        let Action::Send(body) = action else {
            unreachable!()
        };
        ui.receive(Update {
            desk: ui.desk.clone(),
            version: 1,
            reply: Some(body),
            error: None,
            feedback: None,
        });
        key(&mut ui, F(4));
        assert!(screen(&ui, 80, 18).contains("会话原始记录"));
        key(&mut ui, Esc);
        key(&mut ui, F(6));
        assert_eq!(ui.composer.as_ref().unwrap().text, "未发送");
        assert!(!ui.chats.open());
    }
}

#[cfg(test)]
#[test]
fn chat_multiline_text_is_a_single_submission_and_command_pastes_are_not_executed() {
    use crate::tui::desk::tests::{board, key, screen};
    let mut ui = board();
    ui.open_chat();
    ui.handle(Event::Paste("第一行".into()));
    assert_eq!(
        ui.handle(Event::Key(KeyEvent::new(Enter, KeyModifiers::SHIFT))),
        Action::Draw
    );
    ui.handle(Event::Paste("再核对".into()));
    for (w, h) in [(24, 5), (96, 20)] {
        let text = screen(&ui, w, h);
        assert!(text.contains("再核对"), "{text}");
    }
    assert_eq!(key(&mut ui, Enter), Action::text("第一行\n再核对"));
    ui.compose("");
    ui.handle(Event::Paste("/done\n/confirm".into()));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(ui.error.is_some());
}
