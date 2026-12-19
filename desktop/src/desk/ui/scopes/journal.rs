//! A period is a reading lens, never another copy of the work or the calendar.
use super::*;
use chrono::{NaiveDate, Utc};
mod view;
use directory::{label, markdown};
use mcbtodo_client::model::{
    WorkItemStatus,
    workspace::{Activity, RecentKind, WorkItem},
};

const PAGES: [Sheet; 3] = [Sheet::Note, Sheet::Plan, Sheet::Review];
const SCALES: [Scale; 4] = [Scale::Day, Scale::Week, Scale::Month, Scale::Year];

#[derive(PartialEq, Eq, Clone)]
struct Address {
    scope: Id,
    cursor: Cursor,
    period: Period,
}
struct Leaf {
    page: Sheet,
    revision: Option<Id>,
    text: Result<String, String>,
}
struct Reading {
    pages: Vec<Leaf>,
    activity: Result<Activity, String>,
    related: Vec<(Period, Sheet)>,
    resources: Vec<Id>,
    scheduled: Vec<Id>,
}
pub(super) struct Book {
    scale: Scale,
    anchor: Option<NaiveDate>,
    page: Sheet,
    address: Option<Address>,
    reading: Option<Reading>,
    expanded: bool,
    children: Option<bool>,
    pub(super) scroll: ScrollHandle,
    reveal: Option<Sheet>,
    restore_y: Option<gpui_kit::Point<gpui_kit::Pixels>>,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            scale: Scale::Day,
            anchor: None,
            page: Sheet::Note,
            address: None,
            reading: None,
            expanded: false,
            children: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            restore_y: None,
        }
    }
}
impl Book {
    pub(super) fn prepare_scroll(&mut self) {
        if self.reading.is_none() {
            return;
        }
        if let Some(scroll) = self.restore_y.take() {
            self.scroll.set_offset(scroll);
        }
        if let Some(page) = self.reveal.take() {
            // Direct children of journal-paper: heading, note, plan, work, resources, review.
            self.scroll.scroll_to_item(match page {
                Sheet::Note => 1,
                Sheet::Plan => 2,
                Sheet::Review => 5,
            });
        }
    }
    pub(super) fn position(&self) -> (Scale, Option<NaiveDate>, Sheet) {
        (self.scale, self.anchor, self.page)
    }
    pub(super) fn restore(
        &mut self,
        pos: (Scale, Option<NaiveDate>, Sheet),
        scroll: gpui_kit::Point<gpui_kit::Pixels>,
    ) {
        (self.scale, self.anchor, self.page) = pos;
        self.restore_y = Some(scroll);
        self.reveal = None;
    }
    pub(super) fn can_edit_inline(&self, edit: &Editor, today: NaiveDate) -> bool {
        matches!(edit.op, Operation::Write(period, page)
            if self.period(today) == Some(period) && self.leaf(page).is_some())
    }
    pub(super) fn page(&self) -> Sheet {
        self.page
    }
    fn period(&self, today: NaiveDate) -> Option<Period> {
        Period::new(self.scale, self.anchor.unwrap_or(today)).ok()
    }
    fn turn(&mut self, period: Period, page: Sheet) {
        self.anchor = Some(period.start);
        self.scale = period.scale;
        self.page = page;
        self.reveal = (page != Sheet::Note).then_some(page);
    }
    fn leaf(&self, page: Sheet) -> Option<&Leaf> {
        self.reading.as_ref()?.pages.iter().find(|l| l.page == page)
    }
}

pub(super) fn work_title(markdown: &str) -> String {
    markdown
        .lines()
        .map(|s| {
            let line = s.trim().trim_start_matches('#').trim_start();
            for prefix in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
                if let Some(text) = line.strip_prefix(prefix) {
                    return text.trim();
                }
            }
            line
        })
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect()
}

impl Room {
    pub(in crate::desk) fn journal_day(&self, date: NaiveDate) -> Option<NaiveDate> {
        if self.is_journal() && self.journal.scale == Scale::Day {
            Some(self.journal.anchor.unwrap_or(date))
        } else {
            None
        }
    }
}

impl Workbench {
    pub(in crate::desk) fn follow_today(&mut self) {
        self.room.journal.anchor = None;
    }

    fn journal_board(&mut self, period: Period, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.room.editing() {
            return;
        }
        if period.scale != Scale::Day || self.form.is_some() {
            // Don't guess a date for a longer period or retarget a saved form.
            self.navigate(Page::Board, w, cx);
        } else if period.start == self.shown.view.date {
            self.nav.weekly_load = false;
            self.set_mode(Mode::Day, w, cx);
        } else {
            self.submit(
                format!("/day {}", period.start),
                Source::Switch(Page::Board),
                w,
                cx,
            );
        }
    }

    pub(super) fn load_journal(&mut self, cx: &mut Context<Self>) {
        if self.room.tab != Tab::Journal || self.room.editing() {
            return;
        }
        let Some(env) = &self.room.inventory else {
            return;
        };
        let Some(period) = self.room.journal.period(env.date) else {
            return;
        };
        let scope = self.shown.scope;
        let key = Address {
            scope,
            cursor: env.cursor.clone(),
            period,
        };
        let book = &mut self.room.journal;
        if book.address.as_ref().is_none_or(|old| old.scope != scope) {
            book.children = None;
        }
        if book.address.as_ref() == Some(&key) {
            return;
        }
        if book
            .address
            .as_ref()
            .is_none_or(|old| old.period != period || old.scope != scope)
        {
            book.expanded = false;
            book.scroll = ScrollHandle::new();
        }
        book.address = Some(key.clone());
        book.reading = None;
        let desk = self.shown.clone();
        let mut scheduled = period
            .items(env, scope, desk.zone)
            .iter()
            .map(|i| i.id)
            .collect::<Vec<_>>();
        let pages = PAGES.map(|p| period.id(scope, p));
        // A newly extracted work item is relevant before it has a time block.
        for link in env
            .relations
            .iter()
            .filter(|l| l.kind == RelationKind::Describes && pages.contains(&l.target))
        {
            if !scheduled.contains(&link.source)
                && env.items.iter().any(|i| {
                    i.id == link.source
                        && !i.inbox
                        && (i.status.is_active() || i.status == WorkItemStatus::Completed)
                })
            {
                scheduled.push(link.source);
            }
        }
        let related = period.related(env, scope);
        let sheet_ids = related
            .iter()
            .map(|(p, s, _)| p.id(scope, *s))
            .chain(pages)
            .collect::<BTreeSet<_>>();
        let mut resources = env
            .resources
            .iter()
            .filter(|doc| doc.home == scope && !sheet_ids.contains(&doc.id))
            .map(|doc| doc.id)
            .collect::<Vec<_>>();
        let related = view::rollup(&related);
        let docs = PAGES.map(|page| (page, period.revision(env, scope, page)));
        cx.spawn(async move |this, cx| {
            let reading = cx
                .background_spawn(async move {
                    let pages = docs
                        .into_iter()
                        .map(|(page, rev)| {
                            let revision = rev.as_ref().ok().copied().flatten();
                            let text = rev
                                .and_then(|rev| match rev {
                                    None => Ok(String::new()),
                                    Some(rev) => desk.read_resource(period.id(scope, page), rev),
                                })
                                .map_err(|e| format!("{e:#}"));
                            Leaf {
                                page,
                                revision,
                                text,
                            }
                        })
                        .collect();
                    let activity = desk.activity(period).map_err(|e| format!("{e:#}"));
                    if let Ok(activity) = &activity {
                        resources.sort_by_key(|id| {
                            activity
                                .recent
                                .iter()
                                .position(|e| e.id == *id)
                                .unwrap_or(usize::MAX)
                        });
                    }
                    Reading {
                        resources,
                        pages,
                        activity,
                        scheduled,
                        related,
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let book = &mut app.room.journal;
                if book.address.as_ref() == Some(&key) {
                    book.reading = Some(reading);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn sheet_text(&self, period: Period, page: Sheet) -> Option<&str> {
        let env = self.room.inventory.as_ref()?;
        let book = &self.room.journal;
        let key = book.address.as_ref()?;
        if key.cursor != env.cursor || key.period != period || key.scope != self.shown.scope {
            return None;
        }
        book.leaf(page)?.text.as_deref().ok()
    }

    pub(super) fn source_text(&self, id: Id, revision: Id) -> Option<&str> {
        if let Some((item, rev, body)) = &self.room.opened
            && (*item, *rev) == (id, revision)
        {
            return Some(body);
        }
        let book = &self.room.journal;
        let period = book.address.as_ref()?.period;
        let page = book.page;
        if period.id(self.shown.scope, page) == id && book.leaf(page)?.revision == Some(revision) {
            self.sheet_text(period, page)
        } else {
            None
        }
    }

    pub(super) fn edit_sheet(&mut self, page: Sheet, w: &mut Window, cx: &mut Context<Self>) {
        if self.room.editing() || self.form.is_some() || self.sending {
            return;
        }
        self.room.select(Tab::Journal);
        self.room.journal.page = page;
        self.load_journal(cx);
        if let Some(period) = self.room.journal.period(self.shown.view.date) {
            if self.room.journal.reading.is_none() {
                self.error = Some("正在读取原文，请稍后再试。".into());
            } else {
                self.edit_object(Operation::Write(period, page), w, cx);
                self.room.journal.reveal = Some(page);
            }
        }
        cx.notify();
    }
    pub(super) fn journal_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(key, "b" | "d" | "4" | "5" | "6" | "7" | "[" | "]" | "t") {
            self.remember();
        }
        let book = &mut self.room.journal;
        match key {
            "b" => self.room.select(Tab::Journal),
            "d" => self.room.select(Tab::Directory),
            _ if self.room.tab != Tab::Journal => return false,
            "i" => self.edit_sheet(Sheet::Note, w, cx),
            "p" => self.edit_sheet(Sheet::Plan, w, cx),
            "r" => self.edit_sheet(Sheet::Review, w, cx),
            "w" => {
                if let Some(key) = &book.address
                    && let Some(rev) = book.leaf(book.page).and_then(|l| l.revision)
                {
                    let id = key.period.id(key.scope, book.page);
                    self.edit_object(Operation::Extract(id, rev), w, cx);
                }
            }
            "4" | "5" | "6" | "7" => book.scale = SCALES[(key.as_bytes()[0] - b'4') as usize],
            "t" => self.submit("/day today".into(), Source::Button, w, cx),
            "[" | "]" => {
                if let Some(period) = book
                    .period(self.shown.view.date)
                    .and_then(|p| p.step(if key == "[" { -1 } else { 1 }))
                {
                    book.turn(period, Sheet::Note);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}
