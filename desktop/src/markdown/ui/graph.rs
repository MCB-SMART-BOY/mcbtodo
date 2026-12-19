//! Only the selected item's direct neighborhood. Each side is independently
//! scrollable, so a large fan-in never pushes the current item off screen.
use super::*;
use gpui_kit::{PathBuilder, canvas, point};

const STEP: f32 = 118.;

impl WorkspaceApp {
    fn block_label(&self, id: Id) -> String {
        let selected = self
            .history
            .iter()
            .rev()
            .find_map(|(_, location)| match location {
                Location::Day(Some(key)) | Location::Board(2, Some(key))
                    if location.id() == Some(id) =>
                {
                    self.rows()
                        .iter()
                        .map(|&i| &self.cache.calendar()[i])
                        .find(|row| row.kind == CalendarKind::TimeBlock && Slot::from(*row) == *key)
                }
                _ => None,
            });
        if let Some(row) = selected.or_else(|| {
            self.schedule
                .blocks
                .get(&id)
                .map(|&i| &self.cache.calendar()[i])
        }) && let Occurrence::Span(Span::DateTimeSpan(span)) = row.occurrence
        {
            if span.start().with_timezone(&self.timezone).date_naive()
                != span.end().with_timezone(&self.timezone).date_naive()
            {
                return time_text(row, self.timezone);
            }
            return format!(
                "{}   {}",
                span.start().with_timezone(&self.timezone).format("%m-%d"),
                time_text(row, self.timezone)
            );
        }
        "本期未排时间块".into()
    }

    fn edge_row(&self, side: usize, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let d = self.details.as_ref().unwrap();
        let item = if side == 0 {
            &d.prerequisites[index]
        } else {
            &d.dependents[index]
        };
        let id = item.id;
        let focused = matches!(self.location,Location::Graph{edge:Some(current),..} if current==id);
        let (status, color) = self.status(item);
        let mut top = row().child(chip(status, color));
        if item.blocked {
            top = top.child(chip("受阻", p.warning.gpui()));
        }
        top = top.child(div().flex_1()).child(
            mono(abbreviated(id))
                .text_size(px(12.))
                .text_color(p.muted.gpui()),
        );
        let block = if self.schedule.blocks.contains_key(&id) {
            p.muted.gpui()
        } else {
            p.warning.gpui()
        };
        let card = column()
            .id(ElementId::named_usize(
                if side == 0 { "prereq" } else { "dependent" },
                index,
            ))
            .justify_center()
            .px_4()
            .h(px(STEP - 14.))
            .w_full()
            .gap_2()
            .rounded_lg()
            .bg(rgb(colors().card))
            .cursor_pointer()
            .border_1()
            .border_color(if focused {
                p.accent.gpui()
            } else {
                rgb(colors().border)
            })
            .hover(move |s| s.bg(rgb(colors().hover)).border_color(p.accent.gpui()))
            .child(top)
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .text_color(block)
                    .text_size(px(13.))
                    .truncate()
                    .child(self.block_label(id)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Location::Graph { edge, .. } = &mut app.location {
                    *edge = Some(id);
                    app.show_graph(id, cx);
                }
            }));
        div().h(px(STEP)).py(px(7.)).child(card).into_any_element()
    }

    fn edges(&self, side: usize, len: usize, cx: &mut Context<Self>) -> AnyElement {
        let list = column()
            .flex_1()
            .h_full()
            .justify_center()
            .overflow_hidden();
        if len == 0 {
            return list
                .child(
                    self.muted(if side == 0 {
                        "没有直接前置"
                    } else {
                        "没有直接后续"
                    })
                    .text_center(),
                )
                .into_any_element();
        }
        list.child(
            uniform_list(
                if side == 0 { "incoming" } else { "outgoing" },
                len,
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range.map(|i| app.edge_row(side, i, cx)).collect()
                }),
            )
            .h(px(STEP * len as f32))
            .max_h_full()
            .track_scroll(&self.edges_scroll[side]),
        )
        .into_any_element()
    }

    fn lines(&self, side: usize, len: usize) -> impl IntoElement + use<> {
        let scroll = self.edges_scroll[side].clone();
        let p = self.palette;
        let focus = self.index().and_then(|i| {
            let split = self.details.as_ref()?.prerequisites.len();
            if side == 0 {
                (i < split).then_some(i)
            } else {
                i.checked_sub(split)
            }
        });
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x = bounds.origin.x;
                let right = x + bounds.size.width;
                let center = x + bounds.size.width * 0.5;
                let top = bounds.origin.y;
                let bottom = top + bounds.size.height;
                let mid = top + bounds.size.height * 0.5;
                let offset = scroll.0.borrow().base_handle.offset().y;
                let y0 = mid - bounds.size.height.min(px(STEP * len as f32)) * 0.5 + offset;
                let first = (f32::from(-offset) / STEP).floor() as usize;
                let visible = (f32::from(bounds.size.height) / STEP).ceil() as usize + 1;
                for i in first..len.min(first + visible) {
                    let y = y0 + px((i as f32 + 0.5) * STEP);
                    if y < top || y > bottom {
                        continue;
                    }
                    let (from, to) = if side == 0 { (y, mid) } else { (mid, y) };
                    let selected = focus == Some(i);
                    let mut line = PathBuilder::stroke(px(if selected { 2. } else { 1.4 }));
                    line.move_to(point(x, from));
                    line.cubic_bezier_to(
                        point(right - px(3.), to),
                        point(center, from),
                        point(center, to),
                    );
                    line.move_to(point(right - px(8.), to - px(4.)));
                    line.line_to(point(right - px(2.), to));
                    line.line_to(point(right - px(8.), to + px(4.)));
                    if let Ok(path) = line.build() {
                        window.paint_path(
                            path,
                            if selected {
                                p.accent.gpui()
                            } else {
                                p.muted.gpui_alpha(0.62)
                            },
                        );
                    }
                }
            },
        )
        .w(px(60.))
        .flex_none()
        .h_full()
    }

    pub(super) fn graph(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut pane = column().flex_1().overflow_hidden();
        let Some(d) = self.details.as_ref() else {
            return pane
                .items_center()
                .justify_center()
                .gap_5()
                .child(
                    self.detail_error
                        .clone()
                        .unwrap_or_else(|| "正在读取工作项依赖…".into()),
                )
                .child(button("graph-back", "返回  Esc", Back).bg(rgb(colors().card)))
                .into_any_element();
        };
        let n = d.prerequisites.len();
        let m = d.dependents.len();
        let mut head = row()
            .h(px(69.))
            .flex_none()
            .px_5()
            .child(title("工作依赖"))
            .child(self.muted(format!("   {}  /  {}", d.item.project, d.item.task)))
            .child(div().flex_1());
        if !compact {
            let start = self.grid_start();
            let end = start + chrono::Duration::days(41);
            head = head.child(self.muted(format!(
                "排期范围   {}  –  {}",
                start.format("%Y-%m-%d"),
                end.format("%Y-%m-%d")
            )));
        }
        head = head.child(button("due-current", "截止  D", Due).bg(rgb(colors().card)));
        if matches!(
            d.item.status,
            WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
        ) {
            head = head.child(button("reopen", "重开  O", Reopen).bg(rgb(colors().card)));
        } else {
            head = head.child(button("link", "＋ 前置  B", Link).bg(rgb(colors().card)));
            if n > 0 {
                head = head.child(button("unlink", "移除前置", Unlink).bg(rgb(colors().card)));
            }
            head = head
                .child(button("schedule-current", "安排  S", ScheduleBlock).bg(rgb(colors().card)));
            if !d.item.blocked {
                head = head.child(
                    button("done-current", "完成  X", Done)
                        .bg(p.success.gpui_alpha(0.14))
                        .text_color(p.success.gpui()),
                );
            }
        }
        let mut band = row()
            .h(px(48.))
            .flex_none()
            .bg(rgb(colors().panel))
            .px_5()
            .gap_3()
            .border_t_1()
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(self.muted(format!("前置   {n}")))
            .child(self.muted("→"))
            .child(
                div()
                    .text_color(p.accent.gpui())
                    .truncate()
                    .child(d.item.title.clone()),
            )
            .child(self.muted("→"))
            .child(self.muted(format!("后续   {m}")))
            .child(div().flex_1());
        if n != 0 {
            band = band.child(chip(
                format!("前置已完成  {} / {n}", n - d.blockers()),
                if d.blockers() > 0 {
                    p.warning.gpui()
                } else {
                    p.success.gpui()
                },
            ));
        }
        if compact {
            let (state, color) = self.status(&d.item);
            band = band.child(chip(state, color));
        }
        pane = pane.child(head).child(band);
        let mut body = row().flex_1().overflow_hidden().gap_0().px_6().py_3();
        if compact {
            pane = pane.child(
                row()
                    .px_5()
                    .pt_3()
                    .child(self.muted("直接前置").flex_1())
                    .child(self.muted("直接后续").flex_1()),
            );
            body = body
                .gap_3()
                .child(self.edges(0, n, cx))
                .child(self.edges(1, m, cx));
        } else {
            let current = column()
                .w(px(318.))
                .flex_none()
                .gap_3()
                .rounded_lg()
                .bg(p.accent.gpui_alpha(0.14))
                .border_2()
                .border_color(p.accent.gpui())
                .p_5()
                .child(self.summary(d))
                .child(
                    self.muted(self.block_label(d.item.id))
                        .text_color(p.accent.gpui()),
                );
            body = body
                .child(self.edges(0, n, cx))
                .child(self.lines(0, n))
                .child(current)
                .child(self.lines(1, m))
                .child(self.edges(1, m, cx));
        }
        let mut foot = row()
            .flex_none()
            .bg(rgb(colors().panel))
            .px_5()
            .h(px(60.))
            .border_t_1()
            .border_color(rgb(colors().border));
        if let Some(item) = d.prerequisites.first()
            && d.blockers() > 0
        {
            foot = foot
                .child(div().text_color(p.warning.gpui()).truncate().child(format!(
                    "尚有 {} 项前置未完成，按 gd 查看「{}」",
                    d.blockers(),
                    item.title
                )))
                .child(div().flex_1())
                .child(
                    button("first", "查看首项    gd", Prerequisite)
                        .bg(p.warning.gpui_alpha(0.12))
                        .text_color(p.warning.gpui()),
                );
        } else {
            foot = foot.child(self.muted("前置条件已满足"));
            if m != 0 {
                foot = foot.child(div().flex_1()).child(
                    button("first-child", "跳到后续    gr", Dependent).text_color(p.accent.gpui()),
                );
            }
        }
        pane.child(body).child(foot).into_any_element()
    }
}
