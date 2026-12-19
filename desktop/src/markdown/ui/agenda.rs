use super::*;
impl WorkspaceApp {
    pub(super) fn calendar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let start = self.grid_start();
        let today = chrono::Utc::now()
            .with_timezone(&self.timezone)
            .date_naive();
        let mut pane = column()
            .id("calendar")
            .overflow_y_scroll()
            .flex_none()
            .w(px(288.))
            .h_full()
            .px_4()
            .py_5()
            .gap_2()
            .bg(rgb(colors().panel))
            .border_r_1()
            .border_color(rgb(colors().border))
            .child(
                row()
                    .flex_none()
                    .child(title(self.day.format("%Y 年 %-m 月").to_string()).text_size(px(17.)))
                    .child(div().flex_1())
                    .child(button("prev-month", "‹", PrevMonth).text_size(px(23.)))
                    .child(button("next-month", "›", NextMonth).text_size(px(23.))),
            )
            .child(
                row()
                    .flex_none()
                    .mt_2()
                    .gap_0()
                    .children(WEEK.map(|s| self.muted(s).flex_1().text_center())),
            );
        for week in 0..6 {
            let cells = (0..7).map(|weekday| {
                let index = week * 7 + weekday;
                let day = start + chrono::Duration::days(index as i64);
                let tint = if self.day == day {
                    p.accent.gpui()
                } else {
                    rgb(colors().panel)
                };
                let ink = if self.day == day {
                    rgb(colors().bg)
                } else if day.month() != self.day.month() {
                    p.muted.gpui()
                } else {
                    rgb(colors().text)
                };
                let items = self.schedule.day(day);
                let dots = items
                    .iter()
                    .filter_map(|&i| {
                        let kind = self.cache.calendar()[i].kind;
                        (kind != CalendarKind::ActivePeriod).then_some(kind)
                    })
                    .take(3)
                    .map(|kind| {
                        let color = if self.day == day {
                            ink
                        } else {
                            self.kind(kind).1
                        };
                        div().size_1().rounded_full().bg(color)
                    });
                column()
                    .id(ElementId::named_usize("day", index))
                    .flex_1()
                    .h(px(35.))
                    .justify_center()
                    .items_center()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(tint)
                    .border_1()
                    .border_color(if day == today { p.accent.gpui() } else { tint })
                    .hover(move |s| s.border_color(p.accent.gpui()))
                    .text_color(ink)
                    .child(mono(day.day().to_string()).text_size(px(14.)))
                    .child(row().gap_0p5().h(px(5.)).children(dots))
                    .on_click(cx.listener(move |app, _, _, cx| app.select_day(day, cx)))
            });
            pane = pane.child(row().flex_none().gap_0().children(cells));
        }
        let monday =
            self.day - chrono::Duration::days(self.day.weekday().num_days_from_monday().into());

        let counts: Vec<_> = WEEK
            .iter()
            .enumerate()
            .map(|(n, _)| {
                let day = monday + chrono::Duration::days(n as i64);
                self.schedule
                    .day(day)
                    .iter()
                    .filter(|&&i| self.cache.calendar()[i].kind == CalendarKind::TimeBlock)
                    .count()
            })
            .collect();
        let max = counts.iter().copied().max().unwrap_or(0).max(1);
        pane = pane.child(
            row()
                .flex_none()
                .border_t_1()
                .border_color(rgb(colors().border))
                .mt_4()
                .pt_4()
                .child(self.muted("本周时间块"))
                .child(div().flex_1())
                .child(self.muted("按天统计")),
        );
        for (n, count) in counts.into_iter().enumerate() {
            let day = monday + chrono::Duration::days(n as i64);
            let color = if day == self.day {
                p.accent.gpui()
            } else {
                p.muted.gpui()
            };
            pane = pane.child(
                row()
                    .id(ElementId::named_usize("week", n))
                    .flex_none()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(
                        self.muted(format!("周{}", WEEK[n]))
                            .text_color(color)
                            .w(px(34.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(5.))
                            .rounded_full()
                            .bg(rgb(colors().border))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(color)
                                    .w(gpui_kit::relative(count as f32 / max as f32)),
                            ),
                    )
                    .child(
                        mono(count.to_string())
                            .w(px(34.))
                            .text_right()
                            .text_color(color),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.select_day(day, cx))),
            );
        }
        pane.into_any_element()
    }

    fn list_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let selected = match self.location {
            Location::Day(key) => key == Some(Slot::from(self.agenda_row(i))),
            Location::Work(id) => id == Some(self.cache.graph()[i].id),
            Location::Inbox(id) => id == Some(self.inbox[i].id),
            Location::Review(id) => id == Some(self.review[i].item.id),
            Location::Board(..) | Location::Graph { .. } => false,
        };
        let (id, label, subtitle, tag, color) = if matches!(self.location, Location::Work(_)) {
            let node = &self.cache.graph()[i];
            let (label, color) = self.state_label(node.status, node.blocked);
            (
                node.id,
                &node.title,
                format!(
                    "前置 {}    后续 {}    {}",
                    node.prerequisites.len(),
                    node.dependents.len(),
                    abbreviated(node.id)
                ),
                if node.blocked { "受阻" } else { label },
                if node.blocked {
                    p.warning.gpui()
                } else {
                    color
                },
            )
        } else if matches!(self.location, Location::Review(_)) {
            let entry = &self.review[i];
            let reason = if entry.overdue {
                ("已过期", p.error.gpui())
            } else if entry.yesterday {
                ("昨日未完成", p.warning.gpui())
            } else {
                ("未排期", p.muted.gpui())
            };
            let mut info = vec![];
            if let Some(due) = entry
                .item
                .deadline
                .and_then(|d| d.local_date(self.workspace_zone))
            {
                info.push(format!("截止 {}", due.format("%m-%d")));
            }
            if entry.yesterday {
                info.push(entry.previous.map_or_else(
                    || "昨日未完成".into(),
                    |span| {
                        format!(
                            "昨日 {}",
                            span.start()
                                .with_timezone(&self.workspace_zone)
                                .format("%H:%M")
                        )
                    },
                ));
            }
            if entry.unscheduled && (entry.overdue || entry.yesterday) {
                info.push("未排期".into());
            }
            if self.viewport.width >= px(985.) || info.is_empty() {
                info.push(entry.item.task.clone());
            }
            (
                entry.item.id,
                &entry.item.title,
                info.join(" · "),
                reason.0,
                reason.1,
            )
        } else if matches!(self.location, Location::Inbox(_)) {
            let row = &self.inbox[i];
            (
                row.id,
                &row.title,
                format!(
                    "{}   {}",
                    row.captured_at
                        .with_timezone(&self.timezone)
                        .format("%Y-%m-%d %H:%M"),
                    abbreviated(row.id)
                ),
                "待整理",
                p.warning.gpui(),
            )
        } else {
            let item = self.agenda_row(i);
            let (tag, color) = self.kind(item.kind);
            (
                item.id,
                &item.title,
                time_text(item, self.timezone),
                tag,
                color,
            )
        };
        let mut body = row()
            .id(ElementId::named_usize("list-row", i))
            .h(px(68.))
            .w_full()
            .gap_3()
            .rounded_md()
            .cursor_pointer()
            .border_l_3()
            .pl_3()
            .pr_3()
            .border_color(if selected {
                p.accent.gpui()
            } else {
                rgb(colors().bg)
            })
            .bg(if selected {
                p.accent.gpui_alpha(0.15)
            } else {
                rgb(colors().bg)
            })
            .hover(move |s| {
                if selected {
                    s
                } else {
                    s.bg(rgb(colors().card))
                }
            })
            .child(div().size_2().rounded_full().bg(color))
            .child(
                column()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(label.clone()),
                    )
                    .child(mono(subtitle).text_color(if selected {
                        p.accent.gpui()
                    } else {
                        p.muted.gpui()
                    })),
            );
        if matches!(self.location, Location::Review(_)) && self.review[i].item.blocked {
            body = body.child(chip("受阻", p.warning.gpui()));
        }
        if matches!(self.location, Location::Day(_))
            && let Some(&idx) = self.schedule.work.get(&id)
        {
            let node = &self.cache.graph()[idx];
            if node.status == WorkUnitStatus::Completed || node.status == WorkUnitStatus::Cancelled
            {
                let (label, tint) = self.state_label(node.status, node.blocked);
                body = body.child(chip(label, tint));
            } else if node.blocked {
                body = body.child(chip("受阻", p.warning.gpui()));
            }
        }
        div()
            .h(px(73.))
            .child(body.child(chip(tag, color)).on_click(cx.listener(
                move |app, event: &gpui_kit::ClickEvent, window, cx| {
                    if app.index() != Some(i) {
                        app.select_index(i, cx);
                    }
                    if event.click_count() == 2 && app.selected_work() == Some(id) {
                        app.show_graph(id, cx);
                    } else if event.click_count() == 2 && matches!(app.location, Location::Inbox(_))
                    {
                        app.file_item(window, cx);
                    }
                },
            )))
            .into_any_element()
    }

    pub(super) fn agenda(&self, cx: &mut Context<Self>) -> AnyElement {
        let work = matches!(self.location, Location::Work(_));
        let inbox = matches!(self.location, Location::Inbox(_));
        let review = matches!(self.location, Location::Review(_));
        let narrow = self.viewport.width < px(660.);
        let (label, n) = if review {
            (format!("继续工作    {}", self.day), self.review.len())
        } else if work {
            ("全部工作项".into(), self.cache.graph().len())
        } else if inbox {
            ("收件箱".into(), self.inbox.len())
        } else {
            (
                format!(
                    "{}   周{}",
                    self.day.format("%-m 月 %-d 日"),
                    WEEK[self.day.weekday().num_days_from_monday() as usize]
                ),
                self.rows().len(),
            )
        };
        let mut head = row()
            .flex_none()
            .h(px(if narrow { 48. } else { 78. }))
            .child(title(label))
            .child(div().flex_1());
        if !work && !inbox {
            head = head
                .child(button("prev-day", "‹", PrevDay).text_size(px(22.)))
                .child(
                    button("today", "今天", Today)
                        .border_1()
                        .border_color(rgb(colors().border)),
                )
                .child(button("next-day", "›", NextDay).text_size(px(22.)));
        }
        let mut list = column()
            .flex_1()
            .h_full()
            .px_4()
            .overflow_hidden()
            .child(head)
            .child(
                row()
                    .flex_none()
                    .pb_3()
                    .child(self.muted(format!("{n} 项")))
                    .child(div().flex_1())
                    .child(self.muted(if review {
                        self.workspace_zone.name()
                    } else if work {
                        "包含未排期工作项"
                    } else if inbox {
                        "转为工作项后可以排期"
                    } else {
                        self.timezone.name()
                    })),
            );
        if review {
            if let Some(error) = &self.review_error {
                list = list.child(
                    div()
                        .text_color(self.palette.error.gpui())
                        .child(format!("读取失败 · {error}")),
                );
            } else if n > 0 && !narrow {
                let [overdue, yesterday, unscheduled] = self.review_counts;
                list = list.child(self.muted(format!(
                    "过期 {overdue}    昨日未完成 {yesterday}    未排期 {unscheduled}    ·    可同时符合多项"
                )).pb_3().flex_none());
            }
        }
        if inbox && let Some(error) = &self.inbox_error {
            list = list.child(
                div()
                    .text_color(self.palette.error.gpui())
                    .child(format!("收件箱读取失败 · {error}")),
            );
        }
        if n > 0 {
            list = list.child(
                uniform_list(
                    "entries",
                    n,
                    cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| app.list_row(i, cx)).collect()
                    }),
                )
                .flex_1()
                .track_scroll(&self.list_scroll),
            );
        } else {
            let prompt = if self.pending
                || (inbox && self.inbox_task.is_some())
                || (review && self.review_task.is_some())
            {
                "正在读取…"
            } else if self.load_error.is_some()
                || (inbox && self.inbox_error.is_some())
                || (review && self.review_error.is_some())
            {
                "无法读取，请刷新"
            } else if inbox {
                "收件箱已清空"
            } else if review {
                "没有待重新安排的工作"
            } else if self.cache.graph().is_empty() {
                "从第一项工作开始"
            } else if work {
                "暂无工作项"
            } else {
                "当天没有日程"
            };
            let mut empty = column()
                .items_center()
                .justify_center()
                .flex_1()
                .gap_4()
                .pb_16()
                .child(title(prompt));
            if self.load_error.is_none() && !self.pending {
                if review {
                    empty = empty.child(
                        button("return-agenda", "查看日程    F7", Agenda).bg(rgb(colors().card)),
                    );
                } else if inbox {
                    if self.inbox_task.is_none() && self.inbox_error.is_none() {
                        empty = empty.child(
                            button("empty-capture", "收集想法    C", Capture)
                                .bg(rgb(colors().card))
                                .text_color(self.palette.accent.gpui()),
                        );
                    }
                } else {
                    if !work && !self.cache.graph().is_empty() {
                        empty = empty.child(
                            button(
                                "review-unscheduled",
                                "继续昨日工作或安排未排期任务    V",
                                Review,
                            )
                            .bg(rgb(colors().card)),
                        );
                    }
                    empty = empty
                        .child(
                            button("first-add", "＋  新建工作项    A", Add)
                                .bg(self.palette.accent.gpui())
                                .text_color(rgb(colors().bg))
                                .h(px(40.)),
                        )
                        .child(
                            button("quick-capture", "先记到收件箱    C", Capture)
                                .text_color(self.palette.muted.gpui()),
                        );
                }
            }
            list = list.child(empty);
        }
        list.into_any_element()
    }
}
