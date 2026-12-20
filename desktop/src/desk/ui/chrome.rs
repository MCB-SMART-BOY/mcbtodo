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
        let compact = width < 950.;
        let tiny = width < 720.;
        let mini = width < 550.;
        let mut leading = row().flex_1().min_w_0().gap_0p5().child(
            control("home")
                .px_1()
                .child(brand(!compact))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("主页 · 根范围今日手账").build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.open_home(w, cx))),
        );
        if !tiny {
            leading = leading
                .child(div().w(px(1.)).h(px(16.)).mx_1().bg(rgb(colors().border)))
                .child(self.tool(Task::Back, cx).px_1())
                .child(self.tool(Task::Forward, cx).px_1());
        }
        let path = scope_caption(&self.shown, self.shown.scope);
        let leaf = self
            .shown
            .scopes
            .iter()
            .find(|s| s.id == self.shown.scope)
            .map_or(path.as_str(), |s| s.name.as_str());
        let label = scope_tail(&path, leaf, if width >= 1440. { 22. } else { 10. });
        leading = leading.child(
            control("where")
                .flex_shrink(1.)
                .min_w_0()
                .px_1()
                .gap_1()
                .child(
                    div()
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
                .on_click(cx.listener(|app, _, w, cx| app.open_scopes(w, cx))),
        );
        let line = row()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .px(px(if tiny { 6. } else { 13. }))
            .gap_1()
            .bg(rgb(colors().panel))
            .border_b_1()
            .border_color(rgb(colors().border));
        if self.nav.finding {
            return line
                .child(leading)
                .child(
                    div().w(px((width * 0.5).min(470.))).child(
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
                )))
                .child(div().flex_1());
        }
        let mut views = row()
            .flex_none()
            .gap_0p5()
            .rounded_lg()
            .bg(rgb(colors().hover))
            .p(px(2.));
        let (calendar, _) = self.nav.calendar.tab();
        let choices = [
            (Some(calendar), "日程", Icon::Calendar),
            (None, "手账", Icon::Book),
            (Some(Mode::Items), "工作项", Icon::List),
            (Some(Mode::Graph), "关系图", Icon::Graph),
            (Some(Mode::Canvas), "画布", Icon::Canvas),
        ];
        let visible = if mini {
            2
        } else if tiny {
            3
        } else {
            5
        };
        let mut overflow = false;
        for (n, (mode, label, kind)) in choices.into_iter().enumerate() {
            let active = match mode {
                None => self.page == Page::Scopes && self.room.is_journal(),
                Some(m) => matches!(self.page, Page::Board | Page::Review) && self.nav.mode == m,
            };
            if n >= visible {
                overflow |= active;
                continue;
            }
            let ink = if active {
                colors().blue
            } else {
                colors().subtle
            };
            views = views.child(
                control(label)
                    .h(px(29.))
                    .gap_1()
                    .px(px(if width >= 1180. {
                        12.
                    } else if tiny {
                        6.
                    } else {
                        8.
                    }))
                    .text_color(rgb(ink))
                    .when(active, |v| {
                        v.bg(rgb(colors().bg)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(width >= 1180., |v| v.child(icon(kind, ink)))
                    .child(label)
                    .on_click(cx.listener(move |app, _, w, cx| match mode {
                        None => app.open_room_tab(scopes::Tab::Journal, w, cx),
                        Some(m) => app.set_mode(m, w, cx),
                    })),
            );
        }
        views = views.child(self.more_views(visible, overflow, cx));
        let mut right = row().flex_1().min_w_0().justify_end().gap_1();
        if !tiny {
            right = right.child(self.tool(Task::Preferences, cx).px_1());
        }
        if !tiny && self.page != Page::Review {
            right = right.child(self.tool(Task::Find, cx).px_1());
        }
        for (task, label, selected) in [
            (Task::Plans, "审阅", self.page == Page::Review),
            (Task::Chat, "会话", self.page == Page::Chat),
        ] {
            let pending = task == Task::Plans && self.has_pending_plan();
            let ink = if selected {
                colors().blue
            } else if pending {
                colors().amber
            } else {
                colors().subtle
            };
            let (_, _, _, glyph) = task.info();
            let tip = task.hint(&self.shown);
            right = right.child(
                control(label)
                    .px(px(if tiny { 4. } else { 7. }))
                    .gap_1()
                    .text_color(rgb(ink))
                    .child(icon(glyph, ink))
                    .when(!compact, |b| {
                        b.child(if pending { "待审阅" } else { label })
                    })
                    .when(selected, |b| b.bg(rgb(colors().select)))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, w, cx| app.perform(task, w, cx))),
            );
        }
        line.child(leading).child(views).child(right)
    }

    fn more_views(&self, visible: usize, active: bool, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::{
            IconName, Sizable as _,
            button::{Button, ButtonVariants as _},
            menu::{DropdownMenu as _, PopupMenuItem},
        };
        let owner = cx.weak_entity();
        let selected = (self.page == Page::Scopes).then(|| self.room.tab());
        let mut more = div().flex_none().rounded_md();
        if active || selected.is_some_and(|s| s != scopes::Tab::Journal) {
            more = more.bg(rgb(colors().bg))
        }
        more.child(
            Button::new("more-views")
                .small()
                .ghost()
                .tab_stop(false)
                .icon(IconName::Ellipsis)
                .tooltip("更多视图、命令与外观")
                .dropdown_menu(move |mut menu, window, cx| {
                    menu = menu
                        .scrollable(true)
                        .max_h(window.viewport_size().height - px(66.));
                    for (tab, label) in [
                        (scopes::Tab::Directory, "目录与资源"),
                        (scopes::Tab::Boundary, "边界图"),
                        (scopes::Tab::Matrix, "成员矩阵"),
                        (scopes::Tab::References, "集合引用"),
                    ] {
                        let view = owner.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .checked(selected == Some(tab))
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        view.update(cx, |app, cx| app.open_room_tab(tab, w, cx));
                                }),
                        );
                    }
                    let mut extra = vec![];
                    if visible < 3 {
                        extra.push(Task::Items)
                    }
                    if visible < 5 {
                        extra.extend([
                            Task::Graph,
                            Task::Canvas,
                            Task::Find,
                            Task::Back,
                            Task::Forward,
                        ]);
                    }
                    extra.extend([
                        Task::Preferences,
                        Task::Log,
                        Task::Undo,
                        Task::Redo,
                        Task::NewWindow,
                    ]);
                    menu = menu.separator();
                    for task in extra {
                        let view = owner.clone();
                        let Some(entity) = owner.upgrade() else {
                            return menu;
                        };
                        let app = entity.read(cx);
                        menu = menu.item(
                            PopupMenuItem::new(task.info().0)
                                .disabled(!app.enabled(task))
                                .on_click(move |_, w, cx| {
                                    let _ = view.update(cx, |app, cx| app.perform(task, w, cx));
                                }),
                        );
                    }
                    let view = owner.clone();
                    menu = menu.item(PopupMenuItem::new("命令面板    Ctrl Shift P").on_click(
                        move |_, w, cx| {
                            let _ =
                                view.update(cx, |app, cx| app.open_panel(Panel::Actions, w, cx));
                        },
                    ));
                    crate::Appearance::menu(menu.separator())
                }),
        )
    }

    pub(super) fn weekly_load_chart(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let date = self.shown.view.date;
        let week = date - Days::new(date.weekday().num_days_from_monday().into());
        let mut load = [0i64; 7];
        for r in &self.shown.view.rows {
            if let Some(b) = r.item.block {
                let a = b.start.with_timezone(&self.shown.zone).date_naive();
                let z = (b.end - chrono::Duration::nanoseconds(1))
                    .with_timezone(&self.shown.zone)
                    .date_naive();
                for (i, m) in load.iter_mut().enumerate() {
                    let d = week + Days::new(i as u64);
                    if a <= d && d <= z {
                        *m += calendar::day_minutes(b, d, self.shown.zone)
                    }
                }
            }
        }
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
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.go_day(day, w, cx);
                            app.nav.weekly_load = false;
                        })),
                );
            }
        }
        column().flex_1().px_5().child(bars)
    }
    pub(super) fn toolbar(
        &self,
        width: f32,
        camera: Option<canvas::camera::Frame>,
        cx: &mut Context<Self>,
    ) -> Div {
        let date = self.shown.view.date;
        let compact = width < 766.;
        let mut bar = row()
            .flex_none()
            .px(px(if compact { 16. } else { 26. }))
            .h(px(if compact { 62. } else { 76. }))
            .gap_1();
        let label = match self.nav.mode {
            Mode::Items => "工作项".to_string(),
            Mode::Graph => "工作依赖".to_string(),
            Mode::Canvas => "关系画布".to_string(),
            Mode::Week => {
                let first = date - Days::new(date.weekday().num_days_from_monday().into());
                let last = first + Days::new(6);
                if compact {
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
            Mode::Day if width < 506. => date.format("%m/%d").to_string(),
            _ => format!("{} 月 {} 日", date.month(), date.day()),
        };
        bar = bar.child(title(label).text_size(px(if compact { 20. } else { 25. })));
        if !compact && self.nav.mode == Mode::Week {
            bar = bar.child(caption(format!(" {} 年 ", date.year())));
        }
        if !compact && self.nav.mode == Mode::Day {
            bar = bar.child(caption(format!(
                " 周{} ",
                WEEK[date.weekday().num_days_from_monday() as usize]
            )));
        }
        if !compact && matches!(self.nav.mode, Mode::Graph | Mode::Canvas) {
            bar = bar.child(caption(date.format("%m 月 %d 日").to_string()).ml_2());
        }
        if self.nav.mode == Mode::Items {
            if !self.nav.multi && self.page == Page::Board {
                bar = bar.child(self.work_filter(cx))
            }
            if !compact {
                bar = bar.child(caption(format!("{} 项", self.shown.view.rows.len())));
            }
        } else if !matches!(self.nav.mode, Mode::Graph | Mode::Canvas) && self.page == Page::Board {
            bar = bar
                .child(day_arrow("prev", -1, false, cx))
                .child(day_arrow("next", 1, false, cx));
            if width > 545. {
                bar = bar.child(
                    control("go-today")
                        .child(caption("今天"))
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.submit(Source::Button(DeskAction::Day(None)), w, cx)
                        })),
                );
            }
        }
        bar = bar.child(div().flex_1());
        if let Some(frame) = camera {
            bar = bar.child(frame.controls(cx));
        }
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
                let mut multi = control("multi")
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
                        .child("全选")
                        .on_click(cx.listener(|app, _, _, cx| app.mark_all(cx))),
                );
            }
            let mut new = control("create")
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("新建工作    A").build(w, cx)
                })
                .ml_2()
                .text_color(rgb(colors().blue))
                .child(icon(Icon::Plus, colors().blue))
                .on_click(cx.listener(|app, _, w, cx| app.perform(Task::Add, w, cx)));
            if !compact {
                new = new
                    .child("新建工作")
                    .font_weight(FontWeight::SEMIBOLD)
                    .px_3();
            }
            bar = bar.child(new);
        }
        bar
    }

    pub(super) fn board_content(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let body = (height - if width < 766. { 62. } else { 76. }).max(120.);
        let content = match self.nav.mode {
            Mode::Day | Mode::Items => self.agenda(width, body, cx),
            Mode::Graph => return self.graph(width, cx),
            Mode::Canvas => return self.canvas(width, cx),
            Mode::Week | Mode::Month => {
                self.calendar_grid(self.nav.mode == Mode::Month, width, body, cx)
            }
        };
        column()
            .flex_1()
            .overflow_hidden()
            .child(self.toolbar(width, None, cx))
            .child(content)
    }

    pub(super) fn details_panel(&self, width: f32, resizable: bool, cx: &mut Context<Self>) -> Div {
        row()
            .relative()
            .flex_none()
            .items_stretch()
            .w(px(width))
            .child(self.inspector(width, cx))
            .when(resizable, |b| b.child(self.divider(cx)))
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
