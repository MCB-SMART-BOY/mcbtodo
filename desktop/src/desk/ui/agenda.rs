//! One row per work item, including work brought forward from a previous day.
mod actions;
use super::*;
use actions::RowTarget;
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
        icon(Icon::Check, colors().mint)
    } else if !r.ready {
        icon(Icon::Lock, colors().amber)
    } else {
        div()
            .size(px(16.))
            .rounded_full()
            .border_2()
            .border_color(rgb(colors().muted))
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
        return (time_label(desk, b), colors().muted);
    }
    if r.yesterday {
        return ("昨日未完成".into(), colors().amber);
    }
    if r.overdue {
        return (
            format!(
                "逾期 {} 天",
                (desk.view.date - r.item.due.unwrap()).num_days()
            ),
            colors().red,
        );
    }
    if r.item.due == Some(desk.view.date) {
        return ("当日截止".into(), colors().amber);
    }
    if let Some(b) = r.item.block {
        let start = b.start.with_timezone(&desk.zone);
        if start.date_naive() < desk.view.date && r.item.status.is_active() {
            return ("待重新安排".into(), colors().amber);
        }
        return (start.format("%m/%d %R").to_string(), colors().muted);
    }
    ("待安排".into(), colors().sky)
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
        let target = RowTarget::new(self, id);
        let controls = self.row_controls();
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
            .id(format!("work-{id}"))
            .h(px(h))
            .w_full()
            .pl(px(if compact { 10. } else { 22. }))
            .pr(px(if controls {
                6.
            } else if compact {
                10.
            } else {
                22.
            }))
            .gap_1()
            .border_l(px(3.))
            .border_color(rgb(if focused {
                colors().blue
            } else if checked.is_some() {
                colors().violet
            } else {
                colors().bg
            }))
            .cursor_pointer()
            .bg(rgb(if focused || checked.is_some() {
                colors().select
            } else {
                colors().bg
            }))
            .hover(move |s| {
                s.bg(rgb(if focused {
                    colors().select
                } else {
                    colors().card
                }))
            })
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
                } else if w.viewport_size().width < px(layout::SPLIT) {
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
                name = name.text_color(rgb(colors().muted)).line_through();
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
                .border_color(rgb(colors().rule));
            let check = row()
                .justify_center()
                .size(px(24.))
                .flex_none()
                .rounded_full()
                .child(state(r));
            item = if controls && self.enabled_for(Task::Done, Some(r)) {
                item.child(self.row_shortcut(check, &target, Task::Done, cx))
            } else {
                item.child(check)
            };
            let slot = mono(label)
                .w(px(if compact {
                    97.
                } else {
                    (width * 0.22).min(245.)
                }))
                .flex_none()
                .text_size(px(if compact { 12. } else { 14. }))
                .rounded_md()
                .text_color(rgb(if r.unscheduled {
                    colors().amber
                } else {
                    colors().muted
                }));
            item = item.child(name);
            item = if controls && self.enabled_for(Task::Schedule, Some(r)) {
                item.child(self.row_shortcut(slot, &target, Task::Schedule, cx))
            } else {
                item.child(slot)
            };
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
                        .child(caption(desc).text_color(rgb(ink))),
                );
            }
            if compact && controls {
                return self.row_menu(line.child(item), target, cx);
            }
            let line = line.child(
                item.child(
                    control(ElementId::named_usize("graph", n))
                        .child(icon(
                            Icon::Graph,
                            if focused {
                                colors().blue
                            } else {
                                colors().muted
                            },
                        ))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            cx.stop_propagation();
                            if app.form.is_none() && !app.sending {
                                app.remember();
                                app.select(id, cx);
                                app.set_mode(Mode::Graph, w, cx);
                            }
                        })),
                ),
            );
            return self.row_menu(line, target, cx);
        }
        let mut inside = row()
            .h_full()
            .gap_3()
            .flex_1()
            .min_w_0()
            .border_b_1()
            .border_color(rgb(if focused {
                colors().select
            } else {
                colors().rule
            }));
        if self.nav.multi {
            inside = inside.child(
                row()
                    .justify_center()
                    .flex_none()
                    .size(px(21.))
                    .border_1()
                    .border_color(rgb(if checked.is_some() {
                        colors().violet
                    } else {
                        colors().border
                    }))
                    .bg(rgb(if checked.is_some() {
                        colors().violet
                    } else {
                        colors().bg
                    }))
                    .rounded_sm()
                    .text_color(rgb(colors().bg))
                    .child(checked.map_or_else(String::new, |i| (i + 1).to_string())),
            );
        } else if !compact {
            inside =
                inside.child(row().w(px(25.)).flex_none().child(
                    if timeline && self.can_place(r) {
                        let dot = || {
                            div().size(px(3.)).rounded_full().bg(rgb(if focused {
                                colors().sky
                            } else {
                                colors().muted
                            }))
                        };
                        row()
                            .gap_1()
                            .justify_center()
                            .size(px(21.))
                            .cursor_grab()
                            .children((0..2).map(|_| {
                                column().gap(px(3.)).child(dot()).child(dot()).child(dot())
                            }))
                    } else if focused {
                        icon(Icon::Right, colors().blue)
                    } else {
                        mono((n + 1).to_string())
                            .text_size(px(12.))
                            .text_color(rgb(colors().muted))
                    },
                ));
        }
        let color = if !active {
            colors().muted
        } else if focused && tint == colors().muted {
            colors().blue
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
        if controls && self.enabled_for(Task::Schedule, Some(r)) {
            inside =
                inside.child(self.row_shortcut(clock.rounded_md(), &target, Task::Schedule, cx));
        } else {
            inside = inside.child(clock);
        }
        if controls && self.enabled_for(Task::Done, Some(r)) {
            let check = row()
                .justify_center()
                .size(px(24.))
                .flex_none()
                .rounded_full()
                .child(state(r));
            inside = inside.child(self.row_shortcut(check, &target, Task::Done, cx));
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
            .text_color(rgb(colors().text))
            .child(r.item.title.clone());
        if !active {
            name = name.line_through().text_color(rgb(colors().muted));
        }
        if focused {
            name = name.font_weight(FontWeight::BOLD);
        }
        inside = inside.child(name);
        if !compact {
            let mut origin = row()
                .w(px(if width >= 740. { 158. } else { 106. }))
                .min_w_0()
                .text_color(rgb(colors().muted));
            if active && !r.ready {
                origin = origin.child(
                    caption(format!("等 {} 项前置", waiting(r))).text_color(rgb(colors().amber)),
                );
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
                        .cursor_pointer()
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("查看未完成的前置工作")
                                .build(w, cx)
                        })
                        .hover(|s| s.bg(rgb(colors().hover)))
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
        self.row_menu(line.child(inside), target, cx)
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
            .border_color(rgb(colors().rule));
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
                summary = summary
                    .child(mono(format!("扩选 {}", self.nav.repeat)).text_color(rgb(colors().sky)));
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
                        .bg(rgb(colors().blue))
                        .text_color(rgb(colors().bg))
                        .child("整体改期")
                        .on_click(cx.listener(|app, _, w, cx| app.shift_selection(w, cx))),
                );
            }
            if self.page == Page::Board && n > 0 {
                summary = summary.child(
                    control("slots")
                        .bg(rgb(colors().select))
                        .text_color(rgb(colors().sky))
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
                    b = b.bg(rgb(colors().select)).text_color(rgb(colors().blue));
                }
                summary = summary.child(b);
            }
            if !self.nav.query.is_empty() && !self.nav.finding {
                summary = summary.child(
                    control("clear-filter")
                        .child(caption(self.nav.query.clone()).max_w(px(120.)).truncate())
                        .child(icon(Icon::Close, colors().muted))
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
                summary = summary.child(chip(format!("昨日未完 {carried}"), rgb(colors().amber)));
            }
            if late > 0 {
                summary = summary.child(chip(format!("逾期 {late}"), rgb(colors().red)));
            }
            if unplaced > 0 {
                summary = summary.child(chip(format!("待安排 {unplaced}"), rgb(colors().sky)));
            }
            if width >= 555. || (late + carried + unplaced) == 0 {
                let load: i64 = indices
                    .iter()
                    .filter_map(|&i| rows[i].item.block)
                    .map(|b| calendar::day_minutes(b, self.shown.view.date, self.shown.zone))
                    .sum();
                if load > 0 {
                    summary =
                        summary.child(chip(format!("已排 {}", minutes(load)), rgb(colors().blue)));
                }
                if width >= 600. && total > 0 {
                    summary = summary.child(chip(
                        format!("可执行 {}", count(|r| r.ready)),
                        rgb(colors().mint),
                    ));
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
                .child(icon(Icon::Calendar, colors().blue))
                .child(title(if empty {
                    "这里还没有工作"
                } else if self.nav.mode == Mode::Day {
                    "这一天还没有安排"
                } else {
                    "没有匹配的工作"
                }));
            if self.enabled(Task::Add) {
                space = space
                    .child(caption(if self.nav.mode == Mode::Items {
                        "换个筛选条件，或直接新建工作。"
                    } else {
                        "新建工作后，拖到时间轴就能安排时间。"
                    }))
                    .child(
                        control("first")
                            .bg(rgb(colors().blue))
                            .text_color(rgb(colors().bg))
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
            .pl(px(if compact { 13. } else { 25. }))
            .pr(px(if self.row_controls() {
                38.
            } else if compact {
                13.
            } else {
                25.
            }))
            .gap_3()
            .h(px(37.))
            .bg(rgb(colors().panel))
            .border_b_1()
            .border_color(rgb(colors().border));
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
            if !compact || !self.row_controls() {
                head = head.child(caption("依赖图").w(px(42.)).text_right());
            }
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
                                        .bg(rgb(colors().card))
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
                                                .text_color(rgb(colors().blue)),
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
