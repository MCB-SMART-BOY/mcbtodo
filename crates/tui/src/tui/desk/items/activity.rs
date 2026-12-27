//! Inspection of shared execution, local conversations and the exact SDK
//! receipt. Dismissing a marker can never reissue the original operation.
use super::{Frame, Layout, Length, Min, Paragraph, Span, Theme, Ui, escaped, wrapped_lines};
use crate::tui::desk::{Action, Desk, Id, Page, Submission, notice};
use anyhow::{Result, ensure};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use mcbtodo_client::{Pending, desk::WriteStatus};
use mcbtodo_domain::workspace::{Cursor, RunStatus};
use std::cell::Cell;

#[derive(Debug, PartialEq, Eq)]
struct Checks {
    seen: Cursor,
    account: (Id, Option<Id>, Id),
    jobs: Vec<(Id, Id, &'static str)>,
}
impl Checks {
    fn current(&self, desk: &Desk) -> bool {
        self.seen == desk.view.cursor
            && self.account == (desk.user_id(), desk.session_id(), desk.scope)
            && desk.can_write_work()
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui::desk) struct Request(Option<Pending>, Option<Checks>);
impl Request {
    fn send(pending: Option<Pending>) -> Action {
        Action::Send(Submission::Activity(Box::new(Self(pending, None))))
    }
    pub(in crate::tui::desk) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        match self.0 {
            None => {
                desk.poll_workspace()?;
            }
            Some(pending) => {
                ensure!(
                    desk.pending_write() == Some(pending),
                    "请求已变化，请重新核对"
                );
                desk.dismiss_write(pending)?;
            }
        }
        self.1 = Some(Checks {
            seen: desk.view.cursor.clone(),
            account: (desk.user_id(), desk.session_id(), desk.scope),
            jobs: super::tasks::attention(desk),
        });
        Ok(())
    }
}
#[derive(Default)]
pub(in crate::tui::desk) struct Activity {
    confirm: Option<Pending>,
    offset: usize,
    page: Cell<(usize, usize, usize)>,
    read: Cell<usize>,
    checks: Option<Checks>,
}
pub(in crate::tui::desk) fn open(ui: &mut Ui) -> Action {
    ui.activity = Some(Activity::default());
    if ui.offline.is_none()
        && !ui.busy
        && ui.desk.can_write_work()
        && ui.desk.view.rows.iter().any(|r| {
            r.item
                .execution
                .runs
                .last()
                .is_some_and(|run| run.status == RunStatus::Running)
        })
    {
        return Request::send(None);
    }
    Action::Draw
}
pub(in crate::tui::desk) fn receive(ui: &mut Ui, request: Request) {
    if let Some(panel) = &mut ui.activity {
        panel.checks = request.1.filter(|checks| checks.current(&ui.desk));
        panel.offset = 0;
    }
}
pub(in crate::tui::desk) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Event::Key(key) = event else {
        return Action::Draw;
    };
    if key.code == Char('y')
        && key.modifiers == KeyModifiers::CONTROL
        && key.kind == KeyEventKind::Press
    {
        let pending = ui.desk.pending_write();
        let confirmed = ui.activity.as_ref().and_then(|a| a.confirm);
        if confirmed.is_none() || confirmed == pending {
            if let Some(id) = pending
                .map(|p| p.id())
                .or_else(|| ui.desk.last_acknowledged_write())
            {
                ui.error = Some(match crate::tui::desk::render::copy_text(&id.to_string()) {
                    Ok(()) => "已请求终端复制请求编号，请核对剪贴板".into(),
                    Err(e) => e.to_string(),
                });
            }
        } else {
            ui.error = Some("原请求已变化，请重新核对".into());
        }
        return Action::Draw;
    }
    if key.kind == KeyEventKind::Release
        || key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return Action::Draw;
    }
    let Some(panel) = ui.activity.as_mut() else {
        return Action::Draw;
    };
    let (offset, step, total) = panel.page.get();
    let single = key.kind == KeyEventKind::Press;
    match key.code {
        Esc if single && panel.confirm.is_some() => *panel = Activity::default(),
        Esc | Char('Y') if single => ui.activity = None,
        Up | Char('k') => panel.offset = offset.saturating_sub(1),
        Down | Char('j') => panel.offset = offset.saturating_add(1),
        PageUp => panel.offset = offset.saturating_sub(step),
        PageDown => panel.offset = offset.saturating_add(step),
        Home => panel.offset = 0,
        End => panel.offset = total,
        _ if ui.busy || !single => {}
        Char('y') if panel.confirm.is_some() && total > 0 && panel.read.get() >= total => {
            let pending = panel.confirm.take();
            *panel = Activity::default();
            if ui.offline.is_none() && pending == ui.desk.pending_write() {
                return Request::send(pending);
            }
            ui.error = Some("请求或连接已变化，请重新核对".into());
        }
        _ if panel.confirm.is_some() => {}
        Char('r') | F(5) => {
            return if ui.offline.is_some() {
                Action::Send(Submission::Reconnect)
            } else {
                Request::send(None)
            };
        }
        Char('d') if ui.offline.is_none() && ui.desk.pending_write().is_some() => {
            *panel = Activity {
                confirm: ui.desk.pending_write(),
                ..Default::default()
            };
        }
        Char('T') => {
            ui.activity = None;
            return ui.open(Page::Center);
        }
        Char(c @ '1'..='3') if ui.offline.is_none() => {
            if let Some(&(item, run, _)) = panel
                .checks
                .as_ref()
                .filter(|v| v.current(&ui.desk))
                .and_then(|v| v.jobs.get((c as u8 - b'1') as usize))
            {
                ui.activity = None;
                return super::tasks::locate(ui, item, run);
            }
        }
        Char('c') => {
            ui.activity = None;
            ui.open_chat();
        }
        _ => {}
    }
    Action::Draw
}
pub(in crate::tui::desk) fn alert(ui: &Ui) -> bool {
    ui.offline.is_some()
        || ui.plan_warning.is_some()
        || ui.desk.write_cleanup_failed()
        || ui.desk.write_status() != WriteStatus::Ready
        || ui.desk.conversation_warning().is_some()
        || ui.approval.is_some()
}
pub(in crate::tui::desk) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(panel) = &ui.activity else {
        return;
    };
    let d = &ui.desk;
    let mut lines = vec![];
    if let Some(pending) = panel.confirm {
        lines.extend([
            format!("请求  {}", pending.id()),
            "请先核对工作区和原始操作。停止查询不会撤销写入，原请求仍可能生效。".into(),
            "确认后将再次查询这条回执，仅在服务仍无法提供回执时停止核对。不会重新提交。".into(),
        ]);
        if d.pending_write() != Some(pending) {
            lines.push("原请求已变化，请按 Esc 返回。".into());
        }
    } else {
        if let Some(e) = ui.offline.as_ref().or(ui.error.as_ref()) {
            lines.push(escaped(e));
        }
        lines.push(format!(
            "{}  ·  {}  ·  {}  ·  视图 #{}",
            if ui.offline.is_some() {
                "离线"
            } else {
                "已连接"
            },
            escaped(&d.scope_label()),
            d.zone,
            d.view.cursor.seq
        ));
        lines.push(format!("账号  {}  {}", escaped(d.user_name()), d.user_id()));
        if let Some(warning) = ui.plan_warning {
            let id = warning.id.map(|id| format!(" {id}")).unwrap_or_default();
            lines.push(format!(
                "计划回执待核对 · 在原范围用 /plan{id} 重读计划并查看差异，切勿直接重发。"
            ));
        }
        lines.push(notice::write(d));
        if d.pending_write().is_some() {
            lines.push("d 停止查询…".into());
        }
        if let Some(id) = d.last_acknowledged_write() {
            lines.push(format!("最近已确认  {id}"));
        }
        if d.pending_write().is_some() || d.last_acknowledged_write().is_some() {
            lines.push("Ctrl+Y 复制请求编号".into());
        }
        if let Some(note) = d.write_notice() {
            lines.push(escaped(note));
        }
        let running = |status| {
            d.view
                .rows
                .iter()
                .filter(|r| {
                    !r.item.inbox
                        && r.item
                            .execution
                            .runs
                            .last()
                            .is_some_and(|run| run.status == status)
                })
                .count()
        };
        lines.push(format!(
            "共享执行  执行中 {}  ·  待复核 {}  ·  本人待复核 {}",
            running(RunStatus::Running),
            running(RunStatus::PendingReview),
            super::tasks::my_reviews(d)
        ));
        if ui.offline.is_none()
            && let Some(view) = panel.checks.as_ref().filter(|v| v.current(d))
            && !view.jobs.is_empty()
        {
            lines.push(format!(
                "本机待核对 {} 项 · T 查看任务中心",
                view.jobs.len()
            ));
            for (i, (id, run, note)) in view.jobs.iter().take(3).enumerate() {
                if let Some(work) = d
                    .view
                    .rows
                    .iter()
                    .find(|r| r.item.id == *id && !r.item.inbox)
                {
                    lines.push(format!(
                        "{} 查看 · {note} · {} · 执行 {run}",
                        i + 1,
                        escaped(&work.item.title)
                    ));
                }
            }
        }
        let chats = d.conversations();
        let drafts = ui
            .drafts
            .iter()
            .filter(|((user, scope, _), c)| {
                *user == d.user_id() && *scope == d.scope && !c.text.is_empty()
            })
            .count()
            + usize::from(ui.chat && ui.composer.as_ref().is_some_and(|c| !c.text.is_empty()));
        lines.push(format!(
            "当前范围已载入  {} 会话  ·  {} 条消息  ·  本窗口 {} 份输入草稿",
            chats.len(),
            chats.iter().map(|v| v.count).sum::<usize>(),
            drafts
        ));
        lines.push(format!(
            "本窗口会话  {}  ·  {}",
            d.conversation_id(),
            if ui.approval.is_some() {
                "工具请求待处理"
            } else if d.agent_running() {
                "回复中"
            } else {
                "空闲"
            }
        ));
        if let Some(warning) = d.conversation_warning() {
            lines.push(format!("会话保存提示  {}", escaped(warning)));
        }
        lines.push(format!("范围  {}", d.scope));
        lines.push(format!(
            "工作区  {}  ·  代次  {}",
            d.view.cursor.root, d.view.cursor.epoch
        ));
    }
    let area = frame.area();
    let [head, body, footer] = Layout::vertical([
        Length(u16::from(area.height >= 2)),
        Min(1),
        Length(u16::from(area.height >= 3)),
    ])
    .areas(area);
    let rows = lines
        .iter()
        .flat_map(|s| wrapped_lines(s, usize::from(body.width.max(1))))
        .collect::<Vec<_>>();
    let total = rows.len();
    let h = usize::from(body.height);
    let start = panel.offset.min(total.saturating_sub(h));
    let end = (start + h).min(total);
    panel.page.set((start, h.saturating_sub(1).max(1), total));
    if start <= panel.read.get() && !head.is_empty() && !body.is_empty() {
        panel.read.set(panel.read.get().max(end));
    }
    frame.render_widget(
        Span::styled(format!(" 活动与回执  ·  {end}/{total}"), theme.title()),
        head,
    );
    let visible = rows[start..end].join("\n");
    frame.render_widget(Paragraph::new(visible).style(theme.secondary()), body);
    let hint = if ui.busy {
        " 正在核对…"
    } else if panel.confirm.is_none() {
        " r 核对 · T 任务中心 · c 会话 · PgDn 翻页 · Esc 返回"
    } else if panel.read.get() < total {
        " PgDn 继续核对 · Esc 取消"
    } else {
        " y 停止查询 · Esc 取消"
    };
    frame.render_widget(Span::styled(hint, theme.accent()), footer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::{
        Id,
        tests::{board, key, screen},
    };
    use KeyCode::*;

    #[test]
    fn activity_reports_counts_and_never_replays_or_dismisses_a_replaced_receipt() {
        let mut ui = board();
        ui.open_chat();
        ui.handle(Event::Paste("私人输入".into()));
        ui.leave_chat(false);
        key(&mut ui, Char('Y'));
        let output = screen(&ui, 112, 23);
        assert!(
            output.contains("1 份输入草稿") && output.contains("写入回执"),
            "{output}"
        );
        assert!(!output.contains("私人输入") && !output.contains("检查计划"));
        let c = &ui.desk.view.cursor;
        let old: Pending = format!(
            "write/shell/{}/{}/{}/-/{}/{}",
            c.root,
            c.epoch,
            Id::new_v4(),
            c.root,
            Id::new_v4()
        )
        .parse()
        .unwrap();
        ui.activity = Some(Activity {
            confirm: Some(old),
            ..Default::default()
        });
        screen(&ui, 34, 6);
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
        assert_eq!(ui.activity.as_ref().unwrap().confirm, Some(old));
        screen(&ui, 96, 20);
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
        assert!(ui.error.as_ref().is_some_and(|v| v.contains("变化")));
        assert!(Request(Some(old), None).run(&mut ui.desk).is_err());
        assert!(
            matches!(key(&mut ui, Char('r')), Action::Send(Submission::Activity(r)) if r.0.is_none())
        );
        key(&mut ui, Esc);
        assert!(ui.activity.is_none());
    }
}
