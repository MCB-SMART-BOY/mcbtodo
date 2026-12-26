//! One read-only lookup surface. Queries are never parsed as commands.
//! A hit is a typed destination, including the item ID for every execution.
use super::{
    Action, Desk, DeskAction, Filter, Id, Page, Submission, Theme, Ui, inbox::Inbox, items, library,
};
use crate::tui::daily::escaped;
use anyhow::{Result, ensure};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use mcbtodo_domain::workspace::Cursor;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use std::collections::HashMap;
mod index;
#[cfg(test)]
mod tests;

const PAGE: usize = 8;
const BODY_LIMIT: usize = 1024 * 1024;

/// Only authorized, explicitly opened documents live here. This cache belongs
/// to the window, never to a user profile, draft buffer or conversation.
#[derive(Default)]
pub(super) struct Documents {
    seen: Option<Snapshot>,
    entries: std::collections::VecDeque<(Id, Id, String)>,
}

impl Documents {
    fn cache(&mut self, id: Id, revision: Id, text: &str) {
        if text.len() > BODY_LIMIT {
            return;
        }
        if self
            .entries
            .front()
            .is_some_and(|(key, rev, _)| *key == id && *rev == revision)
        {
            return;
        }
        self.entries.retain(|(key, _, _)| *key != id);
        let mut size = text.len();
        self.entries.retain(|(_, _, body)| {
            if size + body.len() > BODY_LIMIT {
                return false;
            }
            size += body.len();
            true
        });
        self.entries.push_front((id, revision, text.to_owned()));
    }
    fn body(&self, id: Id, revision: Id) -> Option<&str> {
        self.entries
            .iter()
            .find(|(key, rev, _)| *key == id && *rev == revision)
            .map(|(_, _, body)| body.as_str())
    }
}

fn remember(ui: &mut Ui) {
    if ui.offline.is_some()
        || ui
            .documents
            .seen
            .as_ref()
            .is_some_and(|s| !s.same_scope(&ui.desk))
    {
        ui.documents = Documents::default();
    }
    if ui.offline.is_some() {
        return;
    }
    let Some((env, opened)) = library::searchable(ui) else {
        return;
    };
    let revisions: HashMap<_, _> = env.resources.iter().map(|r| (r.id, r.revision)).collect();
    let opened = opened.and_then(|(id, text)| {
        if text.len() > BODY_LIMIT
            || ui
                .documents
                .entries
                .front()
                .is_some_and(|(key, rev, _)| *key == id && Some(rev) == revisions.get(&id))
        {
            return None;
        }
        Some((id, *revisions.get(&id)?, text.to_owned()))
    });
    ui.documents.seen = Some(Snapshot::at(&ui.desk));
    ui.documents
        .entries
        .retain(|(key, rev, _)| revisions.get(key) == Some(rev));
    if let Some((id, rev, text)) = opened {
        ui.documents.cache(id, rev, &text);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Work(Id),
    Run(Id, Id),
    Resource(Id),
    Inbox(Id),
    Plan(Id),
}
impl Target {
    fn label(self) -> &'static str {
        match self {
            Self::Work(_) => "工作",
            Self::Run(..) => "执行",
            Self::Resource(_) => "资料",
            Self::Inbox(_) => "收件",
            Self::Plan(_) => "计划",
        }
    }
    fn id(self) -> Id {
        match self {
            Self::Work(id)
            | Self::Run(_, id)
            | Self::Resource(id)
            | Self::Inbox(id)
            | Self::Plan(id) => id,
        }
    }
}
struct Hit {
    target: Target,
    title: String,
    note: String,
    score: u8,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    cursor: Cursor,
    scope: Id,
    user: Id,
    session: Option<Id>,
    day: chrono::NaiveDate,
}
impl Snapshot {
    fn at(desk: &Desk) -> Self {
        Self {
            cursor: desk.view.cursor.clone(),
            scope: desk.scope,
            user: desk.user_id(),
            session: desk.session_id(),
            day: desk.view.date,
        }
    }
    fn same_scope(&self, desk: &Desk) -> bool {
        self.scope == desk.scope
            && self.user == desk.user_id()
            && self.session == desk.session_id()
            && self.cursor.root == desk.view.cursor.root
            && self.cursor.epoch == desk.view.cursor.epoch
    }
}

// The request carries no query. Inspect the current scope only, without
// following document bodies or foreign scope links on behalf of a search.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Request {
    seen: Snapshot,
    inbox: Option<Inbox>,
    names: HashMap<Id, String>,
}

impl Request {
    pub(super) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        desk.refresh()?;
        ensure!(self.seen == Snapshot::at(desk), "查找范围已变化");
        if let Ok(members) = desk.scope_members() {
            self.names = members.into_iter().map(|m| (m.id, m.name)).collect();
        }
        if let Ok(env) = desk.environment()
            && env.cursor == self.seen.cursor
            && env.date == self.seen.day
        {
            self.inbox = Some(Inbox::from_inventory(env, self.seen.scope));
        }
        Ok(())
    }
}

pub(super) struct Search {
    seen: Snapshot,
    query: String,
    names: HashMap<Id, String>,
    hits: Vec<Hit>,
    more: bool,
    limit: usize,
    index: usize,
    stale: bool,
    coverage: String,
}

pub(super) fn open(ui: &mut Ui) -> Action {
    if ui.offline.is_some() || ui.desk.confirm {
        ui.error = Some("请先核对连接与计划确认".into());
        return Action::Draw;
    }
    remember(ui);
    begin(ui, String::new())
}

fn begin(ui: &mut Ui, query: String) -> Action {
    let seen = Snapshot::at(&ui.desk);
    let mut search = Search {
        seen: seen.clone(),
        query,
        names: HashMap::new(),
        hits: vec![],
        more: false,
        limit: PAGE,
        index: 0,
        stale: false,
        coverage: String::new(),
    };
    search.scan(ui);
    ui.search = Some(search);
    Action::Send(Submission::Search(Box::new(Request {
        seen,
        inbox: None,
        names: HashMap::new(),
    })))
}

pub(super) fn receive(ui: &mut Ui, reply: Option<Request>) {
    remember(ui);
    let Some(mut s) = ui.search.take() else {
        return;
    };
    if !s.seen.same_scope(&ui.desk) || ui.offline.is_some() {
        return;
    }
    if s.seen != Snapshot::at(&ui.desk)
        || ui.desk.confirm
        || (reply.is_some() && ui.error.is_some())
    {
        s.stale = true;
        s.hits.clear();
        s.names.clear();
        s.more = false;
        s.coverage = "工作区已变化 · Ctrl+R 重新查找 · Esc 关闭".into();
    } else if let Some(reply) = reply.filter(|r| r.seen == s.seen) {
        if let Some(loaded) = reply.inbox.filter(|v| v.current(&ui.desk)) {
            ui.inbox.refresh_titles(loaded);
        }
        s.names = reply.names;
        s.scan(ui);
    }
    ui.search = Some(s);
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Some(mut s) = ui.search.take() else {
        return Action::Draw;
    };
    let mut changed = false;
    let mut append = |text: &str| {
        if s.query.len() + text.len() <= 512
            && !text.contains(char::is_control)
            && escaped(text) == text
        {
            s.query.push_str(text);
            changed = true;
        }
    };
    match event {
        Event::Paste(text) => append(&text),
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                Esc => return Action::Draw,
                Char('r') if ctrl && !ui.busy && !ui.desk.confirm && ui.offline.is_none() => {
                    return begin(ui, s.query);
                }
                Char('u') if ctrl => {
                    s.query.clear();
                    changed = true;
                }
                Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                    append(c.encode_utf8(&mut [0; 4]))
                }
                Backspace => {
                    s.query.pop();
                    changed = true;
                }
                Tab if s.more && key.kind == KeyEventKind::Press => {
                    let previous = s.hits.get(s.index).map(|v| v.target);
                    let visible = s
                        .hits
                        .iter()
                        .map(|h| h.target)
                        .collect::<std::collections::BTreeSet<_>>();
                    s.limit = s.limit.saturating_add(PAGE);
                    s.scan(ui);
                    s.index = s
                        .hits
                        .iter()
                        .position(|h| !visible.contains(&h.target))
                        .or_else(|| s.hits.iter().position(|h| Some(h.target) == previous))
                        .unwrap_or_default();
                }
                Enter if key.kind == KeyEventKind::Press && !ui.busy => {
                    if let Some(hit) = s.hits.get(s.index)
                        && !s.stale
                        && s.seen == Snapshot::at(&ui.desk)
                        && !ui.desk.confirm
                        && ui.offline.is_none()
                    {
                        return visit(ui, hit.target);
                    }
                }
                _ => crate::tui::workbench::move_cursor(&mut s.index, s.hits.len(), key.code),
            }
        }
        _ => {}
    }
    if changed && !s.stale && s.seen == Snapshot::at(&ui.desk) {
        s.limit = PAGE;
        s.scan(ui);
    }
    ui.search = Some(s);
    Action::Draw
}

fn visit(ui: &mut Ui, target: Target) -> Action {
    match target {
        Target::Work(id)
            if ui
                .desk
                .view
                .rows
                .iter()
                .any(|row| row.item.id == id && super::calendar::visible(row)) =>
        {
            ui.open(Page::Items);
            ui.query.clear();
            ui.item_filter = Filter::All;
            ui.rebuild(Some(id));
            ui.inspect = true;
            Action::Draw
        }
        Target::Run(item, run) => items::tasks::locate(ui, item, run),
        Target::Plan(id) if ui.desk.plans.iter().any(|p| p.id == id) => {
            Action::control(DeskAction::Plan(id))
        }
        Target::Resource(id)
            if library::searchable(ui).is_some_and(|(env, _)| {
                env.resources.iter().any(|v| v.id == id) || env.scopes.iter().any(|s| s.id == id)
            }) =>
        {
            ui.open(Page::Library);
            library::locate(ui, id)
        }
        Target::Inbox(id) if ui.inbox.current(&ui.desk) && ui.inbox.select(id) => {
            // Reuse the exact inventory searched. A second read would race
            // the selection if the entry got filed in another window.
            ui.open(Page::Inbox);
            Action::Draw
        }
        _ => {
            ui.error = Some("记录已变化，请重新查找".into());
            Action::Draw
        }
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(s) = &ui.search else { return };
    let area = frame.area();
    let popup = area.centered(Length(area.width.min(94)), Length(area.height.min(23)));
    frame.render_widget(Clear, popup);
    let inner = if popup.height >= 9 {
        let block = theme.focused_panel(" 查找 · 当前范围 ").style(
            ratatui::style::Style::new()
                .bg(theme.background)
                .fg(theme.text_primary),
        );
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        inner
    } else {
        popup
    };
    let selected = s.hits.get(s.index);
    let id = selected
        .map(|hit| {
            let suffix = if let Target::Run(item, _) = hit.target {
                format!("  工作 {item}")
            } else {
                String::new()
            };
            format!("{} {}{suffix}", hit.target.label(), hit.target.id())
        })
        .unwrap_or_default();
    let width = usize::from(inner.width.max(1));
    let coverage = if ui.busy && !s.stale {
        "正在核对收件与成员，仍可输入关键词"
    } else {
        &s.coverage
    };
    let coverage = crate::tui::review::wrapped_lines(coverage, width)
        .map(Line::raw)
        .collect::<Vec<_>>();
    let identity = crate::tui::review::wrapped_lines(&id, width)
        .map(Line::raw)
        .collect::<Vec<_>>();
    let spare = inner.height.saturating_sub(3);
    let id_rows = (identity.len() as u16).min(spare.saturating_sub(1));
    let cover_rows = (coverage.len() as u16).min(spare - id_rows);
    let [query, cover, list, detail, hint] = Layout::vertical([
        Length(1),
        Length(cover_rows),
        Min(1),
        Length(id_rows),
        Length(u16::from(inner.height >= 3)),
    ])
    .areas(inner);
    let prompt = Line::styled(format!("查找  {}", s.query), theme.accent());
    let len = prompt.width() as u16;
    let start = len.saturating_sub(query.width.saturating_sub(1));
    frame.render_widget(Paragraph::new(prompt).scroll((0, start)), query);
    if !query.is_empty() {
        frame.set_cursor_position((query.x + len - start, query.y));
    }
    frame.render_widget(Paragraph::new(coverage).style(theme.muted()), cover);
    frame.render_widget(Paragraph::new(identity).style(theme.secondary()), detail);
    let count = s.hits.len();
    let start = s
        .index
        .saturating_sub(list.height as usize / 2)
        .min(count.saturating_sub(list.height.into()));
    if count == 0 {
        frame.render_widget(
            Span::styled(
                if s.stale {
                    "记录已变化，Ctrl+R 重查"
                } else {
                    "本次查找没有匹配结果"
                },
                theme.muted(),
            ),
            list,
        );
    }
    for (rect, (i, hit)) in list.rows().zip(s.hits.iter().enumerate().skip(start)) {
        let selected = i == s.index;
        let marker = if selected { "›" } else { " " };
        let label = format!(
            "{marker} {} {}  {}  ·  {}",
            hit.target.label(),
            items::code(hit.target.id()),
            hit.title,
            hit.note
        );
        frame.render_widget(
            Line::styled(
                label,
                if selected {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            rect,
        );
    }
    let more = if s.more { "Tab 更多结果  " } else { "" };
    frame.render_widget(
        Span::styled(
            format!("{more}Enter 打开  ↑↓ 选择  Esc 返回"),
            theme.accent(),
        ),
        hint,
    );
}
