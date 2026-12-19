//! Window locations are read-only bookmarks. They contain identities and
//! presentation state, never a second copy of a workspace or an edit request.
use super::*;
use chrono::NaiveDate;
use gpui_kit::{Pixels, Point};
use navigation::CalendarDetails;

#[derive(Clone, PartialEq)]
pub(super) struct Location {
    scope: Id,
    conversation: Option<Id>,
    page: Page,
    plan: Option<Id>,
    date: Option<NaiveDate>,
    mode: Mode,
    item: Option<Id>,
    filter: Filter,
    query: String,
    details: CalendarDetails,
    compact: bool,
    hide: bool,
    multi: bool,
    marked: Vec<Id>,
    list_y: Point<Pixels>,
    day_y: Point<Pixels>,
    weekly_load: bool,
    week_y: Point<Pixels>,
    chat_y: Point<Pixels>,
    scope_cursor: Id,
}

impl Location {
    // Resolve against the resident before changing either stack. Failure
    // leaves both the live Desk and the visible selection unchanged.
    pub(super) fn load(&self, desk: &mut Desk) -> anyhow::Result<bool> {
        if desk.scope == self.scope
            && self
                .conversation
                .is_none_or(|id| id == desk.conversation_id())
            && desk.pinned_date() == self.date
            && self
                .plan
                .is_none_or(|id| desk.plan.as_ref().map(|p| p.id) == Some(id))
        {
            return Ok(true);
        }
        let mut next = desk.clone();
        next.enter_scope(self.scope)?;
        if next.pinned_date() != self.date {
            next.set_day(self.date)?;
        }
        if let Some(id) = self.plan
            && next.plan.as_ref().map(|p| p.id) != Some(id)
        {
            next.select_plan(id)?;
        }
        // Changing the last active thread updates device-local state. Resolve
        // all fallible workspace lookups before making that selection.
        if let Some(id) = self.conversation
            && id != next.conversation_id()
        {
            next.send(&format!("/switch {id}"))?;
        }
        *desk = next;
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Trail {
    back: Vec<Location>,
    ahead: Vec<Location>,
    pub(super) origin: Option<Location>,
}

impl Trail {
    fn push(stack: &mut Vec<Location>, value: Location) {
        if stack.last() == Some(&value) {
            return;
        }
        if stack.len() >= 100 {
            stack.remove(0);
        }
        stack.push(value);
    }
    pub fn available(&self, back: bool) -> bool {
        !(if back { &self.back } else { &self.ahead }).is_empty()
    }
}

impl Workbench {
    pub(super) fn location(&self) -> Location {
        Location {
            page: self.page,
            scope: self.shown.scope,
            conversation: (self.page == Page::Chat).then(|| self.shown.conversation_id()),
            date: self.shown.pinned_date(),
            mode: self.nav.mode,
            plan: if self.page == Page::Plan {
                self.shown.plan.as_ref().map(|p| p.id)
            } else {
                None
            },
            item: self.shown.focus,
            filter: self.nav.filter,
            query: self.nav.query.clone(),
            details: self.nav.calendar_details,
            compact: self.nav.compact_details,
            hide: self.nav.hide_details,
            multi: self.nav.multi,
            marked: self.nav.marked.clone(),
            scope_cursor: self.selected_scope,
            list_y: self.nav.list.0.borrow().base_handle.offset(),
            day_y: self.nav.day_scroll.offset(),
            weekly_load: self.nav.weekly_load,
            week_y: self.week_scroll.offset(),
            chat_y: self.history.offset(),
        }
    }

    // Nested actions like "locate in day" (change mode + date) are a single jump.
    pub(super) fn remember(&mut self) {
        if self.trail.origin.is_none() && !self.sending && self.form.is_none() {
            self.trail.origin = Some(self.location());
        }
    }
    pub(super) fn finish_jump(&mut self) {
        if !self.sending
            && let Some(old) = self.trail.origin.take()
            && old != self.location()
        {
            Trail::push(&mut self.trail.back, old);
            self.trail.ahead.clear();
        }
    }
    pub(super) fn travel(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.form.is_some() || self.nav.shift.is_some() || self.offline.is_some()
        {
            return;
        }
        self.finish_jump();
        let stack = if back {
            &self.trail.back
        } else {
            &self.trail.ahead
        };
        let Some(target) = stack.last().cloned() else {
            return;
        };
        if self
            .unsent
            .get(&target.scope)
            .is_some_and(|s| s.form.is_some())
        {
            self.error = Some("目标范围有未保存的表单，请先从范围页继续编辑。".into());
            cx.notify();
            return;
        }
        self.submit("浏览".into(), Source::Travel(back, Box::new(target)), w, cx);
    }

    pub(super) fn arrive(
        &mut self,
        back: bool,
        old: Location,
        to: Location,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if back {
            self.trail.back.pop();
            Trail::push(&mut self.trail.ahead, old);
        } else {
            self.trail.ahead.pop();
            Trail::push(&mut self.trail.back, old);
        }
        self.trail.origin = None;
        self.nav.mode = to.mode;
        self.nav.query = to.query;
        self.nav.filter = to.filter;
        self.nav.hide_details = to.hide;
        self.nav.compact_details = to.compact;
        self.nav.calendar_details = to.details;
        if let CalendarDetails::Project(id) = to.details
            && !self.shown.scopes.iter().any(|s| s.id == id)
        {
            self.nav.calendar_details = CalendarDetails::Work;
        }
        self.nav.clear_marks();
        let rows = &self.shown.view.rows;
        let visible = self.nav.indices(&self.shown);
        let in_list = matches!(to.mode, Mode::Items | Mode::Day);
        let present = |id: Id| {
            rows.iter()
                .enumerate()
                .any(|(i, r)| r.item.id == id && (!in_list || visible.contains(&i)))
        };
        self.shown.focus = to.item.filter(|&id| present(id));
        if to.item != self.shown.focus {
            self.notice = Some("原工作已不在当前视图，请重新选择。".into());
        }
        self.nav.marked = to
            .marked
            .into_iter()
            .filter(|&id| {
                present(id)
                    && rows
                        .iter()
                        .any(|r| r.item.id == id && r.item.status.is_active())
            })
            .collect();
        self.nav.multi = to.multi && !self.nav.marked.is_empty();
        self.nav.list = UniformListScrollHandle::new();
        self.nav.list.0.borrow().base_handle.set_offset(to.list_y);
        self.nav.day_scroll.set_offset(to.day_y);
        self.nav.weekly_load = to.weekly_load;
        self.week_scroll.set_offset(to.week_y);
        self.activate(to.page, w, cx);
        if self.page == Page::Chat {
            // activate requests the newest turn on next layout. Cancelling
            // that pending scroll keeps Back/Forward at the saved position.
            self.history = ScrollHandle::new();
            self.history.set_offset(to.chat_y);
        }
        if self.page == Page::Scopes {
            self.selected_scope = to.scope_cursor;
            self.move_scope(0, cx);
        }
        cx.notify();
    }
}
