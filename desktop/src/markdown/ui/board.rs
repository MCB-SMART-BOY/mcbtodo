//! Day workspace. One service observation supplies all three independently
//! scrollable lists. The same work can be both overdue and ready to start.
use super::*;
use mcbtodo_client::model::planning::PlanStatus;

const LANES: [&str; 3] = ["待处理", "可执行", "时间轴"];

impl WorkspaceApp {
    fn lane_color(&self, lane: usize) -> Rgba {
        let p = self.palette;
        [p.warning, p.success, p.block][lane].gpui()
    }

    fn board_entry(&self, lane: usize, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(data) = self.board.data.as_ref() else {
            return div().into_any_element();
        };
        let slot = self.board.slot(lane, i);
        let selected = self.location == Location::Board(lane, slot);
        // Link repeated work by UUID without confusing another occurrence
        // with the exact time block targeted by the current selection.
        let linked = !selected && slot.is_some_and(|s| Some(s.work_id()) == self.location.id());
        let active = if selected {
            p.accent.gpui_alpha(0.14)
        } else if linked {
            p.accent.gpui_alpha(0.075)
        } else {
            rgb(colors().card)
        };
        let mut card = column()
            .id(ElementId::named_usize(
                ["pending-row", "ready-row", "timeline-row"][lane],
                i,
            ))
            .gap_1()
            .flex_1()
            .h(px(72.))
            .justify_center()
            .px_3()
            .rounded_lg()
            .cursor_pointer()
            .bg(active)
            .border_1()
            .border_color(if selected {
                p.accent.gpui()
            } else if linked {
                p.accent.gpui_alpha(0.36)
            } else {
                rgb(colors().card)
            })
            .hover(move |s| {
                s.bg(if selected {
                    active
                } else {
                    rgb(colors().hover)
                })
            })
            .on_click(
                cx.listener(move |app, event: &gpui_kit::ClickEvent, _, cx| {
                    app.select_board(lane, i, cx);
                    if event.click_count() == 2
                        && let Some(id) = app.selected_work()
                    {
                        app.show_graph(id, cx)
                    }
                }),
            );

        let mut body = row().w_full().min_w_0().h(px(82.)).items_center();
        if lane == 2 {
            let item = &data.timeline[i];
            let (kind, tint) = self.kind(item.kind);
            body = body.child(
                column()
                    .items_center()
                    .gap_1()
                    .w(px(13.))
                    .h_full()
                    .child(div().w(px(1.)).flex_1().bg(rgb(colors().border)))
                    .child(div().size_2().rounded_full().bg(tint))
                    .child(div().w(px(1.)).flex_1().bg(rgb(colors().border))),
            );
            let mut stamp = row().child(
                mono(time_text(item, self.workspace_zone))
                    .flex_1()
                    .text_color(tint),
            );
            if linked {
                stamp = stamp.child(chip("同一工作", p.accent.gpui()));
            } else if self.viewport.width >= px(1000.) || self.viewport.width < px(810.) {
                stamp = stamp.child(self.muted(kind));
            }
            card = card
                .child(stamp)
                .child(title(item.title.clone()).text_size(px(15.)));
        } else {
            let (item, subtitle) = if lane == 0 {
                let r = &data.pending[i];
                let mut labels = Vec::new();
                if r.overdue
                    && let Some(day) = r
                        .item
                        .deadline
                        .and_then(|d| d.local_date(self.workspace_zone))
                {
                    labels.push(format!("逾期 {}", day.format("%m-%d")));
                }
                if let Some(previous) = r.previous {
                    labels.push(format!(
                        "昨日 {}",
                        previous
                            .start()
                            .with_timezone(&self.workspace_zone)
                            .format("%H:%M")
                    ));
                }
                if r.unscheduled {
                    labels.push("未排期".into());
                }
                (&r.item, labels.join(" · "))
            } else {
                let item = &data.ready[i];
                (item, format!("{}  /  {}", item.project, item.task))
            };
            let mut top = row().child(title(item.title.clone()).text_size(px(15.)).flex_1());
            if linked {
                top = top.child(chip("同一工作", p.accent.gpui()));
            }
            if item.blocked {
                top = top.child(chip("受阻", p.warning.gpui()));
            } else if lane == 1 && item.status == WorkUnitStatus::InProgress {
                top = top.child(chip("进行中", p.success.gpui()));
            } else if lane == 1
                && let Some(day) = item
                    .deadline
                    .and_then(|d| d.local_date(self.workspace_zone))
            {
                top = top.child(chip(
                    format!("{} 截止", day.format("%m-%d")),
                    if day < self.day {
                        p.error.gpui()
                    } else {
                        p.muted.gpui()
                    },
                ));
            }
            let color = if lane == 0 && data.pending[i].overdue {
                p.error
            } else {
                p.muted
            };
            card = card
                .child(top)
                .child(self.muted(subtitle).text_color(color.gpui()));
        }
        body.child(card).into_any_element()
    }

    fn lane(&self, lane: usize, active: bool, narrow: bool, cx: &mut Context<Self>) -> Div {
        let n = self.board.len(lane);
        let mut list = column()
            .flex_1()
            .h_full()
            .p_3()
            .gap_2()
            .rounded_xl()
            .bg(rgb(colors().panel));
        if !narrow {
            list = list.child(
                row()
                    .flex_none()
                    .h(px(33.))
                    .px_1()
                    .child(div().rounded_full().size_2().bg(self.lane_color(lane)))
                    .child(title(LANES[lane]).text_size(px(16.)))
                    .child(mono(n.to_string()).text_color(self.palette.muted.gpui()))
                    .child(div().flex_1())
                    .child(self.muted(if active { "↑  ↓" } else { "" })),
            );
        }
        if n > 0 {
            list = list.child(
                uniform_list(
                    ["pending", "ready", "timeline"][lane],
                    n,
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter(|i| *i < app.board.len(lane))
                            .map(|i| app.board_entry(lane, i, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .flex_1()
                .track_scroll(&self.board.scroll[lane]),
            );
        } else {
            let hint = if self.board.loading.is_some() {
                "正在读取…"
            } else if self.board.error.is_some() {
                "未能读取"
            } else {
                ["已整理完毕", "暂无可执行工作", "当天还没有安排"][lane]
            };
            list = list.child(self.muted(hint).p_4().text_center());
            if lane == 1 && self.board.error.is_none() && self.board.loading.is_none() {
                list = list.child(
                    button("create-first", "新建工作  A", Add)
                        .text_color(self.palette.accent.gpui()),
                );
            }
        }
        list
    }

    pub(super) fn render_board(&self, lane: usize, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let narrow = self.viewport.width < px(810.);
        let small = self.viewport.width < px(590.);
        let mut head = row()
            .flex_none()
            .h(px(if small { 42. } else { 59. }))
            .child(
                title(format!(
                    "{}    周{}",
                    self.day.format("%-m 月 %-d 日"),
                    WEEK[self.day.weekday().num_days_from_monday() as usize]
                ))
                .text_size(px(if small { 17. } else { 23. })),
            );
        if !small {
            head = head.child(self.muted(self.workspace_zone.name()).ml_2());
        }
        head = head
            .child(div().flex_1())
            .child(button("prev-day", "‹", PrevDay).text_size(px(23.)))
            .child(button("go-today", "今天", Today).bg(rgb(colors().card)))
            .child(button("next-day", "›", NextDay).text_size(px(23.)));
        let mut outer = column().p_4().pt_1().flex_1().gap_2().child(head);
        if let Some(err) = &self.board.error {
            outer = outer.child(
                div()
                    .text_color(p.error.gpui())
                    .child(format!("工作台读取失败 · {err}    R 重试")),
            );
        }
        if narrow {
            outer =
                outer
                    .px_2()
                    .child(row().flex_none().children(LANES.iter().enumerate().map(
                        |(i, name)| {
                            row()
                                .id(ElementId::named_usize("lane", i))
                                .flex_1()
                                .cursor_pointer()
                                .justify_center()
                                .rounded_md()
                                .h(px(32.))
                                .bg(if lane == i {
                                    rgb(colors().hover)
                                } else {
                                    rgb(colors().panel)
                                })
                                .text_color(self.lane_color(i))
                                .child(format!("{name}  {}", self.board.len(i)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.locate(Location::Board(i, app.board.slot(i, 0)), cx);
                                }))
                        },
                    )));
        }
        let mut lanes = row().flex_1().min_h_0().gap_3();
        for i in 0..3 {
            if !narrow || lane == i {
                lanes = lanes.child(self.lane(i, lane == i, narrow, cx))
            }
        }
        outer = outer.child(lanes);
        let mut selection = row().h(px(43.)).flex_none().gap_2();
        if let Some(item) = self.selected_summary() {
            let closed = matches!(
                item.status,
                WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
            );
            selection = selection.child(title(item.title.clone()).text_size(px(14.)).flex_1());
            if !small {
                if item.blocked {
                    selection = selection.child(self.muted("需先完成前置工作"));
                }
                selection =
                    selection.child(button("board-graph", "关系图", Graph).bg(rgb(colors().card)));
            }
            if closed {
                selection = selection
                    .child(button("board-reopen", "重开  O", Reopen).bg(rgb(colors().card)));
            } else {
                if !small
                    && (self.selected_span().is_some()
                        || self.review_row().is_some_and(|r| r.previous.is_some()))
                {
                    selection = selection
                        .child(button("carry", "移动  M", MoveBlock).bg(rgb(colors().card)));
                }
                selection = selection.child(
                    button("board-schedule", "排期  S", ScheduleBlock).bg(rgb(colors().card)),
                );
                if !item.blocked {
                    selection = selection.child(
                        button("board-done", "完成  X", Done)
                            .text_color(p.success.gpui())
                            .bg(p.success.gpui_alpha(0.1)),
                    );
                }
            }
        } else {
            selection = selection.child(
                self.muted(
                    self.detail_error
                        .as_deref()
                        .unwrap_or("选择工作项后可调整时间、检查依赖或起草计划"),
                )
                .flex_1(),
            );
        }
        outer = outer.child(selection);

        let mut shelf = row()
            .flex_none()
            .h(px(62.))
            .rounded_lg()
            .px_3()
            .bg(p.accent.gpui_alpha(0.08));
        if let Some(err) = &self.board.plans_error {
            shelf = shelf.child(
                self.muted(format!("计划读取失败 · {err}"))
                    .text_color(p.error.gpui())
                    .flex_1(),
            );
        } else {
            let drafts = self
                .board
                .plans
                .iter()
                .filter(|s| s.status == PlanStatus::Draft)
                .count();
            let (top, hint) = match self.board.plans.first() {
                Some(s) => {
                    let state = match s.status {
                        PlanStatus::Draft => "待审阅",
                        PlanStatus::Applied => "已提交",
                        PlanStatus::Undone => "已撤回",
                    };
                    (
                        format!("{}  ·  {state}   {}/{} 项", s.source, s.selected, s.total),
                        match s.status {
                            PlanStatus::Draft => {
                                format!("共 {drafts} 份待审阅草稿    ·    可调整或跳过部分变更")
                            }
                            PlanStatus::Applied => format!(
                                "打开计划可核对并撤回整批变更    ·    另有 {drafts} 份待审阅草稿"
                            ),
                            PlanStatus::Undone => {
                                format!("已恢复原安排    ·    另有 {drafts} 份待审阅草稿")
                            }
                        },
                    )
                }
                None => (
                    "还没有计划".into(),
                    "可从选中的工作开始，或由 Agent 起草".into(),
                ),
            };
            let mut label = column()
                .flex_1()
                .child(title(top).text_size(px(14.)).text_color(p.accent.gpui()));
            if !small {
                label = label.child(self.muted(hint));
            }
            shelf = shelf.child(label);
        }
        shelf = shelf
            .child(button("new-plan", "起草  Z", PlanNew).bg(rgb(colors().card)))
            .child(
                button("plan-preview", "计划  P", PlanOpen)
                    .bg(p.accent.gpui())
                    .text_color(rgb(colors().bg))
                    .font_weight(FontWeight::SEMIBOLD),
            );
        outer.child(shelf)
    }
}
