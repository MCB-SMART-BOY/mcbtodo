use super::*;
use chrono::{Days, Utc};
use gpui_kit::relative;

pub(super) fn control(id: impl Into<ElementId>) -> Stateful<Div> {
    row()
        .id(id)
        .h(px(32.))
        .flex_none()
        .justify_center()
        .px_2()
        .gap_1p5()
        .rounded_md()
        .text_color(rgb(0xc1cbea))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
}
pub(super) fn outline(id: impl Into<ElementId>) -> Stateful<Div> {
    control(id).border_1().border_color(rgb(0x424963))
}
pub(super) fn minutes(m: i64) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}m"),
    }
}
fn day_arrow(id: &'static str, n: i32, month: bool, cx: &mut Context<Workbench>) -> Stateful<Div> {
    control(id)
        .w(px(26.))
        .px_0()
        .child(icon(if n < 0 { Icon::Left } else { Icon::Right }, 0xc1cbea))
        .on_click(cx.listener(move |app, _, w, cx| app.shift_day(n, month, w, cx)))
}

#[derive(Clone)]
struct Resize;
impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

impl Workbench {
    fn divider(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .absolute()
            .left(px(-3.))
            .h_full()
            .w(px(6.))
            .id("resize")
            .cursor_col_resize()
            .hover(|s| s.bg(rgb(BLUE)))
            .on_drag(Resize, |_, _, _, cx| cx.new(|_| Resize))
            .on_drag_move(
                cx.listener(|app, e: &gpui_kit::DragMoveEvent<Resize>, w, cx| {
                    app.nav.detail_width =
                        Some((w.viewport_size().width - e.event.position.x).to_f64() as f32);
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|app, e: &gpui_kit::ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    app.nav.detail_width = None;
                    cx.notify()
                }
            }))
    }
    pub(super) fn header(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let full = width >= 1040.;
        let accent = if self.page == Page::Scopes {
            0x65dec3
        } else {
            BLUE
        };
        let mut line = row()
            .h(px(60.))
            .flex_none()
            .px_3()
            .gap_1()
            .bg(rgb(if self.page == Page::Scopes {
                0x141b1d
            } else {
                PANEL
            }))
            .border_b_1()
            .border_color(rgb(BORDER));
        if self.nav.finding && width < 1260. {
            return line
                .child(icon(Icon::Find, MUTED))
                .child(
                    div().flex_1().child(
                        Input::new(&self.search)
                            .aria_label("搜索工作项")
                            .w_full()
                            .bg(rgb(BG)),
                    ),
                )
                .child(control("exit-search").child("取消").on_click(cx.listener(
                    |app, _, w, cx| {
                        app.nav.finding = false;
                        app.nav.query.clear();
                        app.nav.reset_focus(&mut app.shown);
                        w.focus(&app.focus, cx);
                        cx.notify();
                    },
                )));
        }
        if width >= 863. {
            let mut logo = row().px_3().child(icon(
                if self.page == Page::Scopes {
                    Icon::Scope
                } else {
                    Icon::Mark
                },
                accent,
            ));
            if width >= 1180. {
                logo = logo
                    .child(
                        mono("mcbtodo")
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(20.)),
                    )
                    .pr_2();
            }
            line = line
                .child(logo)
                .child(div().h(px(23.)).w(px(1.)).bg(rgb(BORDER)).mr_1());
        }
        if width >= 480. {
            line = line
                .child(self.tool(Task::Back, cx).px_1())
                .child(self.tool(Task::Forward, cx).px_1())
                .child(div().w(px(6.)));
        }
        for (kind, label, page, mode) in [
            (Icon::Calendar, "日程", Page::Board, Some(Mode::Day)),
            (Icon::List, "工作项", Page::Board, Some(Mode::Items)),
            (Icon::Graph, "关系图", Page::Board, Some(Mode::Graph)),
            (Icon::Scope, "集合", Page::Scopes, None),
            (Icon::Chat, "会话", Page::Chat, None),
            (Icon::Plan, "计划", Page::Plan, None),
        ] {
            let active = page == self.page
                && mode.is_none_or(|m| {
                    m == self.nav.mode
                        || m == Mode::Day && matches!(self.nav.mode, Mode::Month | Mode::Week)
                });
            let color = if active { accent } else { MUTED };
            let mut tab = row()
                .id(label)
                .px_2()
                .h_full()
                .flex_none()
                .gap_2()
                .text_color(rgb(color))
                .border_b_2()
                .border_color(rgb(if active { accent } else { PANEL }))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(CARD)).text_color(rgb(TEXT)))
                .on_click(cx.listener(move |app, _, w, cx| {
                    if let Some(m) = mode {
                        app.set_mode(m, w, cx)
                    } else {
                        if page == Page::Scopes {
                            app.room.home();
                        }
                        app.navigate(page, w, cx)
                    }
                }));
            if full {
                tab = tab.px_3().child(icon(kind, color));
            }
            if width < 530. {
                tab = tab.px_1().text_size(px(13.));
            }
            if width >= 375. {
                tab = tab.child(label);
            } else {
                tab = tab.child(icon(kind, color)).tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx)
                });
            }
            if page == Page::Plan
                && self
                    .shown
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Draft)
            {
                if width > 840. {
                    tab = tab.child(chip("待审", rgb(AMBER)));
                } else {
                    tab = tab.text_color(rgb(AMBER));
                }
            }
            line = line.child(tab);
        }
        line = line.child(div().flex_1());
        if self.nav.finding {
            line = line.child(
                div().w(px(if width >= 900. { 230. } else { 136. })).child(
                    Input::new(&self.search)
                        .aria_label("搜索工作项")
                        .w_full()
                        .bg(rgb(BG)),
                ),
            );
        } else if width >= 430. {
            let mut search = control("search")
                .child(icon(Icon::Find, MUTED))
                .on_click(cx.listener(|app, _, w, cx| app.find(w, cx)));
            if width >= 1270. {
                search = search
                    .w(px((width * 0.17).min(300.)))
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(caption("搜索事项"))
                    .child(div().flex_1())
                    .child(key("Ctrl K"))
                    .mr_3();
            }
            line = line.child(search);
        }

        line = line.child(
            control("command-menu")
                .child(icon(Icon::Command, SKY))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("命令面板    Ctrl Shift P")
                        .build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.open_panel(Panel::Actions, w, cx))),
        );
        if width >= 700. {
            line = line
                .child(self.tool(Task::Log, cx))
                .child(div().mx_1().w(px(1.)).h(px(20.)).bg(rgb(BORDER)))
                .child(self.tool(Task::Undo, cx))
                .child(self.tool(Task::Redo, cx));
        }
        if self.page == Page::Board && width >= 527. {
            line = line.child(
                control("details")
                    .child(icon(
                        Icon::Pane,
                        if self.nav.hide_details { MUTED } else { BLUE },
                    ))
                    .on_click(cx.listener(|app, _, w, cx| app.details(w, cx))),
            );
        }
        line
    }

    fn rail(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let date = self.shown.view.date;
        let today = Utc::now().with_timezone(&self.shown.zone).date_naive();
        let first = date.with_day(1).unwrap();
        let start = first - Days::new(first.weekday().num_days_from_monday().into());
        let week = date - Days::new(date.weekday().num_days_from_monday().into());
        let weeks = if (start + Days::new(35)).month() == date.month() {
            6
        } else {
            5
        };
        let days = (0..weeks * 7)
            .map(|n| start + Days::new(n))
            .collect::<Vec<_>>();
        let mut marks = [false; 42];
        let mut load = [0i64; 7];
        for r in &self.shown.view.rows {
            if let Some(d) = r.item.due
                && let Some(mark) = marks.get_mut((d - start).num_days() as usize)
            {
                *mark = true;
            }
            if let Some(b) = r.item.block {
                let a = b.start.with_timezone(&self.shown.zone).date_naive();
                let z = (b.end - chrono::Duration::nanoseconds(1))
                    .with_timezone(&self.shown.zone)
                    .date_naive();
                if z >= start && a <= *days.last().unwrap() {
                    let lo = (a - start).num_days().max(0) as usize;
                    let hi = (z - start).num_days().min(41) as usize;
                    marks[lo..=hi].fill(true);
                }
                for (i, m) in load.iter_mut().enumerate() {
                    let d = week + Days::new(i as u64);
                    if a <= d && d <= z {
                        *m += calendar::day_minutes(b, d, self.shown.zone);
                    }
                }
            }
        }
        let mut month = column().flex_none().child(
            row()
                .gap_1()
                .h(px(44.))
                .child(
                    title(format!("{} 年 {} 月", date.year(), date.month()))
                        .text_size(px(16.))
                        .flex_1(),
                )
                .child(day_arrow("back-month", -1, true, cx))
                .child(
                    outline("today")
                        .h(px(28.))
                        .child("今天")
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.submit("/day today".into(), Source::Button, w, cx)
                        })),
                )
                .child(day_arrow("next-month", 1, true, cx)),
        );
        let mut labels = row().h(px(32.)).gap_0();
        for name in WEEK {
            labels = labels.child(row().flex_1().justify_center().child(caption(name)));
        }
        month = month.child(labels);
        let cell = ((height - 430.) / weeks as f32).clamp(33., 51.);
        for (i, dates) in days.chunks(7).enumerate() {
            let mut week_row = row().gap_0().h(px(cell));
            for (j, &d) in dates.iter().enumerate() {
                let selected = d == date;
                let ink = if selected {
                    BG
                } else if d == today {
                    BLUE
                } else if d.month() != date.month() {
                    0x596585
                } else if marks[7 * i + j] {
                    TEXT
                } else {
                    0xbdc8e6
                };
                let mut badge = column()
                    .id(ElementId::named_usize("date", i * 7 + j))
                    .cursor_pointer()
                    .size(px(31.))
                    .rounded_lg()
                    .justify_center()
                    .items_center()
                    .text_color(rgb(ink))
                    .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                    .child(mono(d.day().to_string()).text_size(px(15.)))
                    .on_click(cx.listener(move |app, _, w, cx| app.go_day(d, w, cx)));
                if marks[i * 7 + j] {
                    badge = badge.font_weight(FontWeight::SEMIBOLD).child(
                        div()
                            .size(px(3.))
                            .rounded_full()
                            .bg(rgb(if selected { BG } else { BLUE })),
                    );
                }
                if selected {
                    badge = badge.bg(rgb(BLUE)).font_weight(FontWeight::BOLD);
                } else if d == today {
                    badge = badge.border_1().border_color(rgb(BLUE));
                }
                week_row = week_row.child(row().flex_1().justify_center().child(badge));
            }
            month = month.child(week_row);
        }
        let mut pane = column()
            .id("rail")
            .flex_1()
            .overflow_y_scroll()
            .px_5()
            .pt_4()
            .child(month)
            .child(
                row()
                    .mt_4()
                    .pt_4()
                    .pb_2()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(icon(Icon::Load, BLUE))
                    .child(title("本周负荷").text_size(px(15.)).flex_1())
                    .child(mono(minutes(load.iter().sum())).text_color(rgb(MUTED))),
            );
        let peak = *load.iter().max().unwrap();
        if peak == 0 {
            pane = pane.child(caption("本周还没有安排。选择一天，为工作留出时间。"));
        } else {
            for (i, m) in load.into_iter().enumerate() {
                let day = week + Days::new(i as u64);
                let ink = if day == date { BLUE } else { MUTED };
                let mut track = row().flex_1().h(px(6.)).bg(rgb(0x2e354d)).rounded_full();
                if m > 0 {
                    track = track.child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(if day == date { BLUE } else { 0x54658d }))
                            .w(relative(m as f32 / peak as f32)),
                    );
                }
                pane = pane.child(
                    row()
                        .id(ElementId::named_usize("load", i))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(CARD)))
                        .h(px(((height - 440.) / 10.).clamp(28., 40.)))
                        .flex_none()
                        .text_color(rgb(ink))
                        .child(div().w(px(35.)).child(format!("周{}", WEEK[i])))
                        .child(track)
                        .child(mono(minutes(m)).w(px(60.)).text_right())
                        .on_click(cx.listener(move |app, _, w, cx| app.go_day(day, w, cx))),
                );
            }
        }
        column()
            .flex_none()
            .w(px(282.))
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(pane)
            .child(
                row()
                    .id("scope-footer")
                    .flex_none()
                    .h(px(60.))
                    .px_5()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                    .child(icon(Icon::Scope, BLUE))
                    .child(div().truncate().flex_1().child(self.shown.scope_label()))
                    .child(icon(Icon::Right, MUTED))
                    .on_click(cx.listener(|app, _, w, cx| app.navigate(Page::Scopes, w, cx))),
            )
    }

    fn toolbar(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let date = self.shown.view.date;
        let compact = width < 620.;
        let mut bar = row()
            .flex_none()
            .px_4()
            .h(px(if compact { 54. } else { 70. }))
            .gap_1()
            .border_b_1()
            .border_color(rgb(BORDER));
        let label = match self.nav.mode {
            Mode::Items => "工作项".to_string(),
            Mode::Graph => "工作依赖".to_string(),
            Mode::Week => {
                let first = date - Days::new(date.weekday().num_days_from_monday().into());
                let last = first + Days::new(6);
                if width < 530. {
                    format!("{}–{}", first.format("%m/%d"), last.format("%m/%d"))
                } else if first.month() == last.month() {
                    format!(
                        "{} 月 {} 日 – {} 日",
                        first.month(),
                        first.day(),
                        last.day()
                    )
                } else {
                    format!(
                        "{} 月 {} 日 – {} 月 {} 日",
                        first.month(),
                        first.day(),
                        last.month(),
                        last.day()
                    )
                }
            }
            Mode::Month => format!("{} 年 {} 月", date.year(), date.month()),
            _ => format!("{} 月 {} 日", date.month(), date.day()),
        };
        bar = bar.child(title(label).text_size(px(if compact { 16. } else { 19. })));
        if width > 730. && self.nav.mode == Mode::Week {
            bar = bar.child(caption(format!(" {} 年 ", date.year())));
        }
        if !compact && self.nav.mode == Mode::Day {
            bar = bar.child(caption(format!(
                " 周{} ",
                WEEK[date.weekday().num_days_from_monday() as usize]
            )));
        }
        if self.nav.mode == Mode::Graph && !compact {
            bar = bar.child(caption(self.shown.scope_label()).truncate().ml_2());
        }
        if self.nav.mode == Mode::Items {
            bar = bar.child(caption(format!("  {} 项", self.shown.view.rows.len())));
        } else if self.nav.mode != Mode::Graph {
            bar = bar
                .child(day_arrow("prev", -1, false, cx))
                .child(day_arrow("next", 1, false, cx));
            if width > 460. {
                bar = bar.child(
                    control("go-today")
                        .child(caption("今天"))
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.submit("/day today".into(), Source::Button, w, cx)
                        })),
                );
            }
        }
        bar = bar.child(div().flex_1());
        if !matches!(self.nav.mode, Mode::Graph | Mode::Items) {
            let mut switch = row()
                .rounded_lg()
                .p(px(2.))
                .gap_0()
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(PANEL));
            for (mode, label) in [(Mode::Day, "日"), (Mode::Week, "周"), (Mode::Month, "月")] {
                let mut b = control(label)
                    .h(px(28.))
                    .w(px(if compact { 30. } else { 45. }))
                    .text_color(rgb(MUTED))
                    .child(label)
                    .on_click(cx.listener(move |app, _, w, cx| app.set_mode(mode, w, cx)));
                if self.nav.mode == mode {
                    b = b
                        .bg(rgb(SELECT))
                        .text_color(rgb(BLUE))
                        .font_weight(FontWeight::SEMIBOLD);
                }
                switch = switch.child(b);
            }
            bar = bar.child(switch);
        }
        if self.nav.mode == Mode::Graph {
            bar = bar.child(
                outline("switch-items")
                    .child(icon(Icon::List, MUTED))
                    .child("工作项")
                    .on_click(cx.listener(|app, _, w, cx| app.set_mode(Mode::Items, w, cx))),
            );
        } else if self.shown.can_write_work()
            && !(self.nav.mode == Mode::Day && self.shown.view.rows.is_empty())
        {
            if !self.shown.view.rows.is_empty()
                && matches!(self.nav.mode, Mode::Items | Mode::Day)
                && width >= 475.
            {
                let mut multi = outline("multi")
                    .ml_2()
                    .child(icon(Icon::Multi, if self.nav.multi { BLUE } else { TEXT }))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_selection(cx);
                    }));
                if !compact {
                    multi = multi.child(if self.nav.multi { "取消" } else { "多选" });
                }
                bar = bar.child(multi);
            }
            if self.nav.multi {
                return bar.child(
                    control("mark-all")
                        .ml_1()
                        .child(if compact { "全选" } else { "全选  %" })
                        .on_click(cx.listener(|app, _, _, cx| app.mark_all(cx))),
                );
            }
            let mut new = control("create")
                .ml_2()
                .bg(rgb(BLUE))
                .text_color(rgb(BG))
                .child(icon(Icon::Plus, BG))
                .on_click(cx.listener(|app, _, w, cx| app.perform(Task::Add, w, cx)));
            if !compact {
                new = new
                    .child("新建事项")
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_3();
            }
            bar = bar.child(new);
        }
        bar
    }
    pub(super) fn workspace(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let rail = width >= 1120. && self.nav.mode == Mode::Day;
        let inspector = self.form.is_some()
            || (!self.shown.view.rows.is_empty()
                || self.nav.mode != Mode::Day
                || matches!(
                    self.nav.calendar_details,
                    navigation::CalendarDetails::Project(_)
                ))
                && if width < 780. {
                    self.nav.compact_details
                } else {
                    !self.nav.hide_details
                };
        let right = if width < 780. {
            width
        } else {
            let remaining = width - if rail { 282. } else { 0. };
            self.nav
                .detail_width
                .unwrap_or_else(|| (width * 0.225).clamp(282., 350.))
                .clamp(282., (remaining - 470.).clamp(282., 540.))
        };
        let center = width - if rail { 282. } else { 0. } - if inspector { right } else { 0. };
        let mut body = row()
            .gap_0()
            .items_stretch()
            .min_h_0()
            .flex_1()
            .overflow_hidden();
        if rail {
            body = body.child(self.rail(height, cx));
        }
        if center > 0. {
            let panel = column()
                .flex_1()
                .overflow_hidden()
                .child(self.toolbar(center, cx));
            let content = match self.nav.mode {
                Mode::Day | Mode::Items => self.agenda(center, height, cx),
                Mode::Graph => self.graph(center, cx),
                Mode::Week | Mode::Month => self.calendar_grid(
                    self.nav.mode == Mode::Month,
                    center,
                    (height - 138.).max(150.),
                    cx,
                ),
            };
            body = body.child(panel.child(content));
        }
        if inspector {
            let mut panel = row()
                .relative()
                .flex_none()
                .items_stretch()
                .w(px(right))
                .child(self.inspector(right, cx));
            if width >= 780. {
                panel = panel.child(self.divider(cx));
            }
            body = body.child(panel);
        }
        let status = if self.sending {
            "同步中"
        } else if self.nav.multi {
            "多选"
        } else if self.form.is_some() {
            "编辑"
        } else {
            "NORMAL"
        };
        let mut foot = row()
            .flex_none()
            .h(px(31.))
            .bg(rgb(CARD))
            .text_size(px(13.))
            .child(
                row()
                    .h_full()
                    .px_5()
                    .bg(rgb(BLUE))
                    .text_color(rgb(BG))
                    .child(mono(status).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                caption(format!(
                    "  {}  /  {}",
                    self.shown.scope_label(),
                    self.shown.view.date
                ))
                .truncate(),
            );
        if let Some(note) = &self.notice {
            foot = foot.child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(MINT))
                    .child(note.clone()),
            );
        } else {
            foot = foot.child(div().flex_1());
        }
        if width > 775. {
            foot = foot
                .child(mono(self.shown.zone.to_string()).text_color(rgb(MUTED)))
                .child(caption(format!("  {}   ", self.shown.user_name())));
        }
        let mut result = column().flex_1().child(body).child(foot);
        if self.form.is_some() {
            return result.child(
                row()
                    .flex_none()
                    .px_4()
                    .h(px(36.))
                    .child(key("Enter"))
                    .child(caption("确认输入"))
                    .child(key("Esc"))
                    .child(caption("取消")),
            );
        }
        if width > 425. && height > 480. {
            let mut hints = row().flex_none().px_3().gap_1().h(px(36.));
            if self.nav.multi {
                for (k, v) in [
                    ("Space", "点选"),
                    ("2 J", "扩选"),
                    ("Enter", "排期"),
                    ("M", "整体改期"),
                    ("Esc", "取消"),
                ] {
                    if width < 600. && k == "2 J" {
                        continue;
                    }
                    hints = hints.child(key(k)).child(caption(v).mr_1());
                }
            } else {
                for (k, v) in [
                    ("Space", "操作"),
                    ("Enter", "详情"),
                    ("V", "多选"),
                    ("/", "查找"),
                    (":", "命令"),
                    ("F1", "帮助"),
                ] {
                    if k == "V" && (!self.enabled(Task::Multi) || width < 600.)
                        || k == ":" && width < 600.
                    {
                        continue;
                    }
                    hints =
                        hints.child(control(k).px_1().child(key(k)).child(caption(v)).on_click(
                            cx.listener(move |app, _, w, cx| match k {
                                "Enter" => app.perform(Task::Details, w, cx),
                                "V" => app.perform(Task::Multi, w, cx),
                                "/" => app.find(w, cx),
                                "F1" => app.open_panel(Panel::Guide, w, cx),
                                _ => app.open_panel(Panel::Actions, w, cx),
                            }),
                        ));
                }
            }
            if width > 890. {
                hints = hints.child(div().flex_1()).child(
                    div()
                        .id("bottom-navigation")
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(self.tool(Task::Back, cx))
                        .child(caption("跳转"))
                        .child(self.tool(Task::Forward, cx)),
                );
            }
            result = result.child(hints);
        }
        result
    }
}
pub(super) fn key(text: &str) -> Div {
    mono(text)
        .text_size(px(12.))
        .text_color(rgb(0xc9d5f4))
        .px_1()
        .rounded_sm()
        .bg(rgb(CARD))
        .border_1()
        .border_color(rgb(0x3b4157))
}
