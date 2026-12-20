//! Day and week share one time scale, hit test, preview and commit path.
//! A drag carries only what was visible when it started. Recheck against the
//! current board on release. Only the service can decide a conflict.
use super::*;
use gpui_kit::{Pixels, Point, WeakEntity, rgba};

pub(super) fn axis(mode: Mode, width: f32) -> f32 {
    if mode == Mode::Day {
        49.
    } else if width < 630. {
        40.
    } else {
        64.
    }
}

#[derive(Clone)]
pub(super) struct DragBlock {
    view_date: NaiveDate,
    mode: Mode,
    id: Id,
    title: String,
    cursor: Cursor,
    scope: Id,
}

impl DragBlock {
    fn current(&self, app: &Workbench) -> bool {
        self.cursor == app.shown.view.cursor
            && self.scope == app.shown.scope
            && self.view_date == app.shown.view.date
            && self.mode == app.nav.mode
    }
}

struct Preview {
    app: WeakEntity<Workbench>,
    source: DragBlock,
    offset: Point<Pixels>,
    edge: Option<(i8, std::time::Instant)>,
}

impl Preview {
    // A short dwell lets the pointer cross the edge without losing the
    // target. Continue scrolling while held, even without mouse movement.
    fn scroll_edge(&mut self, scroll: &ScrollHandle, w: &mut Window) {
        let bounds = scroll.bounds();
        let y = w.mouse_position().y;
        let step = if y < bounds.top() + px(10.) {
            1
        } else if y >= bounds.bottom() - px(10.) {
            -1
        } else {
            self.edge = None;
            return;
        };
        let old = scroll.offset().y;
        let next = (old + px(step as f32 * HOUR / 4.)).clamp(-scroll.max_offset().y, px(0.));
        if next == old {
            return;
        }
        let now = std::time::Instant::now();
        match self.edge {
            Some((dir, at)) if dir == step && at <= now => {
                self.edge = Some((step, now + Duration::from_millis(100)));
                let scroll = scroll.clone();
                w.on_next_frame(move |w, cx| {
                    if cx.has_active_drag() && scroll.offset().y == old && w.mouse_position().y == y
                    {
                        scroll.set_offset(point(px(0.), next));
                        w.refresh();
                    }
                });
            }
            Some((dir, _)) if dir == step => (),
            _ => self.edge = Some((step, now + Duration::from_millis(450))),
        }
        w.request_animation_frame();
    }
}

#[derive(Debug, PartialEq)]
struct Slot {
    date: NaiveDate,
    minute: u32,
    origin: Point<Pixels>,
    width: f32,
}

fn hit(
    mode: Mode,
    date: NaiveDate,
    bounds: gpui_kit::Bounds<Pixels>,
    scroll: Pixels,
    pointer: Point<Pixels>,
) -> Option<Slot> {
    if !matches!(mode, Mode::Day | Mode::Week) || !bounds.contains(&pointer) {
        return None;
    }
    let available = bounds.size.width.to_f64() as f32;
    let gutter = axis(mode, available);
    let (first, n) = if mode == Mode::Week {
        (monday(date), 7.)
    } else {
        (date, 1.)
    };
    let width = (available - gutter) / n;
    let origin = bounds.origin + point(px(gutter), scroll);
    let local = pointer - origin;
    let day = (local.x.to_f64() as f32 / width).floor();
    let half = (local.y.to_f64() as f32 / (HOUR / 2.)).floor();
    if !(0. ..n).contains(&day) || !(0. ..48.).contains(&half) {
        return None;
    }
    Some(Slot {
        date: first + TimeDelta::days(day as i64),
        minute: half as u32 * 30,
        origin: origin + point(px(day * width), px(half * HOUR / 2.)),
        width,
    })
}

fn placement(
    date: NaiveDate,
    minute: Option<u32>,
    previous: Option<TimeBlock>,
    zone: Tz,
) -> Option<TimeBlock> {
    let at = match minute {
        Some(m) => date.and_hms_opt(m / 60, m % 60, 0)?,
        None => date.and_time(previous?.start.with_timezone(&zone).time()),
    };
    place_block(at, previous, zone)
}

impl Render for Preview {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pointer = w.mouse_position();
        // GPUI anchors the drag view at the source. Keep its label beside the
        // pointer even if the original row was wider than the target column.
        let offset = self.offset - pointer;
        let mut view = div().size(px(1.)).relative();
        let mut tint = colors().blue;
        let mut label = self.source.title.clone();
        let mut pos = pointer + point(px(14.), px(12.));
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            if !self.source.current(app) {
                tint = colors().red;
                label = "日程已更新，请重新拖动".into();
            } else if let Some(slot) = app.slot_at(pointer) {
                self.scroll_edge(app.time_scroll(), w);
                let desk = &app.shown;
                let previous = desk
                    .view
                    .rows
                    .iter()
                    .find(|r| r.item.id == self.source.id)
                    .and_then(|r| r.item.block);
                if let Some(block) = placement(slot.date, Some(slot.minute), previous, desk.zone) {
                    let occupied = desk.view.rows.iter().any(|r| {
                        r.item.id != self.source.id
                            && r.item
                                .block
                                .is_some_and(|b| b.start < block.end && b.end > block.start)
                    });
                    let end = clock(block.end, slot.date, desk.zone);
                    let height = (end.saturating_sub(slot.minute) as f32 * HOUR / 60.).max(12.);
                    let bounds = app.time_scroll().bounds();
                    let top = slot.origin.y.max(bounds.top());
                    let height = (slot.origin.y + px(height)).min(bounds.bottom()) - top;
                    label = format!(
                        "{}  ·  {}",
                        agenda::time_label(desk, block),
                        if occupied {
                            "重叠，松开后核对"
                        } else {
                            &self.source.title
                        }
                    );
                    if occupied {
                        tint = colors().amber;
                    }
                    let origin = slot.origin + offset;
                    view = view.child(
                        div()
                            .absolute()
                            .top(top + offset.y)
                            .left(origin.x)
                            .w(px(slot.width))
                            .h(height)
                            .border_2()
                            .rounded_md()
                            .border_color(rgb(tint))
                            .bg(rgba(tint << 8 | 0x44)),
                    );
                    pos = point(slot.origin.x, slot.origin.y - px(34.));
                } else {
                    tint = colors().red;
                    label = "此时刻不存在或有歧义".into();
                }
            }
        }
        let width = px(225.);
        let max = w.viewport_size();
        let left = pos.x.min(max.width - width - px(4.)).max(px(4.));
        let top = pos.y.min(max.height - px(38.)).max(px(4.));
        view.child(
            div()
                .absolute()
                .left(left + offset.x)
                .top(top + offset.y)
                .w(width)
                .px_2()
                .py_1()
                .rounded_md()
                .shadow_md()
                .bg(rgb(tint))
                .text_color(rgb(colors().bg))
                .text_size(px(13.))
                .truncate()
                .child(label),
        )
    }
}

impl Navigation {
    /// Keyboard navigation should follow the selected appointment without
    /// re-centering an already visible time block or disturbing manual scroll.
    pub(in crate::desk) fn reveal_day_block(&self, desk: &Desk, block: TimeBlock) {
        let Some(visible) = clipped(block, desk.view.date, desk.zone) else {
            return;
        };
        let y = clock(visible.start, desk.view.date, desk.zone) as f32 * HOUR / 60.;
        let scroll = &self.day_scroll;
        let top = -scroll.offset().y.to_f64() as f32;
        let height = scroll.bounds().size.height.to_f64() as f32;
        if height == 0. || y < top || y + HOUR.min(height) > top + height {
            scroll.set_offset(point(px(0.), px(-(y - HOUR).max(0.))));
        }
    }
}

impl Workbench {
    fn placement_selection(&self) -> Option<&Row> {
        self.selected()
            .filter(|r| self.nav.calendar_details == CalendarDetails::Work && self.can_place(r))
    }

    pub(in crate::desk::ui) fn can_place(&self, r: &Row) -> bool {
        self.page == Page::Board
            && r.item.status.is_active()
            && !r.item.inbox
            && !self.sending
            && !self.nav.multi
            && !self.shown.confirm
            && self.offline.is_none()
            && self.form.is_none()
            && self.shown.can_write_work()
    }

    pub(super) fn drop_slot(
        &mut self,
        dragged: Option<&DragBlock>,
        date: NaiveDate,
        minute: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = if let Some(source) = dragged {
            if !source.current(self) {
                self.error = Some("工作区已变化，请核对时间后再移动。".into());
                cx.notify();
                return;
            }
            source.id
        } else if let Some(r) = self.placement_selection() {
            r.item.id
        } else {
            self.go_day(date, window, cx);
            return;
        };
        let Some(r) = self
            .shown
            .view
            .rows
            .iter()
            .find(|r| r.item.id == id && self.can_place(r))
        else {
            return;
        };
        let previous = r.item.block;
        let Some(block) = placement(date, minute, previous, self.shown.zone) else {
            self.error = Some("这个时间不存在或有两种偏移，请在「安排」中指定准确时间。".into());
            cx.notify();
            return;
        };
        if dragged.is_none() {
            // A click in empty space must not silently move the focused item.
            self.edit(
                if previous.is_some() {
                    "移动时段"
                } else {
                    "安排时间"
                },
                FormKind::Schedule,
                &FormValue::schedule(&self.shown, Some(block)),
                window,
                cx,
            );
        } else if previous != Some(block) {
            self.place_event(id, block, window, cx);
        }
    }

    pub(in crate::desk::ui) fn draggable(
        &self,
        card: Stateful<Div>,
        row: &Row,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.can_place(row) || (self.nav.mode == Mode::Month && row.item.block.is_none()) {
            return card;
        }
        let source = DragBlock {
            view_date: self.shown.view.date,
            mode: self.nav.mode,
            id: row.item.id,
            title: row.item.title.clone(),
            scope: self.shown.scope,
            cursor: self.shown.view.cursor.clone(),
        };
        let app = cx.weak_entity();
        card.cursor_grab()
            .on_drag(source, move |source, offset, _, cx| {
                cx.new(|_| Preview {
                    source: source.clone(),
                    edge: None,
                    offset,
                    app: app.clone(),
                })
            })
    }

    pub(super) fn event_button(
        &self,
        row: &Row,
        date: NaiveDate,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.item.id;
        let card = column()
            .id(format!("{key}-{date}-{id}"))
            .overflow_hidden()
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, w, cx| {
                cx.stop_propagation();
                app.pick_event(id, date, w, cx);
            }));
        self.draggable(card, row, cx)
    }

    fn time_scroll(&self) -> &ScrollHandle {
        if self.nav.mode == Mode::Day {
            &self.nav.day_scroll
        } else {
            &self.week_scroll
        }
    }

    fn slot_at(&self, pointer: Point<Pixels>) -> Option<Slot> {
        let scroll = self.time_scroll();
        hit(
            self.nav.mode,
            self.shown.view.date,
            scroll.bounds(),
            scroll.offset().y,
            pointer,
        )
    }

    pub(in crate::desk::ui) fn hour_stepper(&self, cx: &mut Context<Self>) -> Div {
        let mut head = row().gap_0().flex_none();
        for (step, name) in [(-1, "更早"), (1, "更晚")] {
            head = head.child(
                control(name)
                    .px_1()
                    .h(px(26.))
                    .text_color(rgb(colors().muted))
                    .text_size(px(13.))
                    .child(name)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let scroll = &app.nav.day_scroll;
                        let page = (scroll.bounds().size.height.to_f64() as f32 / HOUR)
                            .floor()
                            .max(1.);
                        let y = scroll.offset().y - px(step as f32 * page * HOUR);
                        scroll.set_offset(point(px(0.), y.clamp(-scroll.max_offset().y, px(0.))));
                        cx.notify();
                    })),
            );
        }

        head
    }

    pub(in crate::desk::ui) fn day_schedule(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let days = days_from::<1>(&self.shown, self.shown.view.date);
        self.timeline(&days, width, cx)
    }

    pub(super) fn timeline(
        &self,
        days: &[Day],
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let desk = &self.shown;
        let now = Utc::now().with_timezone(&desk.zone);
        let axis = axis(self.nav.mode, width);
        let col_width = (width - axis) / days.len() as f32;
        let ruler = column()
            .w(px(axis))
            .flex_none()
            .children((0..24).map(|hour| {
                mono(if axis < 44. {
                    format!("{hour:02}")
                } else {
                    format!("{hour:02}:00")
                })
                .h(px(HOUR))
                .text_size(px(12.))
                .pt_1()
                .text_center()
                .border_t_1()
                .border_color(rgb(colors().rule))
                .text_color(rgb(colors().muted))
            }));
        let mut timeline = row()
            .gap_0()
            .items_stretch()
            .w_full()
            .h(px(24. * HOUR))
            .flex_none()
            .child(ruler);
        let place = self.placement_selection().is_some();
        for day in days {
            let date = day.date;
            let mut col = column()
                .relative()
                .flex_1()
                .bg(rgb(if days.len() == 1 {
                    colors().bg
                } else {
                    selected_bg(date, desk.view.date)
                }))
                .border_l_1()
                .border_color(rgb(colors().rule));
            for half in 0..48 {
                let minute = half * 30;
                let mut slot = div()
                    .id(("slot", half as usize))
                    .group("calendar-slot")
                    .h(px(HOUR / 2.))
                    .flex_none();
                if half % 2 == 0 {
                    slot = slot.border_t_1().border_color(rgb(colors().rule));
                }
                if place || days.len() > 1 {
                    slot = slot
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(colors().hover)))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.drop_slot(None, date, Some(minute), w, cx)
                        }));
                }
                if place {
                    slot = slot.child(
                        caption(if col_width < 76. {
                            hhmm(minute)
                        } else {
                            format!("＋ {}", hhmm(minute))
                        })
                        .text_size(px(12.))
                        .pl_1()
                        .text_color(rgb(colors().blue))
                        .invisible()
                        .group_hover("calendar-slot", |s| s.visible()),
                    );
                }
                col = col.child(slot);
            }
            for event in &day.events {
                col = col.child(self.week_event(date, event, col_width / event.width as f32, cx));
            }
            if date == now.date_naive() {
                let minute = now.num_seconds_from_midnight() as f32 / 60.;
                col = col.child(
                    div()
                        .absolute()
                        .top(px(minute * HOUR / 60.))
                        .w_full()
                        .h(px(1.))
                        .bg(rgb(colors().red)),
                );
            }
            timeline = timeline.child(col.id(format!("time-col-{date}")));
        }
        let scroll = self.time_scroll();
        if scroll.bounds().size.height == px(0.) && scroll.offset().y == px(0.) {
            let first = days
                .iter()
                .filter_map(|d| d.events.first())
                .map(|e| e.start / 60)
                .min()
                .unwrap_or(8);
            let hour = if days.len() == 1 {
                first.saturating_sub(u32::from(first > 8))
            } else {
                first.min(8)
            };
            scroll.set_offset(point(px(0.), px(-HOUR * hour as f32)));
        }
        // One target also covers occupied slots. Dropping there must reach the
        // same conflict review as a move made from the schedule editor.
        column()
            .id("timeline")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .on_drop(cx.listener(|app, item: &DragBlock, w, cx| {
                if let Some(slot) = app.slot_at(w.mouse_position()) {
                    app.drop_slot(Some(item), slot.date, Some(slot.minute), w, cx)
                }
            }))
            .child(timeline)
    }

    pub(super) fn to_schedule(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let mut tray = row()
            .flex_none()
            .px_3()
            .h(px(48.))
            .border_t_1()
            .border_color(rgb(colors().border));
        let mut pending = desk.view.rows.iter().filter(|r| r.unscheduled).peekable();
        if pending.peek().is_some() {
            let mut cards = row().id("unscheduled").flex_1().overflow_x_scroll();
            for item in pending {
                let label = if item.yesterday {
                    "昨日未完"
                } else if item.overdue {
                    "已逾期"
                } else {
                    ""
                };
                let text = if label.is_empty() {
                    item.item.title.clone()
                } else {
                    format!("{label} · {}", item.item.title)
                };
                cards = cards.child(
                    self.event_button(item, desk.view.date, "pending", cx)
                        .flex_none()
                        .max_w(px(210.))
                        .px_2()
                        .py_1()
                        .bg(rgb(colors().card))
                        .rounded_md()
                        .hover(|s| s.bg(rgb(colors().hover)))
                        .text_size(px(13.))
                        .text_color(rgb(if label.is_empty() {
                            colors().sky
                        } else {
                            colors().amber
                        }))
                        .child(div().truncate().child(text)),
                );
            }
            tray = tray.child(caption("待安排")).child(cards);
            if width >= 660. && desk.can_write_work() {
                tray = tray.child(caption("拖到时间轴安排"));
            }
        } else if self.placement_selection().is_some() {
            tray = tray.child(caption("点空白处安排所选工作，拖动时段改期"));
        } else {
            tray = tray.child(caption("点日期查看当天安排"));
        }
        tray
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, size};

    #[test]
    fn scroll_and_day_boundaries_use_the_same_half_hour_in_preview_and_drop() {
        let date = "2026-12-16".parse().unwrap();
        let bounds = Bounds::new(point(px(30.), px(90.)), size(px(764.), px(200.)));
        let scroll = px(-HOUR * 8.);
        let at = |mode, x, y| hit(mode, date, bounds, scroll, point(px(x), px(y)));
        assert_eq!(at(Mode::Day, 78., 90.), None);
        assert_eq!(at(Mode::Day, 79., 89.), None);
        assert_eq!(at(Mode::Day, 79., 90.).unwrap().minute, 8 * 60);
        assert_eq!(at(Mode::Day, 175., 113.).unwrap().minute, 8 * 60);
        assert_eq!(at(Mode::Day, 175., 114.).unwrap().minute, 8 * 60 + 30);
        assert_eq!(at(Mode::Week, 93., 110.), None);
        assert_eq!(at(Mode::Week, 94., 110.).unwrap().date, monday(date));
        assert_eq!(at(Mode::Week, 294., 114.).unwrap().date, date);
        assert_eq!(
            at(Mode::Week, 793., 111.).unwrap().date,
            monday(date) + TimeDelta::days(6)
        );
        assert_eq!(at(Mode::Week, 794., 111.), None);
        assert_eq!(at(Mode::Week, 293., 291.), None);
        assert_eq!(at(Mode::Month, 293., 111.), None);
    }
}
