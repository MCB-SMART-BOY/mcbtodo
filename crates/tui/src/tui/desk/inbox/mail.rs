//! Inbox attachments and reply drafts are private to the local identity.
//! Only the title is submitted through the shared SDK.
use super::*;
use crate::tui::review::wrapped_lines;
use mcbtodo_client::desk::environment::ResourceEdit;
use std::fmt;
use store::{Evidence, Letter, Origin, Storage};
mod editor;
pub(in crate::tui::desk) use editor::input;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Detail,
    Reply,
    Import,
    Attach,
    Recover,
    Related,
    Move,
    Copy,
}

// Keep private evidence after an uncertain shared title write. Recovery
// requires an explicit destination and never calls capture_inbox again.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Unattached {
    seen: Cursor,
    user: Id,
    session: Option<Id>,
    scope: Id,
    title: String,
    sources: Vec<Evidence>,
}
impl Unattached {
    pub(super) fn current(&self, desk: &Desk) -> bool {
        self.user == desk.user_id()
            && self.session == desk.session_id()
            && self.scope == desk.scope
            && self.seen.root == desk.view.cursor.root
            && self.seen.epoch == desk.view.cursor.epoch
    }
}
#[derive(Eq, PartialEq)]
pub(super) struct Panel {
    seen: Cursor,
    entry: Option<Entry>,
    filed: bool,
    mode: Mode,
    sources: Vec<Evidence>,
    source_raw: Option<String>,
    reply: Letter,
    reply_raw: Option<String>,
    fields: [String; 3],
    origin: Origin,
    reported: bool,
    sample: bool,
    confirm: bool,
    index: usize,
    scroll: usize,
    view: Cell<(usize, usize, usize)>,
    reviewed: Cell<usize>,
    error: Option<String>,
}
impl fmt::Debug for Panel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Inbox details")
    }
}
impl Panel {
    fn new(desk: &Desk, mode: Mode) -> Self {
        Self {
            seen: desk.view.cursor.clone(),
            entry: None,
            filed: false,
            mode,
            sources: vec![],
            source_raw: None,
            reply: Letter::default(),
            reply_raw: None,
            fields: Default::default(),
            origin: Origin::default(),
            reported: false,
            sample: false,
            confirm: false,
            index: 0,
            scroll: 0,
            view: Cell::default(),
            reviewed: Cell::default(),
            error: None,
        }
    }
    fn read(desk: &Desk, store: &Storage, entry: Entry, filed: bool) -> Result<Self> {
        let mut panel = Self::new(desk, Mode::Detail);
        (panel.sources, panel.source_raw) = store.sources(entry.id)?;
        (panel.reply, panel.reply_raw) = store.reply(entry.id)?;
        panel.entry = Some(entry);
        panel.filed = filed;
        Ok(panel)
    }
    fn message(&self) -> Result<&Entry> {
        self.entry.as_ref().context("请先选择收件")
    }
    fn evidence(&self) -> Vec<Evidence> {
        let mut evidence = vec![Evidence {
            origin: self.origin,
            author: self.fields[1].trim().into(),
            text: self.fields[2].trim().into(),
            reported: self.reported,
            example: self.sample,
        }];
        if self.sample {
            evidence.extend([
                Evidence {
                    origin: Origin::Mail,
                    author: "日历更新".into(),
                    text: "地点改为二号厅，原 14:00 开场时间保持不变。".into(),
                    reported: false,
                    example: true,
                },
                Evidence {
                    origin: Origin::Mail,
                    author: "群聊转发".into(),
                    text: "可能需要提前半小时。".into(),
                    reported: true,
                    example: true,
                },
            ]);
        }
        evidence
    }
}

enum Intent {
    Open(Id, bool),
    Reply(Id, Option<String>, Letter),
    Append(Id, Option<String>, Vec<Evidence>, bool),
    Move(Id, Id),
    Import(String, Vec<Evidence>),
}
struct Response {
    panel: Option<Box<Panel>>,
    inbox: Option<Inbox>,
    selected: Option<Id>,
    message: &'static str,
}

pub(super) struct Job {
    ticket: Id,
    user: Id,
    session: Option<Id>,
    intent: Intent,
    response: Option<Response>,
    scoped: bool,
    attached: bool,
    pending: Option<RequestId>,
}
impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Inbox").field(&self.ticket).finish()
    }
}
impl PartialEq for Job {
    fn eq(&self, rhs: &Self) -> bool {
        self.ticket == rhs.ticket
    }
}
impl Eq for Job {}

fn send(desk: &Desk, intent: Intent) -> Action {
    Action::Send(Submission::Inbox(Box::new(Request {
        scope: desk.scope,
        seen: desk.view.cursor.clone(),
        edit: None,
        loaded: None,
        outcome: None,
        job: Some(Box::new(Job {
            ticket: Id::new_v4(),
            user: desk.user_id(),
            session: desk.session_id(),
            intent,
            response: None,
            scoped: false,
            attached: false,
            pending: None,
        })),
    })))
}

fn added(
    before: &HashSet<Id>,
    cursor: &Cursor,
    env: &mcbtodo_client::desk::Environment,
    scope: Id,
    title: &str,
) -> Option<Id> {
    if env.cursor.root != cursor.root
        || env.cursor.epoch != cursor.epoch
        || cursor.seq.checked_add(1) != Some(env.cursor.seq)
    {
        return None;
    }
    let mut rows = env.items.iter().filter(|r| !before.contains(&r.id));
    let row = rows.next()?;
    (rows.next().is_none() && row.inbox && row.home == scope && row.title == title)
        .then_some(row.id)
}
impl Job {
    pub(super) fn run(&mut self, desk: &mut Desk, seen: &Cursor) -> Result<()> {
        desk.refresh()?;
        ensure!(
            self.user == desk.user_id()
                && self.session == desk.session_id()
                && *seen == desk.view.cursor,
            "范围或身份已变化，请重新核对"
        );
        let env = desk.environment()?;
        ensure!(
            env.cursor == *seen && env.date == desk.view.date,
            "收件已变化，请刷新"
        );
        let store = Storage::new(desk)?;
        let before: HashSet<_> = env.items.iter().map(|r| r.id).collect();
        let mut loaded = Inbox::from_inventory(env, desk.scope);
        let item = |id: Id| -> Result<(Entry, bool)> {
            if let Some(entry) = loaded.rows.iter().find(|e| e.id == id) {
                return Ok((entry.clone(), false));
            }
            let work = &desk
                .view
                .rows
                .iter()
                .find(|r| !r.item.inbox && r.item.id == id)
                .context("原收件已不在本范围")?
                .item;
            Ok((
                Entry {
                    id,
                    home: work.home,
                    title: work.title.clone(),
                },
                true,
            ))
        };
        let mut response = Response {
            panel: None,
            inbox: None,
            selected: None,
            message: "",
        };
        match &self.intent {
            Intent::Open(id, work) => {
                let (entry, filed) = item(*id)?;
                ensure!(*work == filed, "收件状态已变化，请重新核对");
                response.panel = Some(Box::new(Panel::read(desk, &store, entry, filed)?));
            }
            Intent::Reply(id, raw, letter) => {
                let (entry, filed) = item(*id)?;
                store.save(*id, "reply", raw.as_deref(), letter)?;
                response.panel = Some(Box::new(Panel::read(desk, &store, entry, filed)?));
                response.message = "回复草稿已保存在本机，未投递";
            }
            Intent::Append(id, raw, sources, recover) => {
                let (entry, filed) = item(*id)?;
                ensure!(!recover || !filed, "请重新选择待整理的收件");
                store.save(*id, "sources", raw.as_deref(), sources)?;
                self.attached = true;
                response.panel = Some(Box::new(Panel::read(desk, &store, entry, filed)?));
                response.message = "依据已保存在本机";
            }
            Intent::Move(id, home) => {
                let (entry, filed) = item(*id)?;
                ensure!(
                    !filed
                        && entry.home != *home
                        && desk.is_owner()
                        && desk.session_id().is_none()
                        && desk.can_write_work()
                        && desk.write_status() == WriteStatus::Ready
                        && desk.scopes.iter().any(|scope| scope.id == *home),
                    "请由本机库主核对收件和目标范围"
                );
                desk.edit_resource(
                    seen.clone(),
                    ResourceEdit::Move {
                        id: *id,
                        home: *home,
                    },
                )?;
                self.scoped = true;
                self.pending = desk.pending_write().map(|p| p.id());
                response.message = "已移动，收件状态保留";
            }
            Intent::Import(title, sources) => {
                ensure!(
                    desk.can_write_work() && desk.write_status() == WriteStatus::Ready,
                    "请先核对写入权限与回执"
                );
                store::encode(sources)?;
                loaded.read_sources(desk);
                ensure!(
                    loaded.failed.is_empty(),
                    "本机来源读取失败，请重新核对后再导入"
                );
                for row in loaded.rows.iter().filter(|r| r.title == *title) {
                    if loaded.sources.get(&row.id).is_some_and(|records| {
                        sources.iter().all(|source| records.contains(source))
                    }) {
                        response.selected = Some(row.id);
                        response.message = "已定位相同主题和内容的收件，未重复导入";
                        break;
                    }
                }
                if response.selected.is_none() {
                    desk.capture_inbox(desk.scope, seen, title)?;
                    self.scoped = true;
                    self.pending = desk.pending_write().map(|p| p.id());
                    if desk.write_status() == WriteStatus::Ready {
                        let next = desk.environment()?;
                        let id = added(&before, seen, &next, desk.scope, title).context(
                            "收件主题已保存，无法唯一确定新编号。请核对正确的收件后补充依据",
                        )?;
                        store
                            .save(id, "sources", None, sources)
                            .context("收件主题已保存，原文未附上，请核对后补充依据")?;
                        self.attached = true;
                        response.selected = Some(id);
                        response.message = "已导入主题，原始材料仅保存在本机";
                    }
                }
            }
        }
        if self.scoped && desk.write_status() != WriteStatus::Ready {
            response.message = if self.pending.is_some() {
                "请求待核对，勿重复提交"
            } else {
                "写入已保存，等待刷新。请核对原文是否附上"
            };
        } else if !matches!(self.intent, Intent::Open(..)) {
            if self.scoped {
                loaded = Inbox::from_inventory(desk.environment()?, desk.scope);
            }
            loaded.read_sources(desk);
            response.inbox = Some(loaded);
        }
        self.response = Some(response);
        Ok(())
    }
    pub(super) fn receive(self, ui: &mut Ui, seen: Cursor) {
        if self.user != ui.desk.user_id()
            || self.session != ui.desk.session_id()
            || seen.root != ui.desk.view.cursor.root
            || seen.epoch != ui.desk.view.cursor.epoch
        {
            return;
        }
        if self.attached && matches!(self.intent, Intent::Append(_, _, _, true)) {
            ui.inbox.unattached = None;
        }
        if self.scoped {
            ui.inbox.cursor = None;
            ui.inbox.panel = None;
            if self.pending.is_none() && self.response.is_none() {
                ui.error = Some(
                    if !self.attached && matches!(self.intent, Intent::Import(..)) {
                        "收件主题已保存，请核对收件后补充原文，勿重复导入"
                    } else {
                        "已保存，按 r 重读收件箱，勿重复提交"
                    }
                    .into(),
                );
            }
            if !self.attached
                && let Intent::Import(title, sources) = self.intent
            {
                ui.inbox.unattached = Some(Box::new(Unattached {
                    seen,
                    user: self.user,
                    session: self.session,
                    scope: ui.desk.scope,
                    title,
                    sources,
                }));
            }
            if let Some(id) = self.pending {
                ui.inbox.pending = Some(PendingDraft {
                    id,
                    summary: "正在核对收件，本机原文请核实后再补录".into(),
                    success: "已确认收件操作，请核对原文",
                });
            }
        }
        let Some(response) = self.response else {
            if let Some(ref mut p) = ui.inbox.panel {
                p.confirm = false;
                p.error = Some(ui.error.clone().unwrap_or_else(|| "请重新核对".into()));
            }
            return;
        };
        if let Some(mut fresh) = response.inbox.filter(|v| v.current(&ui.desk)) {
            let selected = response
                .selected
                .or_else(|| ui.inbox.selected().map(|r| r.id));
            fresh.pending = ui.inbox.pending.take();
            fresh.unattached = ui.inbox.unattached.take();
            fresh.filed = ui.inbox.filed;
            fresh.apply(if response.selected.is_none() {
                ui.inbox.origin
            } else {
                None
            });
            fresh.index = fresh
                .rows
                .iter()
                .position(|row| Some(row.id) == selected)
                .unwrap_or_else(|| ui.inbox.index.min(fresh.rows.len().saturating_sub(1)));
            ui.inbox = fresh;
        }
        ui.inbox.panel = response.panel;
        if !response.message.is_empty() {
            ui.feedback = Some(response.message.into());
        }
    }
}

pub(super) fn open(ui: &mut Ui) -> Action {
    if let Some(entry) = ui.inbox.selected() {
        return send(&ui.desk, Intent::Open(entry.id, false));
    }
    Action::Draw
}
pub(super) fn import(ui: &mut Ui, sample: bool) -> Action {
    let mut form = Panel::new(&ui.desk, Mode::Import);
    if sample {
        form.sample = true;
        form.fields = [
            "放映场地调整至二号厅 · 示例".into(),
            "校团委 · 场地管理办公室".into(),
            "各位影展筹备组成员：\n\n因一号放映厅设备维护，12 月 25 日的校园影展开幕活动调整至二号放映厅。\n\n开幕时间仍为 14:00。请更新宣传海报、入场指引及相关资料，并提前完成设备测试。感谢配合。".into(),
        ];
    }
    ui.inbox.panel = Some(Box::new(form));
    Action::Draw
}
pub(in crate::tui::desk) fn filed(ui: &mut Ui) -> Action {
    match ui.row().filter(|r| !r.item.inbox) {
        Some(r) => send(&ui.desk, Intent::Open(r.item.id, true)),
        None => Action::Draw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key, screen};
    use crossterm::event::KeyCode::*;

    #[test]
    fn failed_local_attachment_survives_a_reread_and_only_offers_a_local_save() {
        let mut ui = board();
        ui.open(Page::Inbox);
        let entry = Entry {
            id: Id::new_v4(),
            home: ui.desk.scope,
            title: "同名".into(),
        };
        let source = Evidence {
            text: "本机原文".into(),
            ..Default::default()
        };
        let Action::Send(Submission::Inbox(request)) = send(
            &ui.desk,
            Intent::Import(entry.title.clone(), vec![source.clone()]),
        ) else {
            panic!()
        };
        let mut job = request.job.unwrap();
        job.scoped = true;
        job.receive(&mut ui, request.seen);
        assert!(ui.inbox.unattached.is_some());
        assert!(ui.error.as_ref().unwrap().contains("已保存"));
        assert!(ui.error.as_ref().unwrap().contains("勿重复导入"));
        let Action::Send(Submission::Inbox(mut read)) = ui.load_inbox() else {
            panic!()
        };
        read.loaded = Some(Inbox {
            cursor: Some(ui.desk.view.cursor.clone()),
            scope: Some(ui.desk.scope),
            rows: vec![entry.clone()],
            ..Default::default()
        });
        ui.accept_inbox(*read);
        key(&mut ui, Char('u'));
        assert!(ui.inbox.panel.is_none());
        let mut panel = Panel::new(&ui.desk, Mode::Detail);
        panel.entry = Some(entry.clone());
        ui.inbox.panel = Some(Box::new(panel));
        key(&mut ui, Char('P'));
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
        let view = screen(&ui, 108, 24);
        assert!(
            view.contains("本机原文") && view.contains(&entry.id.to_string()),
            "{view}"
        );
        let Action::Send(Submission::Inbox(request)) = key(&mut ui, Char('y')) else {
            panic!()
        };
        let mut job = request.job.unwrap();
        assert!(
            matches!(&job.intent,Intent::Append(id,None,records,true) if *id==entry.id && records==&[source])
        );
        job.attached = true;
        job.receive(&mut ui, request.seen);
        assert!(ui.inbox.unattached.is_none());
    }
}
