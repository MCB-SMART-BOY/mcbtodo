//! One row per work item, including work brought forward from a previous day.
use super::*;
use chrome::{control, minutes};
use navigation::scheduled;

pub(super) fn waiting(r: &Row) -> usize {
    r.blocked_by.len() + r.outside_blockers.unwrap_or_default()
}
pub(super) fn scope_name(desk: &Desk, id: Id) -> String {
    desk.scopes
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| "关联范围".into())
}
pub(super) fn scope_dot(desk: &Desk, id: Id) -> Div {
    div()
        .flex_none()
        .size(px(7.))
        .rounded_full()
        .bg(rgb(calendar::scope_color(desk, id).0))
}
pub(super) fn state(r: &Row) -> Div {
    if !r.item.status.is_active() {
        icon(Icon::Check, MINT)
    } else if !r.ready {
        icon(Icon::Lock, AMBER)
    } else {
        div()
            .size(px(16.))
            .rounded_full()
            .border_2()
            .border_color(rgb(MUTED))
            .flex_none()
    }
}
pub(super) fn time_label(desk: &Desk, b: TimeBlock) -> String {
    let start = b.start.with_timezone(&desk.zone);
    let end = b.end.with_timezone(&desk.zone);
    let span = (end.date_naive() - start.date_naive()).num_days();
    format!(
        "{}–{}{}",
        start.format("%R"),
        end.format("%R"),
        if span == 0 {
            String::new()
        } else {
            format!("+{span}")
        }
    )
}
fn date_label(desk: &Desk, r: &Row) -> (String, u32) {
    if let Some(b) = r.item.block
        && scheduled(r, desk)
    {
        return (time_label(desk, b), MUTED);
    }
    if r.yesterday {
        return ("昨日未完成".into(), AMBER);
    }
    if r.overdue {
        return (
            format!(
                "逾期 {} 天",
                (desk.view.date - r.item.due.unwrap()).num_days()
            ),
            RED,
        );
    }
    if r.item.due == Some(desk.view.date) {
        return ("当日截止".into(), AMBER);
    }
    if let Some(b) = r.item.block {
        let start = b.start.with_timezone(&desk.zone);
        if start.date_naive() < desk.view.date && r.item.status.is_active() {
            return ("待重新安排".into(), AMBER);
        }
        return (start.format("%m/%d %R").to_string(), MUTED);
    }
    ("待安排".into(), SKY)
}
impl Workbench {
    pub(super) fn mark_all(&mut self, cx: &mut Context<Self>) {
        if !self.enabled(Task::Multi) {
            return;
        }
        let visible = self.nav.indices(&self.shown);
        self.nav.clear_marks();
        self.nav.marked = visible
            .into_iter()
            .filter_map(|i| {
                let item = &self.shown.view.rows[i].item;
                item.status.is_active().then_some(item.id)
            })
            .collect();
        self.nav.multi = !self.nav.marked.is_empty();
        if !self
            .shown
            .focus
            .is_some_and(|id| self.nav.marked.contains(&id))
            && let Some(&id) = self.nav.marked.first()
        {
            self.select(id, cx);
        }
        cx.notify();
    }
    pub(super) fn shift_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.marked.len() < 2 {
            self.schedule_selection(w, cx);
            return;
        }
        if let Some(from) = self.marked_start() {
            self.nav.shift = from.succ_opt().map(|to| (from, to));
            self.error = None;
            self.nav.repeat = 0;
        } else {
            self.error = Some("未定时的工作请先安排时间。".into());
        }
        cx.notify()
    }
    pub(super) fn schedule_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.nav.marked.as_slice() {
            [] => {}
            [one] => {
                self.select(*one, cx);
                self.nav.clear_marks();
                self.start_schedule(w, cx);
            }
            _ => self.edit(
                "连续排期",
                "/slots",
                &FormValue::schedule(&self.shown, None),
                w,
                cx,
            ),
        }
    }
    fn agenda_row(
        &self,
        r: &Row,
        n: usize,
        timeline: bool,
        width: f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = r.item.id;
        let focused = Some(id) == self.shown.focus;
        let active = r.item.status.is_active();
        let checked = self.nav.marked.iter().position(|&i| i == id);
        let compact = width < 555.;
        let (time, tint) = date_label(&self.shown, r);
        let duration = r
            .item
            .block
            .map_or_else(|| "—".into(), |b| minutes((b.end - b.start).num_minutes()));
        let mut line = row()
            .id(ElementId::named_usize("work", n))
            .h(px(h))
            .w_full()
            .px(px(if compact { 10. } else { 22. }))
            .gap_3()
            .border_l(px(3.))
            .border_color(rgb(if focused {
                BLUE
            } else if checked.is_some() {
                VIOLET
            } else {
                BG
            }))
            .cursor_pointer()
            .bg(rgb(if focused {
                SELECT
            } else if checked.is_some() {
                0x332e4b
            } else {
                BG
            }))
            .hover(move |s| s.bg(rgb(if focused { SELECT } else { CARD })))
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |app, _, w, cx| {
                    if app.form.is_none() && !app.sending {
                        if !app.nav.multi {
                            app.select(id, cx);
                        }
                        app.open_panel(Panel::Actions, w, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |app, e: &gpui_kit::ClickEvent, w, cx| {
                if app.form.is_some() || app.sending {
                    return;
                }
                if app.page == Page::Review {
                    app.select(id, cx);
                    return;
                }
                if active
                    && app.shown.can_write_work()
                    && (e.modifiers().control || e.modifiers().shift)
                {
                    if e.modifiers().shift {
                        let visible = app.nav.indices(&app.shown);
                        let pos = |needle| {
                            visible
                                .iter()
                                .position(|&i| Some(app.shown.view.rows[i].item.id) == needle)
                        };
                        if let (Some(from), Some(to)) = (pos(app.shown.focus), pos(Some(id))) {
                            app.nav.multi = true;
                            for &i in &visible[from.min(to)..=from.max(to)] {
                                let item = &app.shown.view.rows[i].item;
                                if item.status.is_active() && !app.nav.marked.contains(&item.id) {
                                    app.nav.marked.push(item.id);
                                }
                            }
                            app.select(id, cx);
                            return;
                        }
                    }
                    if !app.nav.multi && app.shown.focus != Some(id) {
                        app.toggle_selection(cx);
                    }
                    app.nav.multi = true;
                    app.mark(id, cx);
                    return;
                }
                if app.nav.multi && active {
                    app.mark(id, cx);
                    return;
                }
                app.select(id, cx);
                if e.click_count() > 1 {
                    app.perform(Task::Details, w, cx);
                } else if w.viewport_size().width < px(780.) {
                    app.nav.compact_details = true;
                }
            }));
        if timeline {
            line = self.draggable(line, r, cx);
        }
        if self.nav.mode == Mode::Items && !self.nav.multi {
            let (status, ink) = inspect::status(r);
            let mut name = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(r.item.title.clone());
            if focused {
                name = name.font_weight(FontWeight::SEMIBOLD);
            }
            if !active {
                name = name.text_color(rgb(MUTED)).line_through();
            }
            let label = r.item.block.map_or_else(
                || "未排期".into(),
                |b| {
                    b.start
                        .with_timezone(&self.shown.zone)
                        .format("%m-%d   %R")
                        .to_string()
                },
            );
            let mut item = row()
                .h_full()
                .gap_3()
                .flex_1()
                .min_w_0()
                .border_b_1()
                .border_color(rgb(RULE));
            if width >= 710. {
                item = item
                    .child(div().h_full().w(px(1.)).bg(rgb(BORDER)))
                    .child(mono(format!("#{}", &id.to_string()[..6])).text_color(rgb(MUTED)));
            }
            item = item.child(name).child(
                mono(label)
                    .w(px(if compact {
                        97.
                    } else {
                        (width * 0.22).min(245.)
                    }))
                    .flex_none()
                    .text_color(rgb(if r.unscheduled { AMBER } else { MUTED })),
            );
            if !compact {
                let desc = if waiting(r) > 0 && active {
                    format!("等待 {} 项", waiting(r))
                } else {
                    status.to_owned()
                };
                item = item.child(
                    row()
                        .w(px((width * 0.16).min(185.)))
                        .flex_none()
                        .child(state(r))
                        .child(caption(desc).text_color(rgb(ink))),
                );
            } else {
                item = item.child(state(r));
            }
            return line
                .child(
                    item.child(
                        control(ElementId::named_usize("graph", n))
                            .child(icon(Icon::Graph, if focused { BLUE } else { MUTED }))
                            .on_click(cx.listener(move |app, _, w, cx| {
                                cx.stop_propagation();
                                if app.form.is_none() && !app.sending {
                                    app.remember();
                                    app.select(id, cx);
                                    app.set_mode(Mode::Graph, w, cx);
                                }
                            })),
                    ),
                )
                .into_any_element();
        }
        let mut inside = row()
            .h_full()
            .gap_3()
            .flex_1()
            .min_w_0()
            .border_b_1()
            .border_color(rgb(if focused { SELECT } else { RULE }));
        if self.nav.multi {
            inside = inside.child(
                row()
                    .justify_center()
                    .flex_none()
                    .size(px(21.))
                    .border_1()
                    .border_color(rgb(if checked.is_some() { VIOLET } else { BORDER }))
                    .bg(rgb(if checked.is_some() { VIOLET } else { BG }))
                    .rounded_sm()
                    .text_color(rgb(BG))
                    .child(checked.map_or_else(String::new, |i| (i + 1).to_string())),
            );
        } else if !compact {
            inside = inside.child(row().w(px(25.)).flex_none().child(
                if timeline && self.can_place(r) {
                    let dot = || {
                        div()
                            .size(px(3.))
                            .rounded_full()
                            .bg(rgb(if focused { SKY } else { MUTED }))
                    };
                    row()
                        .gap_1()
                        .justify_center()
                        .size(px(21.))
                        .cursor_grab()
                        .children(
                            (0..2).map(|_| {
                                column().gap(px(3.)).child(dot()).child(dot()).child(dot())
                            }),
                        )
                } else if focused {
                    icon(Icon::Right, BLUE)
                } else {
                    mono((n + 1).to_string())
                        .text_size(px(12.))
                        .text_color(rgb(0x7d89ac))
                },
            ));
        }
        let color = if !active {
            0x737e9e
        } else if focused && tint == MUTED {
            BLUE
        } else {
            tint
        };
        let clock = mono(time)
            .text_size(px(if compact { 12. } else { 14. }))
            .w(px(if compact {
                93.
            } else if width >= 740. {
                139.
            } else {
                106.
            }))
            .flex_none()
            .text_color(rgb(color));
        if self.page == Page::Board && active && self.shown.can_write_work() && !self.nav.multi {
            inside = inside.child(
                clock
                    .id(ElementId::named_usize("time", n))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(BLUE)).underline())
                    .on_click(cx.listener(move |app, _, w, cx| {
                        cx.stop_propagation();
                        if app.form.is_none() && !app.sending {
                            app.select(id, cx);
                            app.start_schedule(w, cx);
                        }
                    })),
            );
        } else {
            inside = inside.child(clock);
        }
        if self.page == Page::Board && r.ready && self.shown.can_write_work() && !self.nav.multi {
            inside = inside.child(
                row()
                    .justify_center()
                    .size(px(24.))
                    .flex_none()
                    .rounded_full()
                    .cursor_pointer()
                    .child(state(r))
                    .id(ElementId::named_usize("check", n))
                    .hover(|s| s.border_color(rgb(MINT)).bg(rgb(0x3b4b40)))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        cx.stop_propagation();
                        if app.form.is_none() && !app.sending {
                            app.select(id, cx);
                            app.perform(Task::Done, w, cx);
                        }
                    })),
            );
        } else {
            if let Some(&first) = r.blocked_by.first()
                && active
                && !self.nav.multi
            {
                inside = inside.child(
                    row()
                        .size(px(24.))
                        .justify_center()
                        .cursor_pointer()
                        .child(state(r))
                        .id(ElementId::named_usize("locked", n))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            cx.stop_propagation();
                            app.follow(first, w, cx);
                        })),
                );
            } else {
                inside = inside.child(row().size(px(24.)).justify_center().child(state(r)));
            }
        }
        let mut name = div()
            .min_w_0()
            .flex_1()
            .truncate()
            .text_size(px(15.))
            .text_color(rgb(if focused { TEXT } else { 0xc2ceea }))
            .child(r.item.title.clone());
        if !active {
            name = name.line_through().text_color(rgb(0x7884a4));
        }
        if focused {
            name = name.font_weight(FontWeight::BOLD);
        }
        inside = inside.child(name);
        if !compact {
            let mut origin = row()
                .w(px(if width >= 740. { 158. } else { 106. }))
                .min_w_0()
                .text_color(rgb(MUTED));
            if active && !r.ready {
                origin = origin
                    .child(icon(Icon::Lock, AMBER))
                    .child(caption(format!("等待 {} 项", waiting(r))).text_color(rgb(AMBER)));
            } else {
                origin = origin
                    .child(scope_dot(&self.shown, r.item.home))
                    .child(div().truncate().child(scope_name(&self.shown, r.item.home)));
            }
            if let Some(&first) = r.blocked_by.first()
                && active
                && !self.nav.multi
            {
                inside = inside.child(
                    origin
                        .id(ElementId::named_usize("waiting", n))
                        .hover(|s| s.bg(rgb(HOVER)))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            cx.stop_propagation();
                            app.follow(first, w, cx);
                        })),
                );
            } else {
                inside = inside.child(origin);
            }
        }
        if width > 430. {
            inside = inside.child(
                mono(duration)
                    .w(px(60.))
                    .text_right()
                    .text_color(rgb(color)),
            );
        }
        line = line.child(inside);
        line.into_any_element()
    }

    pub(super) fn agenda(
        &self,
        width: f32,
        height: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let indices = self.nav.indices(&self.shown);
        let rows = &self.shown.view.rows;
        let total = indices.len();
        if self.first_work() {
            return column().flex_1().child(self.start_here(width, cx));
        }
        let timeline =
            self.nav.mode == Mode::Day && !self.nav.multi && (!rail || !self.nav.weekly_load);
        let count = |f: fn(&Row) -> bool| indices.iter().filter(|&&i| f(&rows[i])).count();
        let completed = count(|r| !r.item.status.is_active());
        let mut pane = column().flex_1();
        let mut summary = row()
            .flex_none()
            .h(px(46.))
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(rgb(RULE));
        if self.nav.multi {
            let n = self.nav.marked.len();
            let outside = n.saturating_sub(
                indices
                    .iter()
                    .filter(|&&i| self.nav.marked.contains(&rows[i].item.id))
                    .count(),
            );
            summary = summary
                .child(caption(if outside > 0 {
                    format!("已选 {n} 项 · 另日 {outside} 项")
                } else {
                    format!("已选 {n} 项")
                }))
                .child(div().flex_1());
            let scheduled: Vec<_> = rows
                .iter()
                .filter(|r| self.nav.marked.contains(&r.item.id))
                .filter_map(|r| r.item.block)
                .collect();
            if self.nav.repeat > 0 {
                summary =
                    summary.child(mono(format!("扩选 {}", self.nav.repeat)).text_color(rgb(SKY)));
            } else if width >= 530. && !scheduled.is_empty() {
                let duration = scheduled
                    .iter()
                    .map(|b| (b.end - b.start).num_minutes())
                    .sum();
                summary = summary.child(caption(format!("已排 {}", minutes(duration))));
            }
            if self.page == Page::Board && n > 1 && n == scheduled.len() {
                summary = summary.child(
                    control("tomorrow")
                        .bg(rgb(BLUE))
                        .text_color(rgb(BG))
                        .child("整体改期")
                        .on_click(cx.listener(|app, _, w, cx| app.shift_selection(w, cx))),
                );
            }
            if self.page == Page::Board && n > 0 {
                summary = summary.child(
                    control("slots")
                        .bg(rgb(SELECT))
                        .text_color(rgb(SKY))
                        .child(if n > 1 { "连续排期" } else { "排期" })
                        .on_click(cx.listener(|app, _, w, cx| app.schedule_selection(w, cx))),
                );
            }
        } else if self.nav.mode == Mode::Items {
            for (filter, label) in [
                (Filter::All, "全部"),
                (Filter::Review, "待处理"),
                (Filter::Ready, "可执行"),
                (Filter::Waiting, "等待"),
                (Filter::Completed, "已完成"),
            ] {
                let mut b = control(label)
                    .px_1()
                    .text_size(px(13.))
                    .child(label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if app.form.is_some() || app.sending {
                            return;
                        }
                        app.remember();
                        app.nav.filter = filter;
                        app.nav.reset_focus(&mut app.shown);
                        cx.notify();
                    }));
                if self.nav.filter == filter {
                    b = b.bg(rgb(SELECT)).text_color(rgb(BLUE));
                }
                summary = summary.child(b);
            }
            if !self.nav.query.is_empty() && !self.nav.finding {
                summary = summary.child(
                    control("clear-filter")
                        .child(caption(self.nav.query.clone()).max_w(px(120.)).truncate())
                        .child(icon(Icon::Close, MUTED))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.form.is_some() || app.sending {
                                return;
                            }
                            app.nav.query.clear();
                            app.nav.reset_focus(&mut app.shown);
                            cx.notify();
                        })),
                );
            }
            if width > 605. {
                summary = summary
                    .child(div().flex_1())
                    .child(caption(format!("{total} 项")));
            }
        } else {
            let carried = count(|r| r.yesterday);
            let late = count(|r| r.overdue);
            let unplaced = count(|r| r.unscheduled && !r.yesterday);
            if width >= 480. {
                summary = summary.child(caption("当日"));
            }
            if width >= 700. && carried + late == 0 {
                let date = self.shown.view.date;
                for project in calendar::active_projects(&self.shown)
                    .into_iter()
                    .filter(|s| {
                        s.project
                            .and_then(|p| p.active)
                            .is_some_and(|span| span.start() <= date && date <= span.through())
                    })
                    .take(if width >= 850. {
                        3
                    } else if width >= 765. {
                        2
                    } else {
                        1
                    })
                {
                    let id = project.id;
                    summary = summary.child(
                        chip(
                            project.name.clone(),
                            rgb(calendar::scope_color(&self.shown, id).0),
                        )
                        .id(format!("active-{id}"))
                        .max_w(px(124.))
                        .truncate()
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.show_calendar_details(
                                navigation::CalendarDetails::Project(id),
                                w,
                                cx,
                            )
                        })),
                    );
                }
            }
            if carried > 0 {
                summary = summary.child(chip(format!("昨日未完 {carried}"), rgb(AMBER)));
            }
            if late > 0 {
                summary = summary.child(chip(format!("逾期 {late}"), rgb(RED)));
            }
            if unplaced > 0 {
                summary = summary.child(chip(format!("待安排 {unplaced}"), rgb(SKY)));
            }
            if width >= 555. || (late + carried + unplaced) == 0 {
                let load: i64 = indices
                    .iter()
                    .filter_map(|&i| rows[i].item.block)
                    .map(|b| calendar::day_minutes(b, self.shown.view.date, self.shown.zone))
                    .sum();
                if load > 0 {
                    summary = summary.child(chip(format!("已排 {}", minutes(load)), rgb(BLUE)));
                }
                if width >= 600. && total > 0 {
                    summary =
                        summary.child(chip(format!("可执行 {}", count(|r| r.ready)), rgb(MINT)));
                }
            }
            if total > 0 {
                summary = summary
                    .child(div().flex_1())
                    .child(caption(format!("{completed} / {total} 已完成")).truncate());
            }
        }
        if total > 0
            || self.nav.mode == Mode::Items
            || self.nav.multi
            || !calendar::active_projects(&self.shown).is_empty()
        {
            pane = pane.child(summary);
        }
        if total == 0 {
            let empty = self.shown.view.rows.is_empty();
            let mut space = column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icon(Icon::Calendar, BLUE))
                .child(title(if empty {
                    "这里还没有工作"
                } else if self.nav.mode == Mode::Day {
                    "这一天还没有安排"
                } else {
                    "没有匹配的工作"
                }));
            if self.shown.can_write_work() {
                space = space
                    .child(caption(if self.nav.mode == Mode::Items {
                        "换个筛选条件，或直接新建工作。"
                    } else {
                        "新建工作后，拖到时间轴就能安排时间。"
                    }))
                    .child(
                        control("first")
                            .bg(rgb(BLUE))
                            .text_color(rgb(BG))
                            .child("新建工作")
                            .on_click(cx.listener(|app, _, w, cx| app.new_work(w, cx))),
                    );
            }
            return pane.child(space);
        }
        if timeline && !rail {
            pane = pane.child(
                column()
                    .flex_none()
                    .h(px((height * 0.27).clamp(108., 198.)))
                    .px_3()
                    .child(self.day_schedule(width - 24., cx)),
            );
        }
        let compact = width < 555.;
        let mut head = row()
            .flex_none()
            .px(px(if compact { 13. } else { 25. }))
            .gap_3()
            .h(px(37.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER));
        if self.nav.mode == Mode::Items && !self.nav.multi {
            head = head
                .child(caption("项目 / 工作项").flex_1())
                .child(caption("安排").w(px(if compact {
                    97.
                } else {
                    (width * 0.22).min(245.)
                })));
            if !compact {
                head = head.child(caption("状态").w(px((width * 0.16).min(185.))));
            }
            head = head.child(
                caption("依赖图")
                    .w(px(if compact { 60. } else { 42. }))
                    .text_right(),
            );
            let mut entries = Vec::with_capacity(total);
            let mut previous = None;
            for (n, &i) in indices.iter().enumerate() {
                let home = rows[i].item.home;
                if previous != Some(home) {
                    entries.push((i, None));
                    previous = Some(home);
                }
                entries.push((i, Some(n)));
            }
            let mut counts = std::collections::HashMap::new();
            for &i in &indices {
                *counts.entry(rows[i].item.home).or_insert(0usize) += 1;
            }
            return pane.child(head).child(
                uniform_list(
                    "items",
                    entries.len(),
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| {
                                let &(idx, n) = entries.get(i)?;
                                let r = app.shown.view.rows.get(idx)?;
                                if let Some(n) = n {
                                    return Some(app.agenda_row(r, n, false, width, 45., cx));
                                }
                                let home = r.item.home;
                                Some(
                                    row()
                                        .w_full()
                                        .bg(rgb(CARD))
                                        .h(px(45.))
                                        .px_5()
                                        .child(scope_dot(&app.shown, home))
                                        .child(
                                            title(scope_name(&app.shown, home)).text_size(px(15.)),
                                        )
                                        .child(caption(format!(
                                            "{} 项",
                                            counts.get(&home).copied().unwrap_or_default()
                                        )))
                                        .child(
                                            caption(app.shown.project_dates(home))
                                                .truncate()
                                                .text_color(rgb(BLUE)),
                                        )
                                        .into_any_element(),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.nav.list)
                .flex_1()
                .w_full(),
            );
        }
        if !compact || self.nav.multi {
            head = head.child(
                caption(if self.nav.multi { "选" } else { "" }).w(px(if self.nav.multi {
                    21.
                } else {
                    25.
                })),
            );
        }
        head = head
            .child(caption("时间").w(px(if compact {
                93.
            } else if width >= 740. {
                139.
            } else {
                106.
            })))
            .child(
                caption(
                    if width >= 620. && timeline && self.shown.can_write_work() {
                        "工作项 · 拖到时间轴排期"
                    } else {
                        "工作项"
                    },
                )
                .truncate()
                .flex_1(),
            );
        if !compact {
            head =
                head.child(caption("项目 / 依赖").w(px(if width >= 740. { 158. } else { 106. })));
        }
        if width > 430. {
            head = head.child(caption("时长").w(px(60.)).text_right());
        }
        let h = ((height - 220.) / total.max(8) as f32).clamp(50., 80.);
        pane.child(head).child(
            uniform_list(
                "agenda",
                total,
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|n| {
                            app.shown
                                .view
                                .rows
                                .get(*indices.get(n)?)
                                .map(|r| app.agenda_row(r, n, timeline, width, h, cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.nav.list)
            .flex_1()
            .w_full(),
        )
    }
}
