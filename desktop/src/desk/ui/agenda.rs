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
pub(super) fn state(r: &Row) -> Div {
    if !r.item.status.is_active() {
        row()
            .size(px(18.))
            .justify_center()
            .rounded_full()
            .bg(rgb(colors().muted))
            .child(icon(Icon::Check, colors().bg))
    } else if !r.ready {
        icon(Icon::Lock, colors().amber)
    } else {
        div()
            .size(px(18.))
            .rounded_full()
            .border_1()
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

// The day list and the timeline partition the same selection. The week
// projection excludes inbox work, so it remains reachable in the list.
fn on_axis(r: &Row, desk: &Desk) -> bool {
    !r.item.inbox && scheduled(r, desk)
}

impl Navigation {
    pub(in crate::desk) fn scroll_day_target(&self, desk: &Desk, indices: &[usize], n: usize) {
        let Some(r) = indices.get(n).and_then(|&i| desk.view.rows.get(i)) else {
            return;
        };
        if on_axis(r, desk) {
            if let Some(block) = r.item.block {
                self.reveal_day_block(desk, block);
            }
        } else {
            let position = indices[..n]
                .iter()
                .filter(|&&i| !on_axis(&desk.view.rows[i], desk))
                .count();
            self.list.scroll_to_item(position, ScrollStrategy::Nearest);
        }
    }

    pub(in crate::desk) fn item_group(&self, r: &Row) -> u8 {
        if !r.item.status.is_active() {
            3
        } else if r.item.inbox {
            0
        } else if r.unscheduled {
            1
        } else {
            2
        }
    }

    pub(in crate::desk) fn item_section(&self, r: &Row) -> (Id, &'static str) {
        let group = ["收件箱", "待安排", "已有时间", "已完成"][self.item_group(r) as usize];
        (r.item.home, group)
    }
}

fn slot_label(r: &Row, desk: &Desk) -> (String, u32) {
    let short_date = |d: chrono::NaiveDate| {
        d.format(if d.year() == desk.view.date.year() {
            "%-m 月 %-d 日"
        } else {
            "%F"
        })
        .to_string()
    };
    if !r.item.status.is_active() {
        return (
            r.item
                .block
                .map(|b| short_date(b.start.with_timezone(&desk.zone).date_naive()))
                .unwrap_or_default(),
            colors().muted,
        );
    }
    if r.yesterday {
        return ("昨日未完成".into(), colors().amber);
    }
    if let Some(due) = r.item.due {
        if r.overdue {
            return (
                format!("已逾期 {} 天", (desk.view.date - due).num_days()),
                colors().red,
            );
        }
        if r.item.block.is_none() || (desk.view.date == due && !scheduled(r, desk)) {
            return (
                if due == desk.view.date {
                    "当日截止".into()
                } else {
                    format!("{}截止", short_date(due))
                },
                colors().amber,
            );
        }
    }
    let Some(b) = r.item.block else {
        return ("安排时间".into(), colors().blue);
    };
    if r.unscheduled {
        return ("重新安排".into(), colors().amber);
    }
    let local = b.start.with_timezone(&desk.zone);
    if scheduled(r, desk) && local.date_naive() == desk.view.date {
        (time_label(desk, b), colors().muted)
    } else {
        (
            format!("{}  {}", short_date(local.date_naive()), local.format("%R")),
            colors().muted,
        )
    }
}

impl Workbench {
    pub(super) fn calendar_check(&self, r: &Row, cx: &mut Context<Self>) -> AnyElement {
        let check = row()
            .size(px(28.))
            .justify_center()
            .flex_none()
            .rounded_full()
            .child(state(r));
        if self.row_controls() && self.enabled_for(Task::Done, Some(r)) {
            self.row_shortcut(check, &RowTarget::new(self, r.item.id), Task::Done, cx)
                .into_any_element()
        } else {
            check.into_any_element()
        }
    }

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
                FormKind::Slots,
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
        let compact = width < 510.;

        let mut line = row()
            .id(format!("work-{id}"))
            .h(px(h))
            .w_full()
            .pl(px(if self.panels.sidebar && width >= 760. {
                20.
            } else {
                46.
            }))
            .pr(px(46.))
            .gap_0()
            .cursor_pointer()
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
                if app.nav.multi {
                    if active {
                        app.mark(id, cx);
                    }
                    return;
                }
                app.remember();
                app.select(id, cx);
                if e.click_count() > 1 && app.enabled(Task::Rename) {
                    app.perform(Task::Rename, w, cx)
                } else {
                    app.perform(Task::Details, w, cx)
                }
            }));
        if timeline {
            line = self.draggable(line, r, cx);
        }
        let mut inside = row()
            .h(px(h - 2.))
            .flex_1()
            .min_w_0()
            .px_2()
            .gap_2()
            .rounded_md()
            .hover(|s| s.bg(rgb(colors().hover)));
        if focused || checked.is_some() {
            inside = inside.bg(rgb(colors().select));
        }
        if self.nav.multi {
            let tick = row()
                .justify_center()
                .flex_none()
                .size(px(21.))
                .border_1()
                .border_color(rgb(if checked.is_some() {
                    colors().blue
                } else {
                    colors().border
                }))
                .bg(rgb(if checked.is_some() {
                    colors().blue
                } else {
                    colors().bg
                }))
                .rounded_sm()
                .text_color(rgb(colors().bg))
                .child(checked.map_or_else(String::new, |i| (i + 1).to_string()));
            inside = if active {
                inside.child(tick)
            } else {
                inside.child(state(r))
            };
        } else {
            let check = row()
                .justify_center()
                .size(px(32.))
                .flex_none()
                .rounded_full()
                .child(state(r));
            inside = if controls && self.enabled_for(Task::Done, Some(r)) {
                inside.child(self.row_shortcut(check, &target, Task::Done, cx))
            } else if let Some(&first) = r.blocked_by.first()
                && active
                && controls
            {
                inside.child(
                    check
                        .id(ElementId::named_usize("locked", n))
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
                )
            } else {
                inside.child(check)
            };
        }
        let mut label = div()
            .min_w_0()
            .flex_1()
            .truncate()
            .text_size(px(15.))
            .child(r.item.title.clone());
        if !active {
            label = label.line_through().text_color(rgb(colors().muted))
        } else if focused {
            label = label.text_color(rgb(colors().blue))
        }
        inside = inside.child(label);
        if !compact && active && !r.ready && waiting(r) > 0 {
            inside = inside.child(
                caption(format!("等 {} 项前置", waiting(r))).text_color(rgb(colors().amber)),
            );
        } else if !compact && self.nav.mode == Mode::Day && r.item.home != self.shown.scope {
            inside = inside.child(
                caption(scope_name(&self.shown, r.item.home))
                    .max_w(px(104.))
                    .truncate(),
            );
        }
        let (mut label, ink) = slot_label(r, &self.shown);
        let can_schedule = controls && self.enabled_for(Task::Schedule, Some(r));
        if !can_schedule && label == "安排时间" {
            label = "待安排".into();
        }
        if !label.is_empty() {
            let clock = row()
                .justify_end()
                .px_1()
                .h(px(32.))
                .rounded_md()
                .text_size(px(if compact { 13. } else { 14. }))
                .text_color(rgb(if !controls && ink == colors().blue {
                    colors().muted
                } else {
                    ink
                }))
                .child(label);
            inside = if can_schedule {
                inside.child(self.row_shortcut(clock, &target, Task::Schedule, cx))
            } else {
                inside.child(clock)
            };
        }
        self.row_menu(line.child(inside), target, cx)
    }

    fn selection_summary(&self, indices: &[usize], width: f32, cx: &mut Context<Self>) -> Div {
        let rows = &self.shown.view.rows;
        let mut summary = row().flex_none().h(px(46.)).gap_2().px_4();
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
        summary
    }

    pub(super) fn work_filter(&self, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::{
            Sizable as _,
            button::{Button, ButtonVariants as _},
            menu::{DropdownMenu as _, PopupMenuItem},
        };
        const OPTIONS: [(Filter, &str); 5] = [
            (Filter::All, "全部"),
            (Filter::Review, "待处理"),
            (Filter::Ready, "可执行"),
            (Filter::Waiting, "等待"),
            (Filter::Completed, "已完成"),
        ];
        let filter = self.nav.filter;
        let selected = OPTIONS.iter().find(|(v, _)| *v == filter).unwrap().1;
        let view = cx.weak_entity();
        div().flex_none().child(
            Button::new("work-filter")
                .label(selected)
                .dropdown_caret(true)
                .small()
                .ghost()
                .tab_stop(false)
                .tooltip("筛选工作项")
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, label) in OPTIONS {
                        let view = view.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(value == filter).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |app, cx| {
                                        if app.form.is_some()
                                            || app.sending
                                            || app.nav.multi
                                            || app.nav.mode != Mode::Items
                                            || app.nav.filter == value
                                        {
                                            return;
                                        }
                                        app.remember();
                                        app.nav.filter = value;
                                        app.nav.reset_focus(&mut app.shown);
                                        cx.notify();
                                    });
                                },
                            ));
                    }
                    menu
                }),
        )
    }

    // Keep the undo target off the draggable list. The header has a fixed
    // height whether it holds the gesture hint or an acknowledgement.
    pub(super) fn day_inline_notice(&self) -> bool {
        self.page == Page::Board
            && self.nav.mode == Mode::Day
            && !self.nav.multi
            && !self.nav.weekly_load
            && self.notice.is_some()
            && self
                .shown
                .view
                .rows
                .iter()
                .any(|r| !on_axis(r, &self.shown) && navigation::on_day(r, &self.shown))
    }

    fn day_agenda(
        &self,
        mut indices: Vec<usize>,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = &self.shown.view.rows;
        indices.retain(|&i| !on_axis(&rows[i], &self.shown));
        let pending = indices.len();
        let mut pane = column().flex_1().overflow_hidden();
        let mut head = row().px_4().h(px(34.)).flex_none().gap_1();
        let day = self.shown.view.date;
        let projects: Vec<_> = calendar::active_projects(&self.shown)
            .into_iter()
            .filter(|s| s.project.is_some_and(|p| p.on(day)))
            .collect();
        if width >= 325.
            && let Some(project) = projects.first()
        {
            let details = if projects.len() == 1 {
                navigation::CalendarDetails::Project(project.id)
            } else {
                navigation::CalendarDetails::Date
            };
            let mut link = control("calendar-projects")
                .child(caption(format!("当日项目 · {}", projects.len())))
                .on_click(
                    cx.listener(move |app, _, w, cx| app.show_calendar_details(details, w, cx)),
                );
            if width >= 480. {
                let label = projects
                    .iter()
                    .take(3)
                    .map(|p| {
                        if p.project.is_some_and(|p| p.due == Some(day)) {
                            format!("{}（截止）", p.name)
                        } else {
                            p.name.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                link = link.child(
                    caption(label)
                        .max_w(px((width - 355.).min(355.)))
                        .truncate()
                        .text_color(rgb(colors().text)),
                );
            }
            head = head.child(link.child(icon(Icon::Right, colors().muted)));
        }
        head = head.child(div().flex_1());
        if !self.nav.weekly_load {
            head = head.child(self.hour_stepper(cx));
        }
        let (switch, symbol) = if self.nav.weekly_load {
            ("时间轴", Icon::Clock)
        } else {
            ("本周负荷", Icon::Load)
        };
        head = head.child(
            control("week-load")
                .text_size(px(13.))
                .child(icon(symbol, colors().muted))
                .child(switch)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.nav.weekly_load = !app.nav.weekly_load;
                    cx.notify()
                })),
        );
        pane = pane.child(head);
        if self.nav.weekly_load {
            return pane.child(self.weekly_load_chart(height - 34., cx));
        }
        let padding = if width >= 620. { 30. } else { 12. };
        pane = pane.child(
            column()
                .px(px(padding))
                .flex_1()
                .overflow_hidden()
                .child(self.day_schedule(width - 2. * padding, cx)),
        );
        if pending == 0 {
            return pane;
        }
        let max_rows = (((height - 190.) / 46.).floor().clamp(1., 4.)) as usize;
        let visible = pending.min(max_rows);
        let mut title_bar = row()
            .h(px(46.))
            .px_5()
            .flex_none()
            .border_t_1()
            .border_color(rgb(colors().rule))
            .child(title("待处理").text_size(px(15.)).flex_none())
            .child(caption(format!("{pending} 项")).flex_none())
            .child(div().flex_1());
        if self.page == Page::Board
            && let Some(note) = self.notice_bar((width - 154.).max(92.), cx)
        {
            title_bar = title_bar.child(note);
        } else if self.row_controls() && self.shown.can_write_work() && width >= 398. {
            title_bar = title_bar.child(caption("拖到时间轴安排"));
        }
        pane.child(title_bar).child(
            uniform_list(
                "day-unscheduled",
                pending,
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|n| {
                            let row = app.shown.view.rows.get(*indices.get(n)?)?;
                            Some(app.agenda_row(row, n, true, width, 46., cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.nav.list)
            .flex_none()
            .h(px(visible as f32 * 46.))
            .w_full(),
        )
    }

    pub(super) fn agenda(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        if self.first_work() {
            return column().flex_1().child(self.start_here(width, cx));
        }
        let indices = self.nav.indices(&self.shown);
        if self.nav.mode == Mode::Day && !self.nav.multi {
            return self.day_agenda(indices, width, height, cx);
        }
        let mut pane = column().flex_1();
        if self.nav.multi {
            pane = pane.child(self.selection_summary(&indices, width, cx));
        } else if !self.nav.query.is_empty() && !self.nav.finding {
            pane = pane.child(
                row().flex_none().px_4().child(
                    control("clear-filter")
                        .child(caption(self.nav.query.clone()).max_w(px(140.)).truncate())
                        .child(icon(Icon::Close, colors().muted))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if !app.sending && app.form.is_none() {
                                app.nav.query.clear();
                                app.nav.reset_focus(&mut app.shown);
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        if indices.is_empty() {
            let mut empty = column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(title(if self.shown.view.rows.is_empty() {
                    "还没有工作"
                } else {
                    "没有匹配的工作"
                }));
            if self.nav.mode == Mode::Items
                && (!self.nav.query.is_empty() || self.nav.filter != Filter::All)
            {
                empty = empty.child(
                    control("reset-filter")
                        .text_color(rgb(colors().blue))
                        .child("查看全部工作")
                        .on_click(cx.listener(|app, _, _, cx| {
                            if !app.sending && app.form.is_none() {
                                app.nav.filter = Filter::All;
                                app.nav.query.clear();
                                app.nav.reset_focus(&mut app.shown);
                                cx.notify();
                            }
                        })),
                );
            } else if self.enabled(Task::Add) {
                empty = empty.child(caption("点击「新建工作」记下第一件事。"));
            }
            return pane.child(empty);
        }
        let mut entries = Vec::with_capacity(indices.len());
        let mut previous = None;
        for (n, i) in indices.into_iter().enumerate() {
            if !self.nav.multi {
                let section = self.nav.item_section(&self.shown.view.rows[i]);
                if previous != Some(section) {
                    entries.push((i, None));
                    previous = Some(section);
                }
            }
            entries.push((i, Some(n)));
        }
        pane.child(
            uniform_list(
                "work-list",
                entries.len(),
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let &(i, n) = entries.get(index)?;
                            let r = app.shown.view.rows.get(i)?;
                            if let Some(n) = n {
                                return Some(app.agenda_row(r, n, false, width, 50., cx));
                            }
                            let (home, group) = app.nav.item_section(r);
                            let heading = if home == app.shown.scope {
                                group.to_owned()
                            } else {
                                format!("{} · {group}", scope_name(&app.shown, home))
                            };
                            let mut line = row()
                                .px(px(if width < 510. { 20. } else { 36. }))
                                .w_full()
                                .h(px(50.))
                                .pt_3()
                                .child(title(heading).text_size(px(16.)));
                            if width >= 600. {
                                let dates = app.shown.project_dates(home);
                                if !dates.is_empty() {
                                    line = line.child(caption(dates).truncate())
                                }
                            }
                            Some(line.into_any_element())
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
