//! Journal, documents and membership use a single authorized inventory. Reads
//! travel through the desk worker, including the exact revision of a document.
use super::{Action, Desk, Id, Page, ReviewViewport, Submission, Theme, Ui, items::code};
use crate::tui::daily::escaped;
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::desk::{
    Environment, WriteStatus,
    environment::ResourceEdit,
    journal::{Entry, Page as Sheet, Period, Scale},
};
use mcbtodo_domain::workspace::Cursor;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Padding, Paragraph},
};

mod directory;
mod drafts;
mod editor;
mod graph;
mod history;
mod journal;
mod links;
mod manage;
mod sets;
mod tabs;
#[cfg(test)]
mod tests;

const SCALES: [Scale; 4] = [Scale::Day, Scale::Week, Scale::Month, Scale::Year];
const SHEETS: [Sheet; 3] = [Sheet::Note, Sheet::Plan, Sheet::Review];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Journal(Period, Sheet),
    Directory,
    Object(Id),
}

impl Target {
    fn id(self, scope: Id) -> Option<Id> {
        match self {
            Target::Directory => None,
            Target::Journal(period, sheet) => Some(period.id(scope, sheet)),
            Target::Object(id) => Some(id),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    identity: (Id, Option<Id>),
    scope: Id,
    inventory: Environment,
    target: Target,
    reading: journal::Reading,
    body: String,
}

impl Snapshot {
    fn read(desk: &Desk, target: Target, chosen: Option<Id>) -> Result<Self> {
        let scope = desk.scope;
        let inventory = desk.environment()?;
        let mut reading = journal::Reading::default();
        let body = match target {
            Target::Journal(period, sheet) => {
                let (loaded, body) =
                    journal::Reading::read(desk, &inventory, period, sheet, chosen)?;
                reading = loaded;
                body
            }
            Target::Object(id) => {
                if let Some(doc) = inventory.resources.iter().find(|doc| doc.id == id) {
                    desk.read_resource(id, doc.revision)?
                } else {
                    directory::details(&inventory, id)
                }
            }
            Target::Directory => String::new(),
        };
        Ok(Self {
            identity: (desk.user_id(), desk.session_id()),
            scope,
            inventory,
            target,
            reading,
            body,
        })
    }

    fn id(&self) -> Option<Id> {
        self.reading
            .selected
            .map(|e| e.id)
            .or_else(|| self.target.id(self.scope))
    }

    fn current(&self, desk: &Desk) -> bool {
        self.identity == (desk.user_id(), desk.session_id())
            && self.scope == desk.scope
            && self.inventory.cursor == desk.view.cursor
            && self.inventory.date == desk.view.date
    }

    // Ctrl+R can keep a draft through unrelated workspace updates only.
    // Even identical text does not prove the same revision or membership.
    fn same_document(&self, next: &Self) -> bool {
        let Some(id) = self.id() else {
            return false;
        };
        let revision = |s: &Self| {
            s.inventory
                .resources
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.revision)
        };
        self.identity == next.identity
            && self.target == next.target
            && self.id() == next.id()
            && self.scope == next.scope
            && self.inventory.cursor.root == next.inventory.cursor.root
            && self.inventory.cursor.epoch == next.inventory.cursor.epoch
            && self.inventory.date == next.inventory.date
            && next.editable()
            && revision(self) == revision(next)
    }

    fn editable(&self) -> bool {
        self.inventory.editable
            && match self.target {
                Target::Directory => false,
                Target::Journal(..) => true,
                Target::Object(id) => self.inventory.resources.iter().any(|doc| {
                    doc.id == id
                        && doc.home == self.scope
                        && matches!(doc.media.as_str(), "text/markdown" | "text/plain")
                }),
            }
    }

    fn revision(&self, text: String) -> Result<ResourceEdit> {
        ensure!(self.editable(), "当前页面只读");
        if let Some(entry) = self.reading.selected {
            return entry.put(&self.inventory, self.scope, text);
        }
        match self.target {
            Target::Journal(period, sheet) => period.put(&self.inventory, self.scope, sheet, text),
            Target::Object(id) => {
                let doc = self
                    .inventory
                    .resources
                    .iter()
                    .find(|r| r.id == id)
                    .context("文档不可见")?;
                Ok(ResourceEdit::Revise {
                    expected_revision: Some(doc.revision),
                    home: self.scope,
                    id,
                    media: doc.media.clone(),
                    text,
                })
            }
            Target::Directory => anyhow::bail!("请先打开文档"),
        }
    }
}

// Keep the reply on the same serial request as the displayed scope, day and
// cursor. A failed read after an acknowledged save must never trigger a retry.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Request {
    identity: (Id, Option<Id>),
    scope: Id,
    cursor: Cursor,
    date: NaiveDate,
    target: Target,
    chosen: Option<Id>,
    edit: Option<ResourceEdit>,
    saved: bool,
    snapshot: Option<Snapshot>,
    after: After,
}

#[derive(Debug, PartialEq, Eq)]
enum After {
    Resume { copy: bool },
    Display,
    Edit,
    Today(Scale, Sheet),
    Graph,
    Sources(Id),
    Travel(bool, history::Visit, Option<history::Position>),
    Follow(history::Position),
    Preview,
}

impl Request {
    pub(super) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        ensure!(
            (desk.user_id(), desk.session_id()) == self.identity
                && (desk.scope, &desk.view.cursor, desk.view.date)
                    == (self.scope, &self.cursor, self.date),
            "工作区已变化，请重新读取"
        );
        if let Some(edit) = &self.edit {
            desk.edit_resource(self.cursor.clone(), edit.clone())?;
            if desk.pending_write().is_some() {
                return Ok(());
            }
            self.saved = true;
            if desk.write_needs_refresh() {
                return Ok(());
            }
        } else if let After::Today(scale, sheet) = self.after {
            desk.set_day(None)?;
            self.target = Target::Journal(Period::new(scale, desk.view.date)?, sheet);
        }
        self.snapshot = Some(Snapshot::read(desk, self.target, self.chosen).with_context(
            || {
                if self.saved {
                    "已保存，按 r 重新读取"
                } else {
                    "载入失败，按 r 重读"
                }
            },
        )?);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Library {
    references: links::Index,
    trail: history::Trail,
    tabs: tabs::Tabs,
    shelves: tabs::Shelves,
    tray: drafts::Tray,
    graph: Option<graph::Overlay>,
    snapshot: Option<Snapshot>,
    directory: directory::Directory,
    // A journal may look at an older month without pinning the whole desk.
    anchor: Option<NaiveDate>,
    scale: usize,
    sheet: usize,
    viewport: ReviewViewport,
    editor: Option<editor::Editor>,
    discarding: bool,
    purpose: manage::Purpose,
    dialog: Option<manage::Dialog>,
    pending: Option<mcbtodo_client::RequestId>,
}

impl Library {
    // This hook runs after replacing the desk. Only IDs and scroll positions
    // may cross a scope change. Re-authorize titles and revisions on arrival.
    pub(super) fn reset(&mut self, desk: &Desk) {
        let old = std::mem::take(self);
        self.shelves = old.shelves;
        self.tabs = self.shelves.switch(desk, old.tabs);
    }
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some() || self.dialog.is_some() || self.graph.is_some() || self.tray.active()
    }

    fn close(&mut self) {
        self.graph = None;
        self.dialog = None;
        self.editor = None;
        self.discarding = false;
        self.purpose = manage::Purpose::default();
        self.pending = None;
    }

    fn current(&self, desk: &Desk) -> Option<&Snapshot> {
        self.snapshot.as_ref().filter(|s| s.current(desk))
    }
}

fn send(ui: &Ui, target: Target, edit: Option<ResourceEdit>) -> Action {
    let chosen = match &edit {
        Some(ResourceEdit::Revise { id, .. }) => Some(*id),
        _ => ui
            .library
            .snapshot
            .as_ref()
            .filter(|s| s.target == target)
            .and_then(Snapshot::id),
    };
    request(ui, target, chosen, edit)
}

fn request(ui: &Ui, target: Target, chosen: Option<Id>, edit: Option<ResourceEdit>) -> Action {
    submit(ui, target, chosen, edit, After::Display)
}

fn submit(
    ui: &Ui,
    target: Target,
    chosen: Option<Id>,
    edit: Option<ResourceEdit>,
    after: After,
) -> Action {
    Action::Send(Submission::Library(Box::new(Request {
        after,
        identity: (ui.desk.user_id(), ui.desk.session_id()),
        scope: ui.desk.scope,
        cursor: ui.desk.view.cursor.clone(),
        date: ui.desk.view.date,
        target,
        chosen,
        edit,
        saved: false,
        snapshot: None,
    })))
}

pub(super) fn poll(ui: &mut Ui) -> bool {
    if !ui.page.resource() || ui.offline.is_some() || ui.busy {
        return false;
    }
    let book = &mut ui.library;
    let Some(s) = book.snapshot.as_ref().filter(|s| s.current(&ui.desk)) else {
        return false;
    };
    if s.id().is_none() && book.dialog.is_none() {
        return false;
    }
    book.references.poll(s, &ui.desk)
}
pub(super) fn history(ui: &mut Ui, forward: bool) -> Option<Action> {
    if !ui.page.resource() || ui.library.current(&ui.desk).is_none() {
        return None;
    }
    let visit = ui.library.trail.next(forward)?;
    let map = match &ui.library.dialog {
        Some(manage::Dialog::Map(map)) => Some(map.place),
        _ if ui.library.editing() => return None,
        _ => None,
    };
    ui.library.dialog = None;
    Some(submit(
        ui,
        visit.target,
        visit.chosen,
        None,
        After::Travel(forward, visit, map),
    ))
}

pub(super) fn sources(ui: &mut Ui) -> Action {
    let Some(work) = super::canvas::target(ui) else {
        ui.error = Some("请先选择工作".into());
        return Action::Draw;
    };
    exit_graph(ui);
    ui.open(Page::Library);
    submit(ui, Target::Directory, None, None, After::Sources(work))
}

pub(super) fn graph(ui: &mut Ui) -> Action {
    ui.inspect = false;
    submit(ui, Target::Directory, None, None, After::Graph)
}

pub(super) fn collections(ui: &mut Ui) -> Action {
    exit_graph(ui);
    ui.library.directory.collection();
    ui.open(Page::Library)
}

fn schedule_trial(ui: &mut Ui, id: Id) -> Action {
    if ui.offline.is_some()
        || ui.desk.confirm
        || !ui.batch.ids.is_empty()
        || !ui.desk.can_write_work()
    {
        ui.error = Some("请先连接工作区、退出多选并核对当前范围写入权限".into());
        return Action::Draw;
    }
    let Some(snapshot) = ui.library.current(&ui.desk) else {
        ui.error = Some("试排已失效，请重新选择工作".into());
        return Action::Draw;
    };
    let env = &snapshot.inventory;
    if !sets::Comparison::candidate(env, id)
        || !ui.desk.view.rows.iter().any(|r| {
            r.item.id == id
                && !r.today
                && !r.item.inbox
                && r.item.status.is_active()
                && env.items.iter().any(|w| w.id == id && w.rev == r.item.rev)
        })
    {
        ui.error = Some("工作不在当前看板或试排已失效，请到归属范围重新选择".into());
        return Action::Draw;
    }
    if ui.page == Page::Graph {
        exit_graph(ui);
        ui.inspect = true;
    } else {
        ui.open(Page::Items);
        ui.reveal_item(Some(id));
    }
    ui.rebuild(Some(id));
    super::calendar::schedule_trial(ui, id)
}

pub(super) fn directory_key(ui: &mut Ui, key: KeyCode) -> Option<Action> {
    let s = ui.library.current(&ui.desk)?;
    if ui.page != Page::Library || s.target != Target::Directory {
        return None;
    }
    let dir = &ui.library.directory;
    match key {
        KeyCode::Char(' ') if dir.collection_tab() || dir.comparing() => {
            let book = &mut ui.library;
            book.directory.key(book.snapshot.as_ref()?, key);
            Some(Action::Draw)
        }
        KeyCode::Char('E') if dir.collection_tab() => {
            Some(dir.group().map_or(Action::Draw, |id| {
                Action::control(super::DeskAction::Scope(id))
            }))
        }
        KeyCode::Char('+' | '-') if dir.other_collection() => {
            ui.error = Some("当前为其他范围的收录表，请按 E 进入该集合再管理收录".into());
            Some(Action::Draw)
        }
        KeyCode::Char('P') if dir.comparing() => {
            let Some(id) = dir.trial() else {
                ui.error = Some("请先按空格试排一项工作".into());
                return Some(Action::Draw);
            };
            Some(schedule_trial(ui, id))
        }
        _ => None,
    }
}

pub(super) fn badge(ui: &Ui, id: Id) -> String {
    ui.library
        .graph
        .as_ref()
        .map_or_else(String::new, |g| g.badge(id))
}

pub(super) fn graph_hit(ui: &Ui, id: Id) -> bool {
    ui.library
        .graph
        .as_ref()
        .is_none_or(|g| g.membership(id)[2])
}
pub(super) fn exit_graph(ui: &mut Ui) {
    ui.library.graph = None;
}

pub(super) fn searchable(ui: &Ui) -> Option<(&Environment, Option<(Id, &str)>)> {
    let s = ui.library.current(&ui.desk)?;
    let document = s
        .id()
        .filter(|&id| s.inventory.resources.iter().any(|doc| doc.id == id))
        .map(|id| (id, s.body.as_str()));
    Some((&s.inventory, document))
}

pub(super) fn locate(ui: &mut Ui, id: Id) -> Action {
    ui.library.directory.selected = Some(id);
    send(ui, Target::Object(id), None)
}

fn copy_value(ui: &Ui, ids: bool) -> Result<std::borrow::Cow<'_, str>> {
    let book = &ui.library;
    if let Some(editor) = &book.editor {
        ensure!(!ids, "请在阅读页复制编号");
        ensure!(
            book.snapshot
                .as_ref()
                .is_some_and(|s| s.identity == (ui.desk.user_id(), ui.desk.session_id())
                    && s.scope == ui.desk.scope),
            "草稿不属于当前账号或范围"
        );
        return Ok(editor.text.as_str().into());
    }
    let s = book.current(&ui.desk).context("文档已变化，请重新读取")?;
    let doc = s
        .inventory
        .resources
        .iter()
        .find(|doc| Some(doc.id) == s.id())
        .context("请先打开已保存的文档")?;
    if ids {
        Ok(format!("{}\n{}", doc.id, doc.revision).into())
    } else {
        Ok(s.body.as_str().into())
    }
}

pub(super) fn copy(ui: &mut Ui, ids: bool) -> Action {
    ui.error = Some(
        match copy_value(ui, ids).and_then(|text| crate::tui::clipboard::copy_text(&text)) {
            Ok(()) => "已请求终端复制，请核对剪贴板".into(),
            Err(e) => e.to_string(),
        },
    );
    Action::Draw
}

pub(super) fn open(ui: &mut Ui) -> Action {
    ui.feedback = None;
    ui.library.snapshot = None;
    ui.library.viewport = Default::default();
    if ui.page == Page::Journal {
        let book = &ui.library;
        match Period::new(SCALES[book.scale], book.anchor.unwrap_or(ui.desk.view.date)) {
            Ok(period) => send(ui, Target::Journal(period, SHEETS[book.sheet]), None),
            Err(e) => {
                ui.error = Some(e.to_string());
                Action::Draw
            }
        }
    } else {
        send(ui, Target::Directory, None)
    }
}

pub(super) fn today(ui: &Ui) -> Action {
    let book = &ui.library;
    submit(
        ui,
        Target::Directory,
        None,
        None,
        After::Today(SCALES[book.scale], SHEETS[book.sheet]),
    )
}

pub(super) fn receive(ui: &mut Ui, reply: Option<Request>) {
    if ui.page == Page::Journal
        && reply
            .as_ref()
            .is_some_and(|r| r.saved && matches!(r.target, Target::Object(_)))
    {
        // A missing [[title]] can be drafted from a journal page. It becomes
        // an independent library tab only after the creation is acknowledged.
        ui.open(Page::Library);
    }
    let book = &mut ui.library;
    if ui.page != Page::Graph || book.current(&ui.desk).is_none() {
        book.graph = None;
    }
    // A lost reply leaves the editor visible, but frozen. Only the receipt
    // for this request can close it; an unrelated poll cannot prove success.
    if book.pending.is_some() && book.pending == ui.desk.last_acknowledged_write() {
        book.close();
        book.snapshot = None;
        ui.error = None;
        ui.feedback = ui.desk.write_notice().map(str::to_owned);
    }
    if let Some(reply) = reply {
        ui.feedback = None;
        if reply.saved {
            book.close();
            if let Some(edit) = &reply.edit {
                book.directory.after(edit);
            }
            book.snapshot = None;
            ui.feedback = ui.desk.write_notice().map(str::to_owned);
        } else if reply.edit.is_some() && book.editing() && ui.error.is_none() {
            book.pending = ui.desk.pending_write().map(|p| p.id());
        }
        if let Some(snapshot) = reply.snapshot.filter(|s| s.current(&ui.desk)) {
            if let After::Resume { copy } = reply.after {
                if let Err(error) = book.restore(&snapshot, copy) {
                    ui.error = Some(error.to_string());
                    return;
                }
                ui.inspect = false;
                ui.feedback = Some(
                    if copy {
                        "已改为新文档草稿，保存前请核对，原文和关联保留"
                    } else {
                        "已核对版本并恢复草稿，保存前请检查内容"
                    }
                    .into(),
                );
            } else if book.editing() {
                if !book
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.same_document(&snapshot))
                {
                    ui.error = Some("原文已变化，未覆盖。请先保留草稿再按 Esc".into());
                    return;
                }
                ui.feedback = Some("原文版本未变，已保留草稿。请核对后按 Ctrl+S 保存".into());
            }
            if reply.after == After::Graph && ui.page == Page::Graph {
                book.graph = Some(graph::Overlay::new(&snapshot));
            } else if let Target::Journal(period, sheet) = snapshot.target {
                if matches!(reply.after, After::Today(..)) {
                    book.anchor = None;
                } else if !period.contains(book.anchor.unwrap_or(ui.desk.view.date)) {
                    book.anchor = Some(period.start);
                }
                book.scale = SCALES.iter().position(|&s| s == period.scale).unwrap();
                book.sheet = SHEETS.iter().position(|&s| s == sheet).unwrap();
                if reply.after == After::Edit && snapshot.editable() {
                    ui.inspect = false;
                    book.editor = Some(editor::Editor::new(snapshot.body.clone()));
                }
            } else {
                book.directory.refresh(&snapshot);
            }
            if let Some(prev) = book.snapshot.as_ref()
                && prev.scope == snapshot.scope
                && prev.identity == snapshot.identity
                && matches!(
                    reply.after,
                    After::Display | After::Travel(..) | After::Preview | After::Follow(_)
                )
                && reply.edit.is_none()
            {
                let mut from = history::Visit::from(prev);
                let direction = if let After::Travel(forward, _, map) = reply.after {
                    from.map = map;
                    Some(forward)
                } else {
                    None
                };
                if let After::Follow(place) = reply.after {
                    from.map = Some(place);
                    ui.page = Page::Library;
                    ui.inspect = false;
                }
                book.trail
                    .remember(from, history::Visit::from(&snapshot), direction);
                if direction.is_some() {
                    ui.page = if matches!(snapshot.target, Target::Journal(..)) {
                        Page::Journal
                    } else {
                        Page::Library
                    };
                    ui.inspect = false;
                }
            }
            if let Some(tabs) = book.shelves.restore(&ui.desk) {
                book.tabs = tabs;
            }
            if reply.after == After::Preview
                && let Some(id) = snapshot.id()
            {
                book.tabs.preview(id);
            } else if let Target::Object(id) = snapshot.target {
                book.tabs.pin(id);
            }
            book.tabs.refresh(&snapshot);
            book.references.observe(&snapshot);
            let map = match reply.after {
                After::Sources(work) => Some(links::Map::new(
                    &snapshot,
                    &book.references,
                    Some(work),
                    None,
                )),
                After::Travel(
                    _,
                    history::Visit {
                        map: Some(place), ..
                    },
                    _,
                ) => Some(links::Map::new(
                    &snapshot,
                    &book.references,
                    None,
                    Some(place),
                )),
                _ => None,
            };
            match map {
                Some(Ok(map)) => book.dialog = Some(manage::Dialog::Map(map)),
                Some(Err(e)) => ui.error = Some(e.to_string()),
                None => {}
            }
            book.viewport = Default::default();
            book.snapshot = Some(snapshot);
        }
    }
    if book.snapshot.as_ref().is_some_and(|s| {
        s.scope != ui.desk.scope || s.identity != (ui.desk.user_id(), ui.desk.session_id())
    }) {
        *book = Library::default();
    } else if !book.editing() && book.current(&ui.desk).is_none() {
        book.snapshot = None;
    }
}

fn save(ui: &mut Ui) -> Result<Action> {
    ensure!(ui.offline.is_none(), "请先按 F5 重连");
    ensure!(
        matches!(ui.desk.write_status(), WriteStatus::Ready),
        "请先核对上次保存结果"
    );
    let snapshot = ui
        .library
        .current(&ui.desk)
        .context("工作区已变化，草稿已保留，请核对后重读")?;
    let text = &ui.library.editor.as_ref().context("请先编辑")?.text;
    let (target, edit) = ui.library.purpose.change(snapshot, text.clone())?;
    if matches!(
        edit,
        ResourceEdit::Extract { .. } | ResourceEdit::Create { markdown: true, .. }
    ) {
        return manage::preview(ui, edit);
    }
    Ok(send(ui, target, Some(edit)))
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    if matches!(event, Event::Mouse(_)) && ui.library.graph.is_some() && !ui.library.tray.active() {
        return graph::input(ui, event);
    }
    if !matches!(
        event,
        Event::Key(KeyEvent {
            kind: KeyEventKind::Press | KeyEventKind::Repeat,
            ..
        }) | Event::Paste(_)
    ) {
        return Action::Draw;
    }
    ui.error = None;
    if ui.library.tray.active() {
        return drafts::input(ui, event);
    }
    if ui.library.graph.is_some() {
        return graph::input(ui, event);
    }
    if ui.library.dialog.is_some() && ui.library.pending.is_none() {
        return manage::input(ui, event);
    }
    if !matches!(
        event,
        Event::Key(KeyEvent {
            code: KeyCode::Esc,
            ..
        })
    ) {
        ui.library.discarding = false;
    }
    match event {
        Event::Key(key)
            if key.code == KeyCode::Char('y')
                && key.modifiers == KeyModifiers::CONTROL
                && key.kind == KeyEventKind::Press =>
        {
            return copy(ui, false);
        }
        Event::Key(key) if key.code == KeyCode::Esc => {
            if key.kind != KeyEventKind::Press {
                return Action::Draw;
            }
            if ui.library.pending.is_none() && !ui.library.discarding && ui.library.dirty() {
                ui.library.discarding = true;
                ui.error = Some("修改尚未保存。再按 Esc 放弃草稿，其他键继续编辑".into());
                return Action::Draw;
            }
            ui.library.close();
            if ui.library.current(&ui.desk).is_none() {
                ui.library.snapshot = None;
            }
        }
        _ if ui.library.pending.is_some() => {
            ui.error = Some("保存结果待核对，未重新提交。Esc 关闭编辑器".into());
        }
        Event::Key(key)
            if key.code == KeyCode::Char('d')
                && key.modifiers == KeyModifiers::CONTROL
                && key.kind == KeyEventKind::Press =>
        {
            match ui.library.park() {
                Ok(()) => {
                    if ui.library.current(&ui.desk).is_none() {
                        ui.library.snapshot = None;
                    }
                    ui.feedback = Some("草稿仅保存在当前窗口，按 D 继续编辑".into());
                }
                Err(e) => ui.error = Some(e.to_string()),
            }
        }
        Event::Key(key)
            if key.code == KeyCode::Char('r')
                && key.modifiers.contains(KeyModifiers::CONTROL)
                && key.kind == KeyEventKind::Press =>
        {
            if let Some(s) = &ui.library.snapshot
                && s.inventory.date == ui.desk.view.date
                && s.scope == ui.desk.scope
            {
                return send(ui, s.target, None);
            }
            ui.error = Some("范围或日期已切换，请保留草稿后按 Esc".into());
        }
        Event::Key(key)
            if matches!(key.code, KeyCode::Char('s') | KeyCode::Enter)
                && key.modifiers.contains(KeyModifiers::CONTROL)
                || key.code == KeyCode::Enter && ui.library.purpose.single_line() =>
        {
            if key.kind == KeyEventKind::Press {
                match save(ui) {
                    Ok(action) => return action,
                    Err(e) => ui.error = Some(e.to_string()),
                }
            }
        }
        Event::Key(key) => {
            if let Some(editor) = &mut ui.library.editor {
                editor.key(key);
            }
        }
        Event::Paste(text) => {
            if let Some(editor) = &mut ui.library.editor {
                editor.insert(&text.replace("\r\n", "\n").replace('\r', "\n"));
            }
        }
        _ => {}
    }
    Action::Draw
}

pub(super) fn key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    ui.feedback = None;
    if matches!(key.code, Char('{' | '}')) {
        return Some(history(ui, key.code == Char('}')).unwrap_or(Action::Draw));
    }
    if matches!(key.code, Char('*' | '~'))
        && let Some(s) = ui.library.current(&ui.desk)
    {
        if s.target == Target::Directory
            && let Some(id) = ui.library.directory.selected
            && s.inventory.resources.iter().any(|d| d.id == id)
        {
            return Some(submit(ui, Target::Object(id), None, None, After::Preview));
        }
        if let Target::Object(id) = s.target {
            ui.library.tabs.pin(id);
            ui.feedback = Some("标签已固定".into());
            return Some(Action::Draw);
        }
    }
    if key.code == Char('@') {
        if let Some((_, Some((id, _)))) = searchable(ui) {
            return Some(super::attachments::discuss(ui, id));
        }
        ui.error = Some("请先打开已保存的资料".into());
        return Some(Action::Draw);
    }
    if key.code == Char('D') {
        if !ui.library.tray.open() {
            ui.feedback = Some("当前没有暂存的文档草稿".into());
        }
        return Some(Action::Draw);
    }
    if key.code == Char('R')
        || key.code == Char('r')
            && (ui.page != Page::Journal || ui.library.current(&ui.desk).is_none())
    {
        return Some(open(ui));
    }
    if ui.page == Page::Journal && key.code == Char('t') {
        return Some(today(ui));
    }
    if key.code == Char('G')
        && let Some(s) = ui.library.current(&ui.desk)
        && let Target::Journal(period, _) = s.target
    {
        return Some(
            if period.scale == Scale::Day && period.start != ui.desk.view.date {
                ui.request_day(Some(period.start), Page::Week)
            } else {
                ui.open(Page::Week)
            },
        );
    }
    if let Char(ch @ ('i' | 'p' | 'r')) = key.code
        && let Some(s) = ui.library.current(&ui.desk)
        && let Target::Journal(period, _) = s.target
        && (ch != 'i' || period.scale != Scale::Day)
    {
        let sheet = match ch {
            'p' => Sheet::Plan,
            'r' => Sheet::Review,
            _ => Sheet::Note,
        };
        return Some(submit(
            ui,
            Target::Journal(period, sheet),
            None,
            None,
            After::Edit,
        ));
    }
    if key.code == Char('o')
        && let Some(s) = ui.library.current(&ui.desk)
    {
        match s.target {
            Target::Journal(..) => {
                if let Some(id) = s.id()
                    && s.inventory.resources.iter().any(|r| r.id == id)
                {
                    ui.open(Page::Library);
                    return Some(locate(ui, id));
                }
                ui.error = Some("本页尚无已保存的文档".into());
                return Some(Action::Draw);
            }
            Target::Object(_) => return Some(ui.open(Page::Journal)),
            _ => {}
        }
    }
    if key.code == F(4) && ui.library.current(&ui.desk).is_some() {
        return Some(ui.navigate(key));
    }
    if let Some(result) = manage::key(ui, key.code) {
        return Some(result.unwrap_or_else(|e| {
            ui.error = Some(e.to_string());
            Action::Draw
        }));
    }
    let book = &mut ui.library;
    let Some(snapshot) = book.snapshot.as_mut().filter(|s| s.current(&ui.desk)) else {
        return match key.code {
            Esc => None,
            Enter => Some(open(ui)),
            _ => Some(Action::Draw),
        };
    };
    match snapshot.target {
        Target::Journal(period, sheet) => {
            if let Char(ch @ (',' | '.')) = key.code
                && let Some(id) = snapshot.reading.step(ch == '.')
            {
                return Some(request(ui, Target::Journal(period, sheet), Some(id), None));
            }
            let anchor = book.anchor.unwrap_or(ui.desk.view.date);
            let next = match key.code {
                Tab | Right => Some((period, SHEETS[(book.sheet + 1) % 3])),
                BackTab | Left => Some((period, SHEETS[(book.sheet + 2) % 3])),
                Char('h' | '[') => period.step(-1).map(|p| (p, Sheet::Note)),
                Char('l' | ']') => period.step(1).map(|p| (p, Sheet::Note)),
                Char(n @ '1'..='4') => Period::new(SCALES[n as usize - '1' as usize], anchor)
                    .ok()
                    .map(|p| (p, sheet)),
                Char(n @ '5'..='7') => Period::new(SCALES[n as usize - '4' as usize], anchor)
                    .ok()
                    .map(|p| (p, sheet)),
                Esc => return None,
                _ => {
                    book.viewport.scroll(key.code);
                    return Some(Action::Draw);
                }
            };
            if let Some((period, sheet)) = next {
                return Some(send(ui, Target::Journal(period, sheet), None));
            }
            ui.error = Some("日期超出范围".into());
        }
        Target::Object(_) | Target::Directory
            if matches!(key.code, Char('[' | ']'))
                && let Some(id) = book.tabs.step(snapshot.id(), key.code == Char(']')) =>
        {
            return Some(locate(ui, id));
        }
        Target::Object(id) if key.code == Esc || key.code == Char('X') => {
            if key.code == Char('X') {
                book.tabs.close(id);
            }
            snapshot.target = Target::Directory;
            snapshot.body.clear();
        }
        Target::Object(_) => book
            .tabs
            .viewport(snapshot.target)
            .unwrap_or(&book.viewport)
            .scroll(key.code),
        Target::Directory if key.code == Esc => return None,
        Target::Directory => {
            if let Some(id) = book.directory.key(snapshot, key.code) {
                return Some(send(ui, Target::Object(id), None));
            }
        }
    }
    Some(Action::Draw)
}

pub(super) fn hint(ui: &Ui) -> &'static str {
    if ui.library.tray.active() {
        return ui.library.tray.hint();
    }
    if ui.library.graph.is_some() {
        return "a/b 换组 · . 运算 · r 引用 · 空格 试排或撤销 · Enter 跟随 · G/Esc 隐藏";
    }
    let compact = !ui.wide.get();
    if ui.library.editing() {
        if ui.library.discarding {
            return "再按 Esc 放弃草稿，其他键继续编辑";
        }
        if ui.library.pending.is_some() {
            return "保存结果待核对 · Ctrl+Y 复制草稿 · Esc 关闭编辑器";
        }
        if let Some(dialog) = &ui.library.dialog {
            return dialog.hint();
        }
        if ui.library.current(&ui.desk).is_none() {
            return "Ctrl+Y 复制草稿 · Ctrl+R 核对原文 · Ctrl+D 保留草稿 · Esc 放弃草稿";
        }
        if compact {
            return "Ctrl+S 保存 Ctrl+D 暂存";
        }
        if ui.library.purpose.single_line() {
            return "Enter 继续 · Esc 取消";
        }
        return "Ctrl+S 保存 · Ctrl+Enter 保存 · Ctrl+D 暂存 · Ctrl+Y 复制草稿 · Enter 换行 · Esc 放弃编辑";
    }
    let Some(snapshot) = ui.library.current(&ui.desk) else {
        return "r 重读 · Esc 返回";
    };
    if ui.inspect {
        return "F4 / Esc 返回";
    }
    if compact {
        return match snapshot.target {
            Target::Directory => "Enter 打开 Tab 换类 F4",
            Target::Object(_) if snapshot.editable() => "e 编辑 F4 详情 Esc 返回",
            Target::Object(_) => "F4 详情 Esc 返回",
            Target::Journal(..) if snapshot.editable() => "e 编辑 Tab 换页 h/l 翻期",
            Target::Journal(..) => "只读 Tab 换页 h/l 翻期",
        };
    }
    match snapshot.target {
        Target::Directory if ui.library.directory.comparing() => {
            "d/g/u 轮换 A/C/D · , 对照 · . 运算 · = 排他 · f 结果 · w 分组 · ! 试排或撤销"
        }
        Target::Directory if snapshot.inventory.editable => {
            "Enter 打开 · ~ 预览 · Tab 换类 · a 文档 · n 子范围 · + 收录 · - 移出 · M 移动 · v 说明"
        }
        Target::Directory => "Enter 打开 · Tab 切换分类 · ↑↓ 选择 · r 刷新 · Esc 返回",
        Target::Object(_) if snapshot.editable() => {
            "e 编辑 · # 大纲 · g 引用 · w 工作 · y 选段 · x 提取 · K 清单 · Ctrl+Y 复制 · Alt+Y 编号 · [ ] 标签 · * 固定 · X 关闭"
        }
        Target::Object(_) => {
            "↑↓ 滚动 · # 大纲 · g 引用 · w 工作 · y 选段 · Ctrl+Y 复制 · Alt+Y 编号 · Esc 返回目录"
        }
        Target::Journal(..) if snapshot.editable() => {
            "e 编辑 · Tab 换页 · i 记录 · p 计划 · r 复盘 · t 今天 · G 周历 · Ctrl+Y 复制 · Alt+Y 编号 · # 大纲 · g 引用 · y 选段 · x 提取工作"
        }
        Target::Journal(..) => {
            "只读 · Tab 换页 · 1–4 日周月年 · h/l 翻页 · G 周历 · y 选段 · Ctrl+Y 复制 · Alt+Y 编号 · R 刷新"
        }
    }
}

fn visible(body: &str) -> String {
    body.split('\n').map(escaped).collect::<Vec<_>>().join("\n")
}

fn inspector(theme: Theme) -> Block<'static> {
    Block::new()
        .borders(Borders::LEFT)
        .border_style(Style::new().fg(theme.border))
        .padding(Padding::horizontal(1))
}

fn panels(ui: &Ui, area: Rect, width: u16) -> [Rect; 2] {
    let wide = area.width >= 76.max(width + 38) && area.height >= 4;
    ui.wide.set(wide);
    if ui.inspect {
        [Rect::default(), area]
    } else {
        let side = if wide && !ui.hide_details { width } else { 0 };
        Layout::horizontal([Min(1), Length(side)]).areas(area)
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    if area.is_empty() {
        return;
    }
    let book = &ui.library;
    if book.tray.active() {
        return book.tray.draw(frame, area, theme);
    }
    let area = if book.tray.count() > 0 && area.height >= 5 && !book.editing() {
        let [head, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
        frame.render_widget(
            Span::styled(
                format!(" D 继续草稿  {}  ·  仅保存在当前窗口", book.tray.count()),
                theme.warning(),
            ),
            head,
        );
        body
    } else {
        area
    };
    let Some(s) = book.snapshot.as_ref() else {
        let msg = if ui.busy {
            " 正在读取…"
        } else {
            " 按 r 读取最新内容"
        };
        frame.render_widget(Span::styled(msg, theme.muted()), area);
        return;
    };
    if let Some(graph) = &book.graph {
        return graph.draw(frame, area, ui, s, theme);
    }
    if let Some(dialog) = &book.dialog {
        return dialog.draw(frame, area, s, &book.references, theme);
    }
    if let Some(editor) = &book.editor
        && let Some(title) = book.purpose.title()
    {
        let [header, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
        frame.render_widget(Span::styled(title, theme.accent()), header);
        return editor.draw(frame, body, theme);
    }
    let area = if ui.page == Page::Library {
        book.tabs.draw(frame, area, s, theme)
    } else {
        area
    };
    let title = match s.target {
        Target::Directory => return book.directory.draw(frame, area, s, ui, theme),
        Target::Journal(period, sheet) => {
            if area.width < 46 && period.scale == Scale::Day {
                format!(" 日{}  1–4 日周月年", sheet.label())
            } else if area.width < 46 {
                format!(
                    " {}{} · {}",
                    period.scale.label(),
                    sheet.label(),
                    period.start
                )
            } else {
                format!(
                    " {}  ·  {}{}  ",
                    period.title(),
                    period.scale.label(),
                    sheet.label()
                )
            }
        }
        Target::Object(id) => format!(" {}  {}", code(id), directory::label(&s.inventory, id)),
    };
    let [header, body] =
        Layout::vertical([Length(u16::from(area.height >= 2)), Min(1)]).areas(area);
    let mut spans = vec![Span::styled(title, theme.title())];
    if let Target::Journal(period, sheet) = s.target
        && area.width >= 65
    {
        for scale in SCALES {
            spans.push(Span::styled(
                format!(" {} ", scale.label()),
                if scale == period.scale {
                    theme.selected()
                } else {
                    theme.muted()
                },
            ));
        }
        spans.push(Span::raw("  "));
        for value in SHEETS {
            spans.push(Span::styled(
                format!(" {} ", value.label()),
                if sheet == value {
                    theme.selected()
                } else {
                    theme.muted()
                },
            ));
        }
        spans.push(Span::styled("  u 本期概览", theme.accent()));
    }
    frame.render_widget(Line::from(spans), header);
    let body = if let Some(caption) = s.reading.caption(&ui.desk)
        && body.height >= 3
    {
        let [caption_row, rest] = Layout::vertical([Length(1), Min(1)]).areas(body);
        frame.render_widget(Span::styled(caption, theme.accent()), caption_row);
        rest
    } else {
        body
    };
    let [mut main, side] = panels(ui, body, 28);
    if main.width >= 38 && main.height >= 8 {
        main = main.inner(ratatui::layout::Margin {
            horizontal: 2,
            vertical: 1,
        });
    }
    if let Some(editor) = &book.editor {
        editor.draw(frame, main, theme);
    } else {
        let text = if !s.body.is_empty() {
            visible(&s.body)
        } else if s.editable() {
            "按 e 开始书写".to_owned()
        } else {
            "暂无可见内容".to_owned()
        };
        book.tabs
            .viewport(s.target)
            .unwrap_or(&book.viewport)
            .draw(frame, main, "", &text, theme);
    }
    if side.is_empty() || !s.current(&ui.desk) {
        return;
    }
    let Some(id) = s.id() else {
        return;
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("文档检查器  ", theme.title()),
        Span::styled(code(id), theme.muted()),
        Span::styled("  F4", theme.accent()),
    ])];
    if side.height >= 6 {
        lines.push(Line::default());
    }
    let mut heading = |title: &str, values: Vec<String>| {
        lines.push(Line::styled(
            format!("{title}  {}", values.len()),
            theme.accent(),
        ));
        lines.extend(
            values
                .into_iter()
                .map(|value| Line::styled(format!(" {value}"), theme.secondary())),
        );
        lines.push(Line::default());
    };
    let outline: Vec<_> =
        links::headings(book.editor.as_ref().map_or(s.body.as_str(), |e| &e.text))
            .into_iter()
            .map(|(_, label)| label)
            .collect();
    if !outline.is_empty() {
        heading("# 大纲", outline);
    }
    if let Target::Journal(period, _) = s.target {
        let linked = directory::related(&s.inventory, id);
        if !linked.is_empty() {
            heading("w 关联工作 · 相关对象", linked);
        }
        let items = period.items(&s.inventory, s.scope, ui.desk.zone);
        heading(
            "同期工作",
            items.iter().map(|item| escaped(&item.title)).collect(),
        );
        if let Some(activity) = &s.reading.activity {
            lines.push(Line::styled("本期发生", theme.accent()));
            lines.push(match activity {
                Ok(a) => Line::styled(
                    format!(" 完成 {}  重开 {}", a.completed, a.reopened),
                    theme.secondary(),
                ),
                Err(e) => Line::styled(format!(" {e}"), theme.warning()),
            });
        }
    } else {
        heading(
            "w 关联工作 · 相关对象",
            directory::related(&s.inventory, id),
        );
    }
    frame.render_widget(Paragraph::new(lines).block(inspector(theme)), side);
}
