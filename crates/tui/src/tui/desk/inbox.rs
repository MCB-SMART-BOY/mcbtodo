//! An inbox entry is outside the work board. Bind each form to the
//! inventory it came from, even when a different work item has focus.
use super::*;
use crate::tui::daily::escaped;
use anyhow::ensure;
use mcbtodo_client::{RequestId, desk::WriteStatus};
use mcbtodo_domain::workspace::{Cursor, TimeBlock};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::Paragraph,
};
use std::collections::HashSet;
mod mail;
mod store;
pub(super) use mail::{filed, input};

pub(super) fn materials(desk: &Desk) -> Result<Vec<(Id, String, String)>> {
    let env = desk.environment()?;
    ensure!(
        env.cursor == desk.view.cursor && env.date == desk.view.date,
        "收件已变化，请刷新"
    );
    let mut inventory = Inbox::from_inventory(env, desk.scope);
    inventory.read_sources(desk);
    Ok(inventory
        .rows
        .into_iter()
        .filter_map(|entry| {
            if inventory.failed.contains(&entry.id) {
                return None;
            }
            let text = inventory
                .sources
                .get(&entry.id)
                .into_iter()
                .flatten()
                .map(|source| {
                    let label = if source.example {
                        "本地示例"
                    } else {
                        source.origin.label()
                    };
                    let grade = if source.reported {
                        "转述，未核实"
                    } else {
                        "原文"
                    };
                    format!("〔{label} · {} · {grade}〕\n{}", source.author, source.text)
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            Some((entry.id, entry.title, text))
        })
        .collect())
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Eq, PartialEq)]
struct Entry {
    id: Id,
    home: Id,
    title: String,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub(super) struct Inbox {
    scope: Option<Id>,
    cursor: Option<Cursor>,
    rows: Vec<Entry>,
    index: usize,
    pending: Option<PendingDraft>,
    unattached: Option<Box<mail::Unattached>>,
    panel: Option<Box<mail::Panel>>,
    all: Vec<Entry>,
    origin: Option<store::Origin>,
    sources: HashMap<Id, Vec<store::Evidence>>,
    failed: HashSet<Id>,
    filed: Option<Id>,
}

#[derive(Debug, Eq, PartialEq)]
struct PendingDraft {
    id: RequestId,
    summary: String,
    success: &'static str,
}

impl Inbox {
    pub(super) fn editing(&self) -> bool {
        self.panel.is_some()
    }
    fn selected(&self) -> Option<&Entry> {
        self.rows.get(self.index)
    }
    pub(super) fn current(&self, desk: &Desk) -> bool {
        self.scope == Some(desk.scope) && self.cursor.as_ref() == Some(&desk.view.cursor)
    }
    pub(super) fn count(&self, desk: &Desk) -> Option<usize> {
        self.current(desk).then_some(if self.origin.is_some() {
            self.all.len()
        } else {
            self.rows.len()
        })
    }
    pub(super) fn frozen(&self) -> bool {
        self.pending.is_some()
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Edit {
    Capture(String),
    File(Id, Option<TimeBlock>),
}

impl Edit {
    fn success(&self) -> &'static str {
        match self {
            Self::Capture(_) => "已收进收件箱",
            Self::File(_, None) => "已转为工作",
            Self::File(_, Some(_)) => "已转为工作并排期",
        }
    }

    fn summary(&self, ui: &Ui) -> String {
        let (id, block) = match self {
            Self::Capture(text) => return escaped(text),
            Self::File(id, block) => (id, block),
        };
        let target = ui
            .inbox
            .rows
            .iter()
            .find(|e| e.id == *id)
            .map_or_else(|| id.to_string(), |e| escaped(&e.title));
        if let Some(block) = block {
            let start = block.start.with_timezone(&ui.desk.zone);
            let end = block.end.with_timezone(&ui.desk.zone);
            format!(
                "{} – {} · {target}",
                start.format("%F %R"),
                end.format("%F %R")
            )
        } else {
            format!("转为工作 · {target}")
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Outcome {
    Pending(RequestId),
    Saved,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Request {
    scope: Id,
    seen: Cursor,
    edit: Option<Edit>,
    loaded: Option<Inbox>,
    outcome: Option<Outcome>,
    job: Option<Box<mail::Job>>,
}

impl Request {
    fn send(desk: &Desk, edit: Option<Edit>) -> Action {
        Action::Send(Submission::Inbox(Box::new(Self {
            scope: desk.scope,
            seen: desk.view.cursor.clone(),
            edit,
            loaded: None,
            outcome: None,
            job: None,
        })))
    }

    pub(super) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        ensure!(
            self.scope == desk.scope && self.seen == desk.view.cursor,
            "收件箱已变化，按 r 重读"
        );
        if let Some(job) = &mut self.job {
            return job.run(desk, &self.seen);
        }
        if let Some(edit) = &self.edit {
            // A different write may already be waiting for a receipt. Only
            // bind a marker created by this dispatch to the current form.
            ensure!(
                desk.write_status() == WriteStatus::Ready,
                "请先核对上次写入并刷新工作台"
            );
            match edit {
                Edit::Capture(title) => desk.capture_inbox(self.scope, &self.seen, title)?,
                Edit::File(id, None) => desk.file_inbox(self.scope, &self.seen, *id)?,
                Edit::File(id, Some(block)) => {
                    desk.schedule_inbox(self.scope, &self.seen, *id, *block)?
                }
            }
            if let Some(pending) = desk.pending_write() {
                self.outcome = Some(Outcome::Pending(pending.id()));
                return Ok(());
            }
            self.outcome = Some(Outcome::Saved);
            if desk.write_needs_refresh() {
                return Ok(());
            }
        }
        let env = desk.environment().context("无法读取收件箱，按 r 重试")?;
        let mut loaded = Inbox::from_inventory(env, self.scope);
        loaded.read_sources(desk);
        self.loaded = Some(loaded);
        Ok(())
    }
}

impl Inbox {
    pub(super) fn from_inventory(env: mcbtodo_client::desk::Environment, scope: Id) -> Self {
        let collected: HashSet<Id> = env
            .members
            .iter()
            .filter(|m| m.scope == scope)
            .map(|m| m.item)
            .collect();
        let mut rows: Vec<_> = env
            .items
            .into_iter()
            .filter(|w| w.inbox && (w.home == scope || collected.contains(&w.id)))
            .map(|w| Entry {
                id: w.id,
                home: w.home,
                title: w.title,
            })
            .collect();
        rows.sort_by_key(|e| (e.home != scope, e.home));
        Self {
            scope: Some(scope),
            cursor: Some(env.cursor),
            rows,
            ..Default::default()
        }
    }

    pub(super) fn titles(&self) -> impl Iterator<Item = (Id, &str)> {
        let entries = if self.origin.is_some() {
            &self.all
        } else {
            &self.rows
        };
        entries.iter().map(|e| (e.id, e.title.as_str()))
    }

    // Search may refresh the inventory. It never acknowledges an earlier write.
    pub(super) fn refresh_titles(&mut self, mut loaded: Self) {
        let id = self.selected().map(|e| e.id);
        loaded.pending = self.pending.take();
        loaded.unattached = self.unattached.take();
        loaded.filed = self.filed;
        if loaded.cursor == self.cursor && loaded.scope == self.scope {
            loaded.sources = std::mem::take(&mut self.sources);
            loaded.failed = std::mem::take(&mut self.failed);
            loaded.apply(self.origin);
        }
        loaded.index = loaded
            .rows
            .iter()
            .position(|e| Some(e.id) == id)
            .unwrap_or_default();
        *self = loaded;
    }

    pub(super) fn select(&mut self, id: Id) -> bool {
        self.apply(None);
        let Some(index) = self.rows.iter().position(|e| e.id == id) else {
            return false;
        };
        self.index = index;
        true
    }
}

pub(super) fn submit(desk: &Desk, field: Field, text: &str) -> Result<Action> {
    ensure!(
        desk.write_status() == WriteStatus::Ready,
        "请先核对上次写入并刷新工作台"
    );
    let edit = match field {
        Field::Capture => Edit::Capture(text.into()),
        Field::File(id) => Edit::File(id, None),
        Field::FileAt(id) => {
            let DeskAction::Schedule { mut start, end } = DeskAction::schedule(text)? else {
                unreachable!()
            };
            if !start.contains('T') {
                start = format!("{}T{start}", desk.view.date);
            }
            let block = mcbtodo_domain::edit::parse_block(&start, &end, desk.zone)
                .map_err(anyhow::Error::msg)?;
            Edit::File(
                id,
                Some(TimeBlock {
                    start: block.start_utc(),
                    end: block.end_utc(),
                }),
            )
        }
        _ => unreachable!(),
    };
    Ok(Request::send(desk, Some(edit)))
}

impl Ui {
    pub(super) fn load_inbox(&self) -> Action {
        Request::send(&self.desk, None)
    }

    pub(super) fn accept_inbox(&mut self, request: Request) {
        if request.scope != self.desk.scope {
            return;
        }
        if let Some(job) = request.job {
            job.receive(self, request.seen);
            return;
        }
        if let (Some(edit), Some(outcome)) = (request.edit, request.outcome) {
            match outcome {
                Outcome::Saved => {
                    if let Some(error) = self.error.take() {
                        self.error = Some(format!("已保存，按 r 重读收件箱 · {error}"));
                    }
                    self.inbox.cursor = None;
                    self.composer = None;
                    self.feedback = Some(edit.success().into());
                    if let Edit::File(id, _) = edit {
                        self.inbox.filed = Some(id);
                    }
                }
                Outcome::Pending(id) => {
                    self.inbox.pending = Some(PendingDraft {
                        id,
                        summary: edit.summary(self),
                        success: edit.success(),
                    });
                    self.feedback = Some("收件结果待核对，请勿重复提交".into());
                }
            }
        }
        if let Some(mut loaded) = request.loaded
            && loaded.current(&self.desk)
        {
            loaded.apply(self.inbox.origin);
            loaded.filed = self.inbox.filed;
            loaded.unattached = self
                .inbox
                .unattached
                .take()
                .filter(|v| v.current(&self.desk));
            let selected = self.inbox.selected().map(|e| e.id);
            loaded.index = loaded
                .rows
                .iter()
                .position(|e| Some(e.id) == selected)
                .unwrap_or_else(|| self.inbox.index.min(loaded.rows.len().saturating_sub(1)));
            // A read cannot resolve an uncertain delivery. If another
            // window retired the marker without a receipt, only release
            // this form after Esc and an explicit, successful reread.
            if self.inbox_frozen()
                || self.desk.write_status() != WriteStatus::Ready
                || self
                    .inbox
                    .pending
                    .as_ref()
                    .is_some_and(|draft| Some(draft.id) == self.desk.last_acknowledged_write())
            {
                loaded.pending = self.inbox.pending.take();
            } else if self.inbox.frozen() {
                self.feedback = Some("上次收件结果未确认，请核对列表，勿重复提交".into());
            }
            self.inbox = loaded;
        }
    }

    pub(super) fn inbox_frozen(&self) -> bool {
        self.inbox.frozen()
            && matches!(
                self.composer.as_ref().and_then(|input| input.field),
                Some(Field::Capture | Field::File(_) | Field::FileAt(_))
            )
    }

    pub(super) fn close_inbox_editor(&mut self) {
        if self.inbox_frozen() {
            self.composer = None;
            self.error = None;
        }
    }

    pub(super) fn reconcile_inbox(&mut self) {
        if let Some(id) = self.desk.last_acknowledged_write() {
            self.accept_inbox_receipt(id);
        }
    }

    fn accept_inbox_receipt(&mut self, id: RequestId) {
        let Some(draft) = self.inbox.pending.as_ref().filter(|draft| draft.id == id) else {
            return;
        };
        if self.page == Page::Inbox && !self.chat {
            self.feedback = Some(format!("{} · r 重读收件箱", draft.success));
        }
        self.close_inbox_editor();
        self.inbox.pending = None;
        self.inbox.cursor = None;
    }

    pub(super) fn inbox_key(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        match key.code {
            Char('r') => return self.load_inbox(),
            _ if !self.inbox.current(&self.desk) => {
                self.error = Some("收件箱已变化，按 r 重读".into())
            }
            Enter if key.kind == KeyEventKind::Press => return mail::open(self),
            Char('F') => self.inbox.filter(),
            Char('o') => {
                if let Some(id) = self.inbox.filed
                    && self
                        .desk
                        .view
                        .rows
                        .iter()
                        .any(|r| r.item.id == id && !r.item.inbox)
                {
                    self.open(Page::Items);
                    self.reveal_item(Some(id));
                    self.rebuild(Some(id));
                    self.inspect = true;
                }
            }
            Char('a' | 'A' | 'f' | 't' | 'u' | 'U') if !self.desk.can_write_work() => {
                self.error = Some("当前范围没有写入权限".into())
            }
            Char('a' | 'A' | 'f' | 't' | 'u' | 'U') if self.inbox.frozen() => {
                self.error = Some("上次收件结果未确认，按 r 核对，勿重复提交".into())
            }
            Char('a' | 'A' | 'f' | 't' | 'u' | 'U')
                if self.desk.write_status() != WriteStatus::Ready =>
            {
                self.error = Some("请先核对上次写入并刷新工作台".into())
            }
            Char('a' | 'A') => return self.edit(Field::Capture),
            Char('u' | 'U') if self.inbox.unattached.is_some() => {
                self.error = Some("上次导入的原文还在本窗口，请打开正确的收件按 P 补录".into())
            }
            Char('u' | 'U') if key.kind == KeyEventKind::Press => {
                return mail::import(self, key.code == Char('U'));
            }
            Char('f' | 't') if key.kind == KeyEventKind::Press => {
                if let Some(entry) = self.inbox.selected() {
                    let field = if key.code == Char('t') {
                        Field::FileAt(entry.id)
                    } else {
                        Field::File(entry.id)
                    };
                    let target = escaped(&entry.title);
                    let action = self.edit(field);
                    if let Some(editor) = &mut self.composer {
                        editor.target = Some(target);
                        if matches!(field, Field::File(_)) {
                            editor.text = format!(
                                "转为工作 · {}",
                                editor.target.as_deref().unwrap_or_default()
                            );
                        }
                    }
                    return action;
                }
            }
            _ => super::super::workbench::move_cursor(
                &mut self.inbox.index,
                self.inbox.rows.len(),
                key.code,
            ),
        }
        Action::Draw
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let inbox = &ui.inbox;
    if let Some(panel) = &inbox.panel {
        return panel.draw(frame, area, ui, theme);
    }
    let area = if let Some(draft) = &inbox.pending {
        let [notice, summary, body] = Layout::vertical([Length(1), Length(1), Min(0)]).areas(area);
        let notice_text = if ui.inbox_frozen() {
            " 结果待核对 · Esc 关闭，勿重复提交"
        } else {
            " 结果待核对 · r 重读，勿重复提交"
        };
        frame.render_widget(Span::styled(notice_text, theme.warning()), notice);
        frame.render_widget(
            Span::styled(format!(" {}", draft.summary), theme.secondary()),
            summary,
        );
        body
    } else {
        area
    };
    if !inbox.current(&ui.desk) {
        frame.render_widget(
            Span::styled(
                if ui.busy {
                    " 正在读取收件箱…"
                } else {
                    " 收件已变化 · r 重读"
                },
                theme.muted(),
            ),
            area,
        );
        return;
    }
    let area = if inbox.unattached.is_some() || !inbox.failed.is_empty() {
        let [notice, body] = Layout::vertical([Length(1), Min(0)]).areas(area);
        let msg = if inbox.unattached.is_some() {
            " 有原文待补录 · 打开正确的收件后按 P 核对"
        } else {
            " 部分本机原文读取失败，请检查原文件并按 r 重读"
        };
        frame.render_widget(Span::styled(msg, theme.warning()), notice);
        body
    } else {
        area
    };
    let [head, body] = Layout::vertical([Length(u16::from(area.height > 3)), Min(1)]).areas(area);
    frame.render_widget(
        Line::from(vec![
            Span::styled(
                format!(
                    " 待整理  {} · {}   ",
                    inbox.rows.len(),
                    inbox.origin.map_or("全部收件", store::Origin::label)
                ),
                theme.title(),
            ),
            Span::styled(
                if head.width >= 38 {
                    "Enter 详情 · F 来源 · u 导入 · U 示例 · o 查看转换结果"
                } else {
                    ""
                },
                theme.muted(),
            ),
        ]),
        head,
    );
    if inbox.rows.is_empty() {
        let hint = if ui.desk.can_write_work()
            && !inbox.frozen()
            && ui.desk.write_status() == WriteStatus::Ready
        {
            " 收件箱为空 · 按 a 记一条想法"
        } else {
            " 暂无收件"
        };
        frame.render_widget(Span::styled(hint, theme.secondary()), body);
        return;
    }
    let start = inbox
        .index
        .saturating_sub(body.height as usize / 2)
        .min(inbox.rows.len().saturating_sub(body.height as usize));
    let lines: Vec<_> = inbox
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(body.height as usize)
        .map(|(i, e)| {
            let mark = if i == inbox.index { "›" } else { " " };
            let provenance = if e.home == ui.desk.scope {
                "本范围"
            } else {
                "已收录"
            };
            Line::styled(
                format!("{mark} {provenance}   {}", escaped(&e.title)),
                if i == inbox.index {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), body);
}
