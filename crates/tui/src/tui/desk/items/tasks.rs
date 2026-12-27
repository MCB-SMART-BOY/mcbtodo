//! Execution records, roles and reviewed Agent launches. Rendering only uses
//! snapshots; all access to members, programs and workers is serialized.
use super::{
    Id, Page, Performer, Row, Theme, Ui, escaped, first_visible, performer, records, wrapped_lines,
};
use crate::tui::desk::{Action, Desk, Submission, attachments::Recipient};
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::desk::{
    Assignment, Run, RunStatus, RunUpdate, ScopeMember, VaultSkill, WriteStatus,
};
#[cfg(target_os = "linux")]
use mcbtodo_client::desk::{BackgroundJob, BackgroundState};
use mcbtodo_domain::workspace::Cursor;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::Paragraph,
};
use std::cell::Cell;
mod form;
mod queue;
mod roles;
mod submit;
#[cfg(test)]
mod tests;
use form::{Decision, Edit, Form};
pub(in crate::tui::desk) use submit::Request;
use submit::{Operation, Reply};

#[derive(Default)]
pub(in crate::tui::desk) struct State {
    background: Option<Background>,
    form: Option<Form>,
    scope: queue::Filter,
    query: Option<String>,
}

pub(in crate::tui::desk) fn visible(state: &State, desk: &Desk, row: &Row) -> bool {
    !row.item.inbox
        && row
            .item
            .execution
            .runs
            .last()
            .is_some_and(|run| state.scope.includes(desk, row, run))
}

#[derive(Clone, PartialEq, Eq)]
struct Seen {
    user: Id,
    session: Option<Id>,
    scope: Id,
    cursor: Cursor,
    date: chrono::NaiveDate,
}
impl Seen {
    fn at(desk: &Desk) -> Self {
        Self {
            user: desk.user_id(),
            session: desk.session_id(),
            scope: desk.scope,
            cursor: desk.view.cursor.clone(),
            date: desk.view.date,
        }
    }
}

#[derive(Default)]
struct Background {
    seen: Option<Seen>,
    scope_focus: Option<Id>,
    // Only IDs survive invalidation. Re-open a detail only when the exact
    // item and attempt are both present in the new authorized snapshot.
    resume: Option<(Id, Id)>,
    rows: Vec<Row>,
    index: usize,
    attempt: usize,
    filter: queue::Filter,
    visible: Vec<usize>,
    devices: queue::Devices,
    checked: Option<chrono::DateTime<Utc>>,
}

fn attempts(row: &Row) -> impl Iterator<Item = (usize, &Run)> {
    row.item
        .execution
        .runs
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, run)| matches!(run.executor, Performer::Agent(_)))
}

impl Background {
    fn anchor(&self) -> Option<(Id, Id)> {
        self.selection()
            .map(|(row, _, run)| (row.item.id, run.id))
            .or(self.resume)
    }

    fn refresh_filter(&mut self, desk: &Desk) {
        self.resume = None;
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let (_, run) = attempts(row).next()?;
                if self.filter.group == 6
                    && !self
                        .devices
                        .get(&(row.item.id, run.id))
                        .is_some_and(|v| v.pending)
                {
                    return None;
                }
                self.filter.includes(desk, row, run).then_some(index)
            })
            .collect();
        self.index = 0;
        self.attempt = 0;
    }
    fn entries(&self) -> impl Iterator<Item = (&Row, &Run)> {
        self.visible.iter().filter_map(|&i| {
            let row = &self.rows[i];
            let (_, run) = attempts(row).next()?;
            Some((row, run))
        })
    }
    fn selection(&self) -> Option<(&Row, usize, &Run)> {
        let (row, _) = self.entries().nth(self.index)?;
        let (number, run) = attempts(row).nth(self.attempt)?;
        Some((row, number, run))
    }
    #[cfg(target_os = "linux")]
    fn load(
        &mut self,
        mut rows: Vec<Row>,
        devices: queue::Devices,
        desk: &Desk,
        inspect: bool,
    ) -> bool {
        let previous = self.anchor();
        rows.retain(|r| !r.item.inbox && attempts(r).next().is_some());
        rows.sort_by_key(|r| {
            let run = attempts(r).next().unwrap().1;
            (
                run.status != RunStatus::Running,
                std::cmp::Reverse(run.started),
                r.item.id,
                run.id,
            )
        });
        self.rows = rows;
        self.devices = devices;
        self.checked = Some(Utc::now());
        self.seen = Some(Seen::at(desk));
        self.refresh_filter(desk);
        let Some((item, run)) = previous else {
            return false;
        };
        let Some(index) = self
            .visible
            .iter()
            .position(|&i| self.rows[i].item.id == item)
        else {
            return false;
        };
        self.index = index;
        if inspect
            && let Some(attempt) =
                attempts(&self.rows[self.visible[index]]).position(|(_, r)| r.id == run)
        {
            self.attempt = attempt;
            return true;
        }
        false
    }
}

pub(in crate::tui::desk) fn agents(ui: &Ui) -> bool {
    ui.tasks.background.is_some()
}

pub(super) fn my_reviews(desk: &Desk) -> usize {
    desk.view
        .rows
        .iter()
        .filter(|r| {
            !r.item.inbox
                && queue::mine(desk, r)
                && r.item
                    .execution
                    .runs
                    .last()
                    .is_some_and(|run| run.status == RunStatus::PendingReview)
        })
        .count()
}

// Called by the activity worker. Read only the same eligible local jobs
// used by the task center, without fetching other projects.
pub(super) fn attention(desk: &Desk) -> Vec<(Id, Id, &'static str)> {
    #[cfg(target_os = "linux")]
    {
        let devices = queue::devices(desk, &desk.view.rows);
        desk.view
            .rows
            .iter()
            .filter_map(|r| {
                let item = r.item.id;
                let run = r.item.execution.runs.last()?.id;
                let state = devices.get(&(item, run))?;
                state.pending.then_some((item, run, state.label))
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = desk;
        vec![]
    }
}
pub(in crate::tui::desk) fn editing(ui: &Ui) -> bool {
    ui.tasks.form.is_some() || ui.tasks.query.is_some()
}
// Only the foreground terminal's unobstructed Agent tab should request a
// refresh. This shares the ordinary serialized read path with the r key.
pub(in crate::tui::desk) fn poll(ui: &Ui) -> Option<Action> {
    if ui.page != Page::Center
        || !agents(ui)
        || ui.lane == crate::tui::desk::PLAN
        || ui.offline.is_some()
        || ui.busy
        || ui.error.is_some()
        || ui.desk.confirm
        || ui.help
        || ui.detail
        || ui.chat
        || ui.prefix
        || ui.approval.is_some()
        || ui.picker.is_some()
        || ui.agents.is_some()
        || ui.palette.is_some()
        || ui.search.is_some()
        || ui.chats.open()
        || ui.preferences.open()
        || ui.connections.open()
        || ui.activity.is_some()
        || ui.attachments.open()
        || ui.inbox.editing()
        || crate::tui::desk::calendar::setting_open(ui)
        || ui.composer.is_some()
        || ui.accounts.show
        || ui.library.editing()
        || ui.batch.editing()
        || editing(ui)
    {
        return None;
    }
    #[cfg(target_os = "linux")]
    return Some(Request::send(&ui.desk, Operation::Load));
    #[cfg(not(target_os = "linux"))]
    None
}
pub(in crate::tui::desk) fn open(ui: &mut Ui) -> Action {
    let focus = ui.focus();
    ui.tasks = State::default();
    ui.rebuild(focus);
    Action::Draw
}

pub(super) fn actor(ui: &Ui, run: &Run) -> String {
    let id = match run.executor {
        Performer::Member(id) => Some(id),
        Performer::Me => Some(run.assigned_by),
        _ => None,
    };
    if let Some(id) = id
        && id != ui.desk.user_id()
        && let Some(name) = ui.tasks.scope.label(&ui.desk, id)
    {
        return format!("{} · #{:06x}", escaped(name), id.as_u128() & 0xffffff);
    }
    performer(ui, Some(&run.executor), Some(run.assigned_by))
}

fn fail(ui: &mut Ui, error: impl std::fmt::Display) -> Action {
    ui.error = Some(error.to_string());
    Action::Draw
}

fn current(ui: &Ui) -> Result<&Row> {
    ensure!(
        !agents(ui) || ui.page != Page::Center,
        "请先按 o 定位到工作归属"
    );
    let row = ui.row().context("请先选择工作")?;
    ensure!(
        ui.offline.is_none()
            && ui.desk.can_write_work()
            && ui.desk.write_status() == WriteStatus::Ready,
        "请核对连接、写入权限和上次回执"
    );
    ensure!(
        row.item.home == ui.desk.scope && !row.item.inbox,
        "请先进入工作归属范围"
    );
    ensure!(
        ui.page != Page::Center || !ui.inspect || ui.run_index == 0,
        "只能操作最近一次执行"
    );
    Ok(row)
}

pub(in crate::tui::desk) fn assign(ui: &mut Ui) -> Action {
    let row = match current(ui) {
        Ok(r) => r,
        Err(e) => return fail(ui, e),
    };
    let e = &row.item.execution;
    let last = e.runs.last().map(|r| r.status);
    if last == Some(RunStatus::Running)
        || (!row.item.status.is_active() && last != Some(RunStatus::PendingReview))
    {
        return fail(ui, "仅可指派尚未结束的工作或调整待复核分工，执行中请先结束");
    }
    if !ui.desk.is_owner() && e.assigned_by.is_some_and(|u| u != ui.desk.user_id()) {
        return fail(ui, "请由原指派人或库主调整分工");
    }
    Request::send(&ui.desk, Operation::Directory(row.item.id))
}

const SCHEDULE: &str = "排期分析";
const DEPENDENCIES: &str = "依赖分析";
fn builtin(actor: &Performer) -> bool {
    matches!(actor,Performer::Agent(name) if matches!(name.as_str(),SCHEDULE|DEPENDENCIES))
}

pub(in crate::tui::desk) fn prepare(ui: &mut Ui) -> Action {
    let row = match current(ui) {
        Ok(r) => r,
        Err(e) => return fail(ui, e),
    };
    let ids = if ui.page != Page::Items || ui.batch.ids.is_empty() {
        vec![row.item.id]
    } else {
        if !ui.batch.current(&ui.desk) {
            return fail(ui, "工作区已更新，请重新选择批量工作");
        }
        ui.batch.ids.clone()
    };
    prepare_ids(ui, ids)
}

/// Conversation shortcuts are single-work previews even if a multiple
/// selection exists in the item list. A background job receives no chat draft.
pub(in crate::tui::desk) fn chat_background(ui: &mut Ui) -> Action {
    match current(ui) {
        Ok(row) => prepare_ids(ui, vec![row.item.id]),
        Err(e) => fail(ui, e),
    }
}
pub(in crate::tui::desk) fn chat_timed(
    ui: &mut Ui,
    text: String,
    skills: Vec<VaultSkill>,
) -> Action {
    let validate = || -> Result<Id> {
        let row = current(ui)?;
        let item = row.item.id;
        ensure!(
            ui.focus() == Some(item)
                && !submit::check_jobs(&ui.desk, &[item])?
                && matches!(&row.item.execution.assignment.executor,Some(Performer::Agent(name)) if name==ui.desk.agent_name()),
            "请先选中当前会话 Agent 负责的工作"
        );
        ensure!(
            !text.trim().is_empty()
                && !text.trim_start().starts_with('/')
                && text.trim().len() <= 4000,
            "前台计时只接受普通提问，最多 4000 字节"
        );
        ensure!(skills.len() <= 32, "每次最多附加 32 项技能");
        Ok(item)
    };
    match validate() {
        Ok(item) => Form::from_chat(ui, item, text, skills),
        Err(e) => fail(ui, e),
    }
}

fn prepare_ids(ui: &mut Ui, ids: Vec<Id>) -> Action {
    match submit::check_jobs(&ui.desk, &ids) {
        Err(e) => fail(ui, e),
        Ok(true) => Form::show(ui, Edit::Local(ids)),
        #[cfg(target_os = "linux")]
        Ok(false) => Request::send(&ui.desk, Operation::Preview(ids)),
        #[cfg(not(target_os = "linux"))]
        Ok(false) => fail(ui, "本机不支持后台 Agent"),
    }
}

fn responsible(actor: Option<&Performer>, issuer: Option<Id>) -> Option<Id> {
    issuer.map(|by| match actor {
        Some(Performer::Member(id)) => *id,
        _ => by,
    })
}

pub(in crate::tui::desk) fn record(ui: &mut Ui) -> Action {
    let row = match current(ui) {
        Ok(r) => r,
        Err(e) => return fail(ui, e),
    };
    let execution = &row.item.execution;
    let user = Some(ui.desk.user_id());
    let id = row.item.id;
    let choice = match execution.runs.last() {
        Some(run) if run.can_deliver(ui.desk.user_id()) => Decision::Deliver,
        Some(run) if run.status == RunStatus::PendingReview => {
            if responsible(
                execution.assignment.reviewer.as_ref(),
                execution.assigned_by,
            ) != user
            {
                return fail(ui, "请由当前复核账号处理");
            }
            Decision::Approve
        }
        Some(run) if run.status == RunStatus::Running => {
            if Some(run.started_by) != user {
                if ui.desk.is_owner() {
                    return Request::send(&ui.desk, Operation::CheckStarter(id, run.id));
                }
                return fail(ui, "请由启动账号登记结果或中止");
            }
            #[cfg(target_os = "linux")]
            if matches!(&run.executor, Performer::Agent(_)) && !builtin(&run.executor) {
                return Request::send(&ui.desk, Operation::Device(id, run.id));
            }
            if matches!(run.executor, Performer::Agent(_)) {
                Decision::Failure
            } else {
                Decision::Success
            }
        }
        _ => {
            let actor = execution.assignment.executor.as_ref();
            if actor.is_none() {
                return fail(ui, "请先按 A 指派执行者");
            }
            if !row.ready || responsible(actor, execution.assigned_by) != user {
                return fail(ui, "工作未就绪或需由执行账号开始");
            }
            if actor.is_some_and(builtin) {
                return Form::show(ui, Edit::Local(vec![id]));
            }
            if let Some(Performer::Agent(name)) = actor {
                if name != ui.desk.agent_name() || name == "local" {
                    return fail(ui, "请切换至指派的会话程序，或按 b 核对后台运行");
                }
                return Request::send(&ui.desk, Operation::TimedPreview(id));
            } else {
                Decision::Start
            }
        }
    };
    Form::show(ui, Edit::Record(id, choice))
}

pub(in crate::tui::desk) fn receive(ui: &mut Ui, request: Option<Request>) {
    let now = Seen::at(&ui.desk);
    if ui.offline.is_some()
        || ui.tasks.form.as_ref().is_some_and(|form| {
            form.seen.user != now.user
                || form.seen.scope != now.scope
                || form.seen.session != now.session
                || form.seen.cursor.root != now.cursor.root
                || form.seen.cursor.epoch != now.cursor.epoch
                || !ui.desk.can_write_work()
        })
    {
        ui.tasks = State::default();
    }
    if ui.page != Page::Center {
        ui.tasks.background = None;
        ui.tasks.scope = Default::default();
        ui.tasks.query = None;
    } else if let Some(board) = &mut ui.tasks.background
        && board.seen.as_ref().is_some_and(|seen| seen != &now)
    {
        *board = Background {
            scope_focus: board.scope_focus,
            resume: board.anchor(),
            filter: std::mem::take(&mut board.filter),
            ..Background::default()
        };
    }
    let Some(request) = request else { return };
    let Some(reply) = request.reply else {
        if let Some(form) = &mut ui.tasks.form {
            form.confirm = false;
        }
        return;
    };
    match reply {
        Reply::Members(names) => {
            if ui.page == Page::Center && !agents(ui) && ui.offline.is_none() && now == request.seen
            {
                ui.tasks.scope.names = Some((now, names));
                if !ui.tasks.scope.query.is_empty() {
                    ui.rebuild(ui.focus());
                }
            }
        }
        #[cfg(target_os = "linux")]
        Reply::Rows(rows, devices) => {
            if let Some(board) = &mut ui.tasks.background
                && !board.load(rows, devices, &ui.desk, ui.inspect)
            {
                ui.inspect = false;
                ui.run_scroll = 0;
            }
        }
        Reply::Form(edit) => {
            Form::show(ui, edit);
        }
        Reply::Jump(item, run) => {
            locate(ui, item, run);
        }
        Reply::Saved(message) | Reply::Dispatched(message) => {
            if let Operation::Foreground(_, chat, text, _) = &request.op
                && ui.tasks.form.as_ref().is_some_and(|form| form.from_chat)
            {
                let key = (ui.desk.user_id(), ui.desk.scope, *chat);
                if ui.drafts.get(&key).is_some_and(|d| d.text.trim() == text) {
                    ui.drafts.remove(&key);
                }
            }
            ui.tasks.form = None;
            ui.feedback = Some(if ui.desk.write_status() == WriteStatus::Ready {
                message.into()
            } else if matches!(request.op, Operation::Foreground(..)) {
                format!("{message}\n{}", crate::tui::desk::notice::write(&ui.desk))
            } else {
                crate::tui::desk::notice::write(&ui.desk)
            });
        }
    }
}

pub(in crate::tui::desk) fn locate(ui: &mut Ui, item: Id, run: Id) -> Action {
    let Some(index) = ui
        .desk
        .view
        .rows
        .iter()
        .find(|r| !r.item.inbox && r.item.id == item)
        .and_then(|r| r.item.execution.runs.iter().rev().position(|t| t.id == run))
    else {
        return fail(ui, "执行记录已变化，请重新核对");
    };
    if ui.chat {
        ui.leave_chat(false);
    }
    ui.open(Page::Center);
    ui.rebuild(Some(item));
    ui.run_index = index;
    ui.run_scroll = 0;
    ui.inspect = true;
    Action::Draw
}

pub(in crate::tui::desk) fn input(ui: &mut Ui, event: Event) -> Action {
    if ui.tasks.query.is_some() {
        return queue::input(ui, event);
    }
    form::input(ui, event)
}

pub(in crate::tui::desk) fn key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    if !ui.inspect
        && let Some(board) = &mut ui.tasks.background
    {
        board.attempt = 0;
    }
    match key.code {
        Char('K') if key.kind == KeyEventKind::Press => {
            let pair = match &ui.tasks.background {
                Some(board) => board.selection().map(|(row, _, run)| (row.item.id, run.id)),
                None => ui.row().and_then(|row| {
                    let index = if ui.inspect { ui.run_index } else { 0 };
                    row.item
                        .execution
                        .runs
                        .iter()
                        .rev()
                        .nth(index)
                        .map(|run| (row.item.id, run.id))
                }),
            };
            if let Some((item, run)) = pair {
                match crate::tui::desk::render::copy_text(&format!("工作 {item}\n执行 {run}")) {
                    Ok(()) => ui.feedback = Some("已请求终端复制工作与执行编号".into()),
                    Err(e) => ui.error = Some(e.to_string()),
                }
            }
            return Some(Action::Draw);
        }
        Char('f' | '/') => return Some(queue::begin(ui, key.code)),
        Tab | BackTab => {
            ui.inspect = false;
            if let Some(board) = ui.tasks.background.take() {
                ui.rebuild(board.scope_focus);
                return Some(Action::Draw);
            }
            #[cfg(target_os = "linux")]
            {
                ui.tasks.background = Some(Background {
                    scope_focus: ui.focus(),
                    ..Background::default()
                });
                return Some(Request::send(&ui.desk, Operation::Load));
            }
            #[cfg(not(target_os = "linux"))]
            return Some(fail(ui, "本机不支持跨范围后台读取"));
        }
        Char('R') => return Some(record(ui)),
        Char('b') => return Some(prepare(ui)),
        Char('A') => return Some(assign(ui)),
        Char('r') => {
            #[cfg(target_os = "linux")]
            if agents(ui) {
                return Some(Request::send(&ui.desk, Operation::Load));
            }
            return Some(Action::Send(Submission::Reconnect));
        }
        Char('x' | 'n' | 'e' | 't' | 'm' | '+' | 'd' | 'a') => {
            return Some(fail(ui, "请先按 o 定位工作后再编辑"));
        }
        Char('o') => {
            if let Some(board) = &ui.tasks.background {
                let (row, _, run) = board.selection()?;
                return Some(Request::send(
                    &ui.desk,
                    Operation::Locate(row.item.home, row.item.id, run.id),
                ));
            }
            if let Some(id) = ui.focus() {
                ui.query.clear();
                ui.item_filter = crate::tui::desk::Filter::All;
                ui.open(Page::Items);
                ui.rebuild(Some(id));
            }
            return Some(Action::Draw);
        }
        _ => {}
    }
    let board = ui.tasks.background.as_mut()?;
    match key.code {
        Home | End | Up | Down | Char('j' | 'k') => {
            let len = board.visible.len();
            crate::tui::workbench::move_cursor(&mut board.index, len, key.code);
            board.attempt = 0;
            ui.run_scroll = 0;
        }
        Left | Right => {
            if board.visible.is_empty() {
                return Some(Action::Draw);
            }
            let attempts = board
                .entries()
                .nth(board.index)
                .map_or(0, |(row, _)| attempts(row).count());
            board.attempt = if key.code == Right {
                (board.attempt + 1).min(attempts.saturating_sub(1))
            } else {
                board.attempt.saturating_sub(1)
            };
            ui.inspect = true;
            ui.run_scroll = 0;
        }
        Enter | F(4) => {
            if board.visible.is_empty() {
                return Some(Action::Draw);
            }
            ui.inspect = !ui.inspect;
            ui.run_scroll = 0;
            if !ui.inspect {
                board.attempt = 0;
            }
        }
        _ => return None,
    }
    Some(Action::Draw)
}

pub(in crate::tui::desk) fn hint(ui: &Ui) -> &'static str {
    if ui.tasks.query.is_some() {
        return "Enter 筛选 · Ctrl+U 清空 · Esc 取消";
    }
    if let Some(form) = &ui.tasks.form {
        return form.hint();
    }
    if ui.inspect && agents(ui) {
        "←→ 切换执行 · PgUp/PgDn 翻页 · o 定位后操作 · K 复制编号 · Esc 返回"
    } else if ui.inspect {
        "←→ 切换执行 · PgUp/PgDn 翻页 · R 操作 · o 定位 · K 复制编号 · Esc 返回"
    } else if agents(ui) {
        "Tab 范围 · f 换组 · / 筛选 · Enter 详情 · o 前往工作归属 · r 刷新"
    } else {
        "Tab 后台 Agent · f 换组 · / 筛选 · Enter 详情 · R 执行与复核 · b 运行 · o 定位"
    }
}

pub(in crate::tui::desk) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    if let Some(form) = &ui.tasks.form {
        return form.draw(frame, area, ui, theme);
    }
    let area = queue::header(frame, area, ui, theme);
    let Some(board) = &ui.tasks.background else {
        return records::center(frame, area, ui, theme);
    };
    if ui.inspect
        && let Some((row, number, _)) = board.selection()
    {
        return records::detail(frame, area, ui, theme, row, number);
    }
    let [header, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
    let count = board.visible.len();
    let checked = board
        .checked
        .map(|t| {
            format!(
                " · {} 核对 · 本机待核对 {}",
                t.with_timezone(&ui.desk.zone).format("%H:%M:%S"),
                board.devices.values().filter(|v| v.pending).count()
            )
        })
        .unwrap_or_default();
    let scope = if ui.desk.is_owner() && ui.desk.session_id().is_none() {
        "全部范围"
    } else {
        "当前范围"
    };
    frame.render_widget(
        Line::styled(
            format!(
                " 后台 Agent · {} · {} · {count} 项{checked}",
                queue::TABS[board.filter.group],
                scope
            ),
            theme.title(),
        ),
        header,
    );
    if count == 0 {
        frame.render_widget(
            Span::styled(
                if board.seen.is_none() {
                    " 按 r 读取最新记录"
                } else {
                    " 暂无匹配的后台执行"
                },
                theme.muted(),
            ),
            body,
        );
        return;
    }
    let start = first_visible(board.index, count, body.height.into());
    for (rect, (i, (row, run))) in body.rows().zip(board.entries().enumerate().skip(start)) {
        let mut line = Line::from(vec![
            Span::raw(if i == board.index { "› " } else { "  " }),
            records::phase(run, theme),
            Span::raw("  "),
        ]);
        if let Some(device) = board.devices.get(&(row.item.id, run.id)) {
            line.push_span(Span::styled(
                format!("{}  ", device.label),
                if device.pending {
                    theme.warning()
                } else {
                    theme.muted()
                },
            ));
        }
        if body.width >= 48 {
            line.push_span(format!(
                "{}  ",
                run.started.with_timezone(&ui.desk.zone).format("%m-%d %R")
            ));
        }
        line.push_span(format!(
            "{}  ·  {}  ·  {}",
            escaped(&row.item.title),
            super::owner(ui, row),
            performer(ui, Some(&run.executor), Some(run.assigned_by))
        ));
        if i == board.index {
            line = line.style(theme.selected());
        }
        frame.render_widget(line, rect);
    }
}
