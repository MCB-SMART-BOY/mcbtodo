use super::*;
use chrono::{Days, Utc};
use gpui_kit::{prelude::FluentBuilder as _, relative};

pub(super) use crate::components::{control, outline};
// Prefer the object being visited over a long hierarchy of ancestors.
// The complete path is available as the location control's tooltip.
fn scope_tail(path: &str, leaf: &str, budget: f32) -> String {
    let units = |s: &str| {
        s.chars()
            .map(|c| if c.is_ascii() { 1. } else { 2. })
            .sum::<f32>()
    };
    let mut tail = path;
    if units(tail) <= budget {
        return path.to_owned();
    }
    // Scope names themselves can contain slashes. Never split the leaf.
    while tail.len() > leaf.len() {
        let Some((_, next)) = tail.split_once(" / ") else {
            break;
        };
        tail = next;
        if units(tail) + 5. <= budget {
            return format!("… / {tail}");
        }
    }
    leaf.to_owned()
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
        .child(icon(
            if n < 0 { Icon::Left } else { Icon::Right },
            colors().subtle,
        ))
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
            .hover(|s| s.bg(rgb(colors().blue)))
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
        let board =
            self.page == Page::Board || self.page == Page::Review && width >= layout::REVIEW_SPLIT;
        let accent = colors().blue;
        let mut line = row()
            .h(px(60.))
            .flex_none()
            .px_3()
            .gap_1()
            .bg(rgb(colors().panel))
            .border_b_1()
            .border_color(rgb(colors().border));
        if self.nav.finding && width < 1300. {
            return line
                .child(icon(Icon::Find, colors().muted))
                .child(
                    div().flex_1().child(
                        Input::new(&self.search)
                            .aria_label("搜索工作项")
                            .w_full()
                            .bg(rgb(colors().bg)),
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
        // The same anchor stays at the leading edge in every surface.
        let path = scope_caption(&self.shown, self.shown.scope);
        let compact = width < 870.;
        let scope_width = if width < 490. {
            94.
        } else if width < 740. {
            136.
        } else if compact {
            151.
        } else {
            (width * 0.16).clamp(174., 282.)
        };
        let leaf = self
            .shown
            .scopes
            .iter()
            .find(|s| s.id == self.shown.scope)
            .map(|s| s.name.as_str())
            .unwrap_or(&path);
        let label = scope_tail(&path, leaf, (scope_width - 58.) / 7.6);
        let scope = control("where")
            .h(px(36.))
            .justify_start()
            .w(px(scope_width))
            .min_w_0()
            .when(width >= 490., |b| b.child(icon(Icon::Scope, accent)))
            .when(width < 490., |b| b.px_1().gap_1())
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            )
            .child(icon(Icon::Down, colors().muted))
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(format!(
                    "{path}   ·   切换范围   Ctrl Shift S"
                ))
                .build(w, cx)
            })
            .on_click(cx.listener(|app, _, w, cx| app.open_scopes(w, cx)));
        line = line.child(scope);
        if width >= 760. {
            line = line
                .child(div().h(px(20.)).w(px(1.)).bg(rgb(colors().border)).mx_1())
                .child(self.tool(Task::Back, cx).px_1())
                .child(self.tool(Task::Forward, cx).px_1());
        }
        if width >= 880. {
            line = line.child(div().w(px(10.)));
        }
        if board {
            let mut views = row()
                .gap_0()
                .flex_none()
                .bg(rgb(colors().bg))
                .rounded_lg()
                .border_1()
                .border_color(rgb(colors().rule))
                .p(px(3.));
            let (calendar, shortcut) = self.nav.calendar.tab();
            for (mode, label, kind, key) in [
                (calendar, "日程", Icon::Calendar, shortcut),
                (Mode::Items, "工作项", Icon::List, "F8"),
                (Mode::Graph, "关系图", Icon::Graph, "F9"),
                (Mode::Canvas, "画布", Icon::Canvas, "F10"),
            ] {
                let active = self.nav.mode == mode;
                let ink = if active { accent } else { colors().muted };
                let mut view = control(label)
                    .h(px(30.))
                    .text_color(rgb(ink))
                    .when(active, |b| {
                        b.bg(rgb(colors().select)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(width >= 1040., |b| b.px_3())
                    .when(width < 390., |b| b.px_1())
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(format!("{label}   {key}"))
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, w, cx| app.set_mode(mode, w, cx)));
                if width >= 976. || width < 584. {
                    view = view.child(icon(kind, ink));
                }
                if width >= 584. {
                    view = view.child(label);
                }
                views = views.child(view);
            }
            line = line.child(views);
        } else {
            line = line.child(
                control("return-board")
                    .child(icon(Icon::Left, colors().sky))
                    .child("工作台")
                    .on_click(cx.listener(|app, _, w, cx| {
                        if app.page == Page::Review {
                            app.close_review(w, cx)
                        } else {
                            app.navigate(Page::Board, w, cx)
                        }
                    })),
            );
        }
        line = line.child(div().flex_1());
        if self.nav.finding {
            line = line.child(
                div().w(px(if width >= 900. { 230. } else { 136. })).child(
                    Input::new(&self.search)
                        .aria_label("搜索工作项")
                        .w_full()
                        .bg(rgb(colors().bg)),
                ),
            );
        } else if width >= 715. && self.page != Page::Review {
            let mut search = control("search")
                .child(icon(Icon::Find, colors().muted))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("搜索工作项    Ctrl K").build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.find(w, cx)));
            if width >= 1440. {
                search = search
                    .w(px((width * 0.14).min(276.)))
                    .bg(rgb(colors().bg))
                    .border_1()
                    .border_color(rgb(colors().border))
                    .child(caption("搜索工作项"))
                    .child(div().flex_1())
                    .child(key("Ctrl K"))
                    .mr_1();
            }
            line = line.child(search);
        }

        let pending = self.has_pending_plan();
        let reviewing = self.page == Page::Review;
        let ink = if pending {
            colors().amber
        } else if reviewing {
            colors().blue
        } else {
            colors().text
        };
        line = line.child(
            control("review")
                .child(icon(Icon::Plan, ink))
                .text_color(rgb(ink))
                .when(reviewing, |b| b.bg(rgb(colors().select)))
                .when(width >= 693., |b| {
                    b.child(if pending { "待审阅" } else { "审阅" })
                })
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("审阅共享计划    Ctrl P")
                        .build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.toggle_review(w, cx))),
        );
        if self.page != Page::Chat {
            line = line.child(
                control("chat")
                    .child(icon(Icon::Chat, colors().sky))
                    .when(width >= 693., |b| b.child("会话"))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("进入独立会话    Ctrl L")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|app, _, w, cx| app.navigate(Page::Chat, w, cx))),
            );
        }
        line = line.child(
            control("command-menu")
                .child(icon(Icon::Command, colors().sky))
                .when(width >= 1230., |b| b.child("命令"))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("命令、历史和指南    Ctrl Shift P")
                        .build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.open_panel(Panel::Actions, w, cx))),
        );
        if width >= 1100. {
            use gpui_kit::{
                Anchor,
                component::{
                    button::{Button, ButtonVariants as _},
                    menu::DropdownMenu as _,
                },
            };
            line = line
                .child(div().mx_1().w(px(1.)).h(px(20.)).bg(rgb(colors().border)))
                .child(self.tool(Task::NewWindow, cx))
                .child(
                    Button::new("appearance-menu")
                        .ghost()
                        .child(icon(Icon::Contrast, colors().text))
                        .tooltip("外观 · 浅色 / 深色    Ctrl Shift T")
                        .dropdown_menu(|menu, _, _| crate::Appearance::menu(menu))
                        .anchor(Anchor::TopRight),
                );
        }
        if self.page == Page::Board && width >= 867. && !self.first_work() {
            line = line.child(
                control("details")
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("显示或隐藏详情").build(w, cx)
                    })
                    .child(icon(
                        Icon::Pane,
                        if self.nav.hide_details {
                            colors().muted
                        } else {
                            colors().blue
                        },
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
        let cell = ((height - 470.) / weeks as f32).clamp(33., 43.);
        for (i, dates) in days.chunks(7).enumerate() {
            let mut week_row = row().gap_0().h(px(cell));
            for (j, &d) in dates.iter().enumerate() {
                let selected = d == date;
                let ink = if selected {
                    colors().bg
                } else if d == today {
                    colors().blue
                } else if d.month() != date.month() {
                    colors().disabled
                } else if marks[7 * i + j] {
                    colors().text
                } else {
                    colors().subtle
                };
                let mut badge = column()
                    .id(ElementId::named_usize("date", i * 7 + j))
                    .cursor_pointer()
                    .size(px(31.))
                    .rounded_lg()
                    .justify_center()
                    .items_center()
                    .text_color(rgb(ink))
                    .hover(|s| s.bg(rgb(colors().hover)).text_color(rgb(colors().text)))
                    .child(mono(d.day().to_string()).text_size(px(15.)))
                    .on_click(cx.listener(move |app, _, w, cx| app.go_day(d, w, cx)));
                if marks[i * 7 + j] {
                    badge = badge.font_weight(FontWeight::SEMIBOLD).child(
                        div().size(px(3.)).rounded_full().bg(rgb(if selected {
                            colors().bg
                        } else {
                            colors().blue
                        })),
                    );
                }
                if selected {
                    badge = badge.bg(rgb(colors().blue)).font_weight(FontWeight::BOLD);
                } else if d == today {
                    badge = badge.border_1().border_color(rgb(colors().blue));
                }
                week_row = week_row.child(row().flex_1().justify_center().child(badge));
            }
            month = month.child(week_row);
        }
        let mut pane = column().flex_1().overflow_hidden().px_5().pt_2();
        if height >= 525. {
            pane = pane.child(month);
        }
        let mut tabs = row()
            .flex_none()
            .gap_0()
            .my_3()
            .p_0p5()
            .rounded_lg()
            .bg(rgb(colors().bg));
        for (load, name, glyph) in [
            (false, "时间轴", Icon::Clock),
            (true, "本周负荷", Icon::Load),
        ] {
            let selected = load == self.nav.weekly_load;
            let mut tab = control(name)
                .flex_1()
                .text_size(px(13.))
                .child(icon(
                    glyph,
                    if selected {
                        colors().sky
                    } else {
                        colors().muted
                    },
                ))
                .child(name)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.nav.weekly_load = load;
                    cx.notify();
                }));
            if selected {
                tab = tab.bg(rgb(colors().select)).text_color(rgb(colors().text));
            }
            tabs = tabs.child(tab);
        }
        pane = pane.child(tabs);
        if self.nav.weekly_load {
            let mut bars = column().id("load-bars").flex_1().overflow_y_scroll().child(
                row()
                    .mb_1()
                    .justify_between()
                    .child(caption("已排时长"))
                    .child(mono(minutes(load.iter().sum())).text_color(rgb(colors().sky))),
            );
            let peak = *load.iter().max().unwrap();
            if peak == 0 {
                bars = bars.child(caption("本周还没有安排。切回时间轴，拖入工作项就能排期。"));
            } else {
                for (i, m) in load.into_iter().enumerate() {
                    let day = week + Days::new(i as u64);
                    let ink = if day == date {
                        colors().blue
                    } else {
                        colors().muted
                    };
                    let mut track = row()
                        .flex_1()
                        .h(px(6.))
                        .bg(rgb(colors().rule))
                        .rounded_full();
                    if m > 0 {
                        track = track.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(if day == date {
                                    colors().blue
                                } else {
                                    colors().edge
                                }))
                                .w(relative(m as f32 / peak as f32)),
                        );
                    }
                    bars = bars.child(
                        row()
                            .id(ElementId::named_usize("load", i))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(colors().card)))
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
            pane = pane.child(bars);
        } else {
            pane = pane.child(self.day_schedule(241., cx));
        }
        column()
            .flex_none()
            .w(px(layout::RAIL))
            .bg(rgb(colors().panel))
            .border_r_1()
            .border_color(rgb(colors().border))
            .child(pane)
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
            .border_color(rgb(colors().border));
        let label = match self.nav.mode {
            Mode::Items => "工作项".to_string(),
            Mode::Graph => "工作依赖".to_string(),
            Mode::Canvas => "关系画布".to_string(),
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
        if matches!(self.nav.mode, Mode::Graph | Mode::Canvas) {
            bar = bar.child(caption(date.format("%m 月 %d 日").to_string()).ml_2());
        }
        if self.nav.mode == Mode::Items {
            bar = bar.child(caption(format!("  {} 项", self.shown.view.rows.len())));
        } else if !matches!(self.nav.mode, Mode::Graph | Mode::Canvas) && self.page == Page::Board {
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
        if !matches!(self.nav.mode, Mode::Graph | Mode::Items | Mode::Canvas) {
            let mut switch = row()
                .rounded_lg()
                .p(px(2.))
                .gap_0()
                .border_1()
                .border_color(rgb(colors().border))
                .bg(rgb(colors().panel));
            for (mode, label) in [(Mode::Day, "日"), (Mode::Week, "周"), (Mode::Month, "月")] {
                let mut b = control(label)
                    .h(px(28.))
                    .w(px(if compact { 30. } else { 45. }))
                    .text_color(rgb(colors().muted))
                    .child(label)
                    .on_click(cx.listener(move |app, _, w, cx| app.set_mode(mode, w, cx)));
                if self.nav.mode == mode {
                    b = b
                        .bg(rgb(colors().select))
                        .text_color(rgb(colors().blue))
                        .font_weight(FontWeight::SEMIBOLD);
                }
                switch = switch.child(b);
            }
            bar = bar.child(switch);
        }
        if self.page == Page::Review {
            return bar;
        }
        if self.nav.multi && !matches!(self.nav.mode, Mode::Items | Mode::Day) {
            return bar.child(
                control("end-multi")
                    .child(format!("取消多选 · {}", self.nav.marked.len()))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.nav.clear_marks();
                        cx.notify();
                    })),
            );
        }
        if self.shown.can_write_work()
            && !(self.nav.mode == Mode::Day && self.shown.view.rows.is_empty())
        {
            if !self.shown.view.rows.is_empty()
                && matches!(self.nav.mode, Mode::Items | Mode::Day)
                && width >= 475.
            {
                let mut multi = outline("multi")
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("选择多项工作").build(w, cx)
                    })
                    .ml_2()
                    .child(icon(
                        Icon::Multi,
                        if self.nav.multi {
                            colors().blue
                        } else {
                            colors().text
                        },
                    ))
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
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("新建工作    A").build(w, cx)
                })
                .ml_2()
                .bg(rgb(colors().blue))
                .text_color(rgb(colors().bg))
                .child(icon(Icon::Plus, colors().bg))
                .on_click(cx.listener(|app, _, w, cx| app.perform(Task::Add, w, cx)));
            if width >= 550. {
                new = new
                    .child("新建工作")
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_3();
            }
            bar = bar.child(new);
        }
        bar
    }
    pub(super) fn workspace(
        &self,
        width: f32,
        height: f32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let review = self.page == Page::Review;
        let layout::Panes {
            rail,
            inspector,
            right,
            center,
        } = self.panes(width);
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
                Mode::Day | Mode::Items => self.agenda(center, height, rail, cx),
                Mode::Graph => self.graph(center, cx),
                Mode::Canvas => self.canvas(center, cx),
                Mode::Week | Mode::Month => self.calendar_grid(
                    self.nav.mode == Mode::Month,
                    center,
                    (height - 138.).max(150.),
                    cx,
                ),
            };
            body = body.child(panel.child(content));
        }
        if review {
            body = body.child(self.review_panel(right, height - 42., w, cx));
        } else if inspector {
            let mut panel = row()
                .relative()
                .flex_none()
                .items_stretch()
                .w(px(right))
                .child(self.inspector(right, cx));
            if width >= layout::SPLIT {
                panel = panel.child(self.divider(cx));
            }
            body = body.child(panel);
        }
        column()
            .flex_1()
            .child(body)
            .child(self.status_line(width, cx))
    }

    pub(in crate::desk) fn first_work(&self) -> bool {
        self.page == Page::Board
            && self.nav.mode == Mode::Day
            && self.shown.view.rows.is_empty()
            && self.shown.can_write_work()
            && !self.nav.multi
            && self.nav.calendar_details == navigation::CalendarDetails::Work
    }

    pub(super) fn start_here(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut prompt = column()
            .w_full()
            .max_w(px(390.))
            .gap_3()
            .child(
                row().child(icon(Icon::Calendar, colors().blue)).child(
                    caption(self.shown.scope_label())
                        .text_color(rgb(colors().sky))
                        .truncate(),
                ),
            )
            .child(
                title(
                    if self.shown.view.date
                        == Utc::now().with_timezone(&self.shown.zone).date_naive()
                    {
                        "今天想完成什么？"
                    } else {
                        "想安排什么工作？"
                    },
                )
                .text_size(px(24.)),
            );
        if let Some(form) = &self.form {
            prompt = prompt.child(self.edit_form(form, width.min(390.), cx));
        } else {
            prompt = prompt
                .child(
                    div()
                        .text_color(rgb(colors().subtle))
                        .child("先写下工作名称。可以稍后再安排时间。"),
                )
                .child(
                    primary(button(
                        "first",
                        if self.shown.scopes.len() > 1 {
                            "在此范围新建工作"
                        } else {
                            "新建第一项工作"
                        },
                    ))
                    .mt_1()
                    .h(px(40.))
                    .on_click(cx.listener(|app, _, w, cx| app.new_work(w, cx))),
                )
                .child(div().mt_3().h(px(1.)).bg(rgb(colors().border)))
                .child(
                    control("agents")
                        .h(px(38.))
                        .child(icon(Icon::Chat, colors().blue))
                        .child("连接 OpenCode 或 Codex")
                        .child(icon(Icon::Right, colors().muted))
                        .on_click(cx.listener(|app, _, w, cx| app.open_agent_settings(w, cx))),
                );
        }
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .p_4()
            .child(prompt)
    }

    fn status_line(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut foot = row()
            .flex_none()
            .px_3()
            .gap_2()
            .h(px(42.))
            .border_t_1()
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .text_size(px(13.));
        if self.sending {
            return foot.child(caption("正在同步…"));
        }
        if let Some(form) = &self.form {
            if form.context != DraftContext::new(&self.shown) {
                return foot
                    .child(key("Esc"))
                    .child(caption("放弃本次输入，返回核对"));
            }
            return foot
                .child(key("Enter"))
                .child(caption("保存"))
                .child(key("Esc"))
                .child(caption("取消"));
        }
        if self.page == Page::Review {
            if width >= 580. {
                foot = foot.child(icon(Icon::Plan, colors().sky)).child(caption(
                    if self.shown.confirm {
                        "正在核对 · Esc 取消确认"
                    } else {
                        "Esc 关闭审阅"
                    },
                ));
            }
        } else if self.nav.multi {
            foot = foot.child(chip(
                format!("已选 {} 项", self.nav.marked.len()),
                rgb(colors().blue),
            ));
            if width >= 580. {
                foot = foot.child(caption("点选工作后一起安排时间"));
            }
        } else if width >= 660. {
            foot = foot.child(
                control("view-history")
                    .child(icon(Icon::History, colors().muted))
                    .child(caption("操作历史"))
                    .on_click(cx.listener(|app, _, w, cx| app.open_panel(Panel::Log, w, cx))),
            );
        }
        let note = if self.page == Page::Review {
            ""
        } else {
            self.notice.as_deref().unwrap_or("")
        };
        let action = if self.page == Page::Review {
            None
        } else if self.enabled(Task::Redo) {
            Some(Task::Redo)
        } else if self.enabled(Task::Undo) {
            Some(Task::Undo)
        } else {
            None
        };
        if let Some(task) = action {
            let label = task.label(&self.shown);
            foot = foot.child(
                control("last-edit")
                    .bg(rgb(colors().select))
                    .child(icon(
                        if task == Task::Undo {
                            Icon::Undo
                        } else {
                            Icon::Redo
                        },
                        colors().sky,
                    ))
                    .child(
                        div()
                            .truncate()
                            .max_w(px((width * 0.29).min(320.)))
                            .text_color(rgb(colors().sky))
                            .child(label.clone()),
                    )
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, w, cx| app.perform(task, w, cx))),
            );
        }
        foot = foot.child(
            div()
                .flex_1()
                .truncate()
                .text_color(rgb(colors().mint))
                .child(note.to_owned()),
        );
        if width > 900. {
            foot = foot
                .child(caption(self.shown.user_name()).truncate().max_w(px(120.)))
                .child(div().h(px(14.)).w(px(1.)).bg(rgb(colors().border)));
        }
        foot.child(
            control("guide")
                .child(caption("操作指南"))
                .child(key("F1"))
                .on_click(cx.listener(|app, _, w, cx| app.open_panel(Panel::Guide, w, cx))),
        )
    }
}
pub(super) fn key(text: &str) -> Div {
    mono(text)
        .text_size(px(12.))
        .text_color(rgb(colors().subtle))
        .px_1()
        .rounded_sm()
        .bg(rgb(colors().card))
        .border_1()
        .border_color(rgb(colors().rule))
}

#[cfg(test)]
mod tests {
    use super::scope_tail;
    #[test]
    fn location_keeps_the_leaf_when_shortening_its_ancestry() {
        assert_eq!(scope_tail("工作室 / 交付", "交付", 16.), "工作室 / 交付");
        assert_eq!(
            scope_tail("工作室 / 设计 / 甲 / 乙", "甲 / 乙", 6.),
            "甲 / 乙"
        );
        assert_eq!(scope_tail("工作室 / 设计 / 交付", "交付", 10.), "… / 交付");
    }
}
