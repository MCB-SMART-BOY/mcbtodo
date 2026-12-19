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
    board: BoardPosition,
    chat_y: Point<Pixels>,
    room: Option<ui::scopes::Position>,
}

/// A Scope owns its current projection. Calendar date, selected plan, chat
/// and edit history are already preserved by Desk::enter_scope.
#[derive(Clone, PartialEq)]
struct BoardPosition {
    mode: Mode,
    calendar: navigation::Scale,
    canvas: ui::canvas::Lens,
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
    month_y: Point<Pixels>,
    weekly_load: bool,
    week_y: Point<Pixels>,
}

impl BoardPosition {
    fn capture(nav: &Navigation, desk: &Desk, week: &ScrollHandle) -> Self {
        Self {
            mode: nav.mode,
            calendar: nav.calendar,
            canvas: nav.canvas.clone(),
            item: desk.focus,
            filter: nav.filter,
            query: nav.query.clone(),
            details: nav.calendar_details,
            compact: nav.compact_details,
            hide: nav.hide_details,
            multi: nav.multi,
            marked: nav.marked.clone(),
            list_y: nav.list.0.borrow().base_handle.offset(),
            day_y: nav.day_scroll.offset(),
            month_y: nav.month_scroll.offset(),
            weekly_load: nav.weekly_load,
            week_y: week.offset(),
        }
    }

    fn restore(self, nav: &mut Navigation, desk: &mut Desk, week: &ScrollHandle) -> Option<String> {
        nav.mode = self.mode;
        nav.calendar = self.calendar;
        nav.canvas = self.canvas;
        nav.query = self.query;
        nav.filter = self.filter;
        nav.hide_details = self.hide;
        nav.compact_details = self.compact;
        nav.calendar_details = self.details;
        if let CalendarDetails::Project(id) = self.details
            && !desk
                .scopes
                .iter()
                .any(|s| s.id == id && s.project.is_some())
        {
            nav.calendar_details = CalendarDetails::Work;
        }
        nav.clear_marks();
        nav.marked = self.marked;
        nav.multi = self.multi && !nav.marked.is_empty();
        let lost_marks = nav.retain_marks(desk);
        nav.list = UniformListScrollHandle::new();
        nav.list.0.borrow().base_handle.set_offset(self.list_y);
        nav.day_scroll.set_offset(self.day_y);
        nav.month_scroll.set_offset(self.month_y);
        nav.weekly_load = self.weekly_load;
        week.set_offset(self.week_y);
        // A focused dependency can sit outside this day's schedule. Preserve
        // its ID when visible to the Scope, never substitute another row.
        desk.focus = self
            .item
            .filter(|&id| desk.view.rows.iter().any(|r| r.item.id == id));
        if self.item != desk.focus {
            nav.compact_details = false;
            Some("原工作已不在当前范围，请重新选择。".into())
        } else if lost_marks {
            Some("部分工作已不可排期，请核对选区。".into())
        } else {
            None
        }
    }
}

impl Location {
    // Resolve against the resident before changing either stack. Failure
    // leaves both the live Desk and the visible selection unchanged.
    pub(super) fn load(&self, desk: &mut Desk) -> anyhow::Result<bool> {
        // Confirmation is transient. Keep it only while inspecting this plan
        // (possibly via its chat). It is never revived by Forward.
        let dismiss = desk.confirm && !matches!(self.page, Page::Review | Page::Chat);
        if desk.scope == self.scope
            && !dismiss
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
        if dismiss && next.confirm {
            let messages = std::mem::take(&mut next.messages);
            next.send_ephemeral("/cancel")?;
            next.messages = messages;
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
    scopes: HashMap<Id, BoardPosition>,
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
            board: BoardPosition::capture(&self.nav, &self.shown, &self.week_scroll),
            plan: if self.page == Page::Review {
                self.shown.plan.as_ref().map(|p| p.id)
            } else {
                None
            },
            room: (self.page == Page::Scopes).then(|| self.room.position()),
            chat_y: self.history.offset(),
        }
    }

    pub(super) fn reconcile_navigation(&mut self, desk: &mut Desk, traveling: bool, refresh: bool) {
        let retain = std::mem::take(&mut self.nav.retain_selection);
        if self.shown.scope != desk.scope {
            let old = BoardPosition::capture(&self.nav, &self.shown, &self.week_scroll);
            self.trail.scopes.insert(self.shown.scope, old);
            let saved = self.trail.scopes.remove(&desk.scope);
            if !traveling {
                if let Some(saved) = saved {
                    self.notice = saved.restore(&mut self.nav, desk, &self.week_scroll);
                } else {
                    // First visit inherits the current view and the date passed
                    // by Desk, but never another Scope's filter or selection.
                    self.nav = Navigation {
                        mode: self.nav.mode,
                        hide_details: self.nav.hide_details,
                        detail_width: self.nav.detail_width,
                        weekly_load: self.nav.weekly_load,
                        ..Default::default()
                    };
                    self.week_scroll = ScrollHandle::new();
                    self.nav.reset_focus(desk);
                }
            }
            return;
        }
        // arrive() is authoritative for a Back/Forward jump, including the
        // case where the saved work disappeared.
        if traveling || self.sending {
            return;
        }
        if self.shown.view.date != desk.view.date && !retain {
            self.nav.day_scroll = ScrollHandle::new();
            self.nav.reset_focus(desk);
            return;
        }
        let changed = self.shown.view.cursor != desk.view.cursor;
        if changed && self.nav.retain_marks(desk) {
            self.notice = Some("部分工作已不可排期，请核对选区。".into());
        }
        if refresh && self.shown.focus != desk.focus {
            // A poll can return a default row after reassignment. Never let
            // a pending shortcut or the next edit target that default.
            desk.focus = self
                .shown
                .focus
                .filter(|&id| desk.view.rows.iter().any(|r| r.item.id == id));
            if desk.focus.is_none() {
                if self.shown.focus.is_some() {
                    self.notice = Some("原工作已不在当前范围，请重新选择。".into());
                    self.nav.compact_details = false;
                }
                return;
            }
        }
        if (retain || self.shown.focus != desk.focus || changed)
            && matches!(self.nav.mode, Mode::Day | Mode::Items)
            && self.page == Page::Board
            && self.form.is_none()
        {
            let visible = self.nav.indices(desk);
            if let Some(i) = visible
                .iter()
                .position(|&i| Some(desk.view.rows[i].item.id) == desk.focus)
            {
                if retain || self.shown.focus != desk.focus {
                    self.nav.scroll_to(desk, &visible, i);
                }
            } else if !refresh && !self.nav.multi && !self.nav.finding {
                self.nav.reset_focus(desk);
            }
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
        if self.sending
            || self.form.is_some()
            || self.nav.shift.is_some()
            || self.offline.is_some()
            || self.room.editing()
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
        self.notice = to
            .board
            .restore(&mut self.nav, &mut self.shown, &self.week_scroll);
        self.activate(to.page, w, cx);
        if self.page == Page::Chat {
            // activate requests the newest turn on next layout. Cancelling
            // that pending scroll keeps Back/Forward at the saved position.
            self.history = ScrollHandle::new();
            self.history.set_offset(to.chat_y);
        }
        if let Some(pos) = to.room {
            self.room.restore(pos);
        }
        cx.notify();
    }
}

impl Workbench {
    /// Carry the current place across windows, without cloning editor entities,
    /// an in-flight request or either side of the browser history.
    pub(super) fn spawn_view(&self, cx: &mut Context<Self>) {
        let desk = self.shown.independent_view();
        let position = BoardPosition::capture(&self.nav, &self.shown, &self.week_scroll);
        let opening = Opening {
            chat: self.page == Page::Chat,
            ..Default::default()
        };
        let origin = cx.weak_entity();
        cx.defer(move |cx| {
            crate::windows::open(
                cx,
                move |w, cx| {
                    let mut app = Workbench::new(desk, opening, w, cx);
                    app.notice = position.restore(&mut app.nav, &mut app.shown, &app.week_scroll);
                    app.nav.clear_marks();
                    if let Some(session) = app.session.as_mut() {
                        session.focus = app.shown.focus;
                    }
                    if app.nav.mode == Mode::Canvas && !opening.chat {
                        app.refresh_room(w, cx);
                    }
                    app
                },
                move |error, cx| {
                    let _ = origin.update(cx, |app, cx| {
                        app.error = Some(format!("无法打开新窗口 · {error}"));
                        cx.notify();
                    });
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};
    use mcbtodo_client::model::{
        WorkItemStatus,
        workspace::{Cursor, View, WorkItem},
    };

    const A: Id = Id::from_u128(11);
    const B: Id = Id::from_u128(12);
    const C: Id = Id::from_u128(13);

    fn board() -> Desk {
        let root = Id::from_u128(1);
        let view = View {
            cursor: Cursor {
                root,
                epoch: Id::from_u128(2),
                seq: 3,
                digest: String::new(),
            },
            timezone: "UTC".into(),
            date: "2026-12-18".parse().unwrap(),
            rows: [A, B, C]
                .into_iter()
                .map(|id| Row {
                    item: WorkItem {
                        id,
                        home: root,
                        rev: 1,
                        title: if id == B { "Beta" } else { "Alpha" }.into(),
                        status: WorkItemStatus::Todo,
                        inbox: false,
                        due: None,
                        block: (id == C).then(|| TimeBlock {
                            start: "2026-12-19T09:00:00Z".parse().unwrap(),
                            end: "2026-12-19T10:00:00Z".parse().unwrap(),
                        }),
                    },
                    requires: vec![],
                    dependents: vec![],
                    blocked_by: vec![],
                    outside_blockers: None,
                    ready: true,
                    today: false,
                    overdue: false,
                    yesterday: false,
                    unscheduled: id != C,
                })
                .collect(),
        };
        Desk::from_view(
            "socket".into(),
            "vault".into(),
            chrono_tz::UTC,
            Some(view.date),
            view,
        )
    }

    #[test]
    fn calendar_tab_recovers_its_scale_through_other_views_and_history() {
        let mut desk = board();
        let mut nav = Navigation::default();
        let week = ScrollHandle::new();
        nav.switch_view(Mode::Month, &mut desk);
        nav.switch_view(Mode::Graph, &mut desk);
        let saved = BoardPosition::capture(&nav, &desk, &week);
        nav.switch_view(Mode::Week, &mut desk);
        nav.switch_view(Mode::Items, &mut desk);
        assert!(nav.calendar.tab().0 == Mode::Week);
        saved.restore(&mut nav, &mut desk, &week);
        assert!(nav.mode == Mode::Graph && nav.calendar.tab().0 == Mode::Month);
    }

    #[test]
    fn views_keep_selection_order_and_never_replace_an_off_day_focus() {
        let mut desk = board();
        desk.focus = Some(C);
        let mut nav = Navigation {
            mode: Mode::Items,
            query: "alpha".into(),
            marked: vec![C, A],
            multi: true,
            ..Default::default()
        };
        for mode in [
            Mode::Graph,
            Mode::Canvas,
            Mode::Month,
            Mode::Week,
            Mode::Day,
            Mode::Items,
        ] {
            nav.switch_view(mode, &mut desk);
            assert_eq!(desk.focus, Some(C));
            assert_eq!(desk.pinned_date(), Some(desk.view.date));
            assert_eq!(nav.marked, [C, A]);
            assert!(nav.multi && nav.calendar_details == CalendarDetails::Work);
            if mode == Mode::Day {
                assert_eq!(nav.indices(&desk), [0, 1]);
            }
        }
        assert_eq!(nav.query, "alpha");
        nav.switch_view(Mode::Canvas, &mut desk);
        desk.focus = Some(B);
        assert!(nav.switch_view(Mode::Items, &mut desk).is_some());
        assert!(nav.query.is_empty());
        assert_eq!(desk.focus, Some(B));
    }

    #[test]
    fn scope_positions_restore_scroll_and_drop_ineligible_work_by_identity() {
        let mut desk = board();
        let mut nav = Navigation {
            mode: Mode::Canvas,
            query: "alpha".into(),
            filter: Filter::Ready,
            marked: vec![C, A, B],
            multi: true,
            weekly_load: true,
            ..Default::default()
        };
        let week = ScrollHandle::new();
        week.set_offset(point(px(0.), px(-128.)));
        nav.day_scroll.set_offset(point(px(0.), px(-54.)));
        nav.month_scroll.set_offset(point(px(0.), px(-75.)));
        nav.canvas.cameras[0].pan = point(px(0.), px(-25.));
        nav.canvas.cameras[1].pan = point(px(-210.), px(-87.));
        nav.canvas.cameras[1].scale = 1.5;
        nav.list
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-12.)));
        let saved = BoardPosition::capture(&nav, &desk, &week);
        nav = Navigation::default();
        week.set_offset(Default::default());
        let rows = &mut std::sync::Arc::make_mut(&mut desk.view).rows;
        rows.remove(0);
        rows[0].item.status = WorkItemStatus::Completed;
        desk.focus = Some(B);
        assert!(saved.restore(&mut nav, &mut desk, &week).is_some());
        assert!(nav.mode == Mode::Canvas && nav.filter == Filter::Ready);
        assert_eq!(nav.query, "alpha");
        assert_eq!(week.offset().y, px(-128.));
        assert_eq!(nav.list.0.borrow().base_handle.offset().y, px(-12.));
        assert_eq!(nav.day_scroll.offset().y, px(-54.));
        assert_eq!(nav.month_scroll.offset().y, px(-75.));
        assert_eq!(nav.canvas.cameras[0].pan.y, px(-25.));
        assert_eq!(nav.canvas.cameras[1].pan, point(px(-210.), px(-87.)));
        assert_eq!(nav.canvas.cameras[1].scale, 1.5);
        assert!(nav.weekly_load && nav.multi);
        assert_eq!(nav.marked, [C]);
        assert_eq!(desk.focus, None);
    }

    #[test]
    fn leaving_a_review_drops_confirmation_without_touching_chat_or_workspace() {
        let mut desk = board();
        desk.send_ephemeral("讨论记录").unwrap();
        let messages = desk.messages.clone();
        let cursor = desk.view.cursor.clone();
        let mut location = Location {
            scope: desk.scope,
            conversation: None,
            page: Page::Review,
            plan: None,
            date: desk.pinned_date(),
            board: BoardPosition::capture(&Navigation::default(), &desk, &ScrollHandle::new()),
            chat_y: Default::default(),
            room: None,
        };
        desk.confirm = true;
        location.load(&mut desk).unwrap();
        assert!(desk.confirm);
        location.page = Page::Board;
        location.load(&mut desk).unwrap();
        assert!(!desk.confirm);
        location.page = Page::Review;
        location.load(&mut desk).unwrap();
        assert!(!desk.confirm && desk.messages == messages);
        assert_eq!(desk.view.cursor, cursor);
    }
}
