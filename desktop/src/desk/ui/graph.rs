//! Show the selected component of the visible DAG. Keep all layout and
//! selection local to the window; never ask for hidden prerequisites.
use super::canvas::camera::Frame;
use super::*;
use agenda::{time_label, waiting};
use gpui_kit::{PathBuilder, canvas, point};
use std::collections::{HashSet, VecDeque};

const LIMIT: usize = 32;
pub(super) const HEIGHT: f32 = 106.;

pub(super) struct Layers {
    pub levels: Vec<Vec<usize>>,
    pub local: bool,
}
fn order(r: &Row) -> (bool, Option<chrono::DateTime<chrono::Utc>>, Id) {
    let start = r.item.block.map(|b| b.start);
    (start.is_none(), start, r.item.id)
}

pub(super) fn layers(rows: &[Row], focus: &Row, width: f32, stable: bool) -> Layers {
    let sort = |items: &mut [usize]| {
        if stable {
            items.sort_by_key(|&i| rows[i].item.id);
        } else {
            items.sort_by_key(|&i| order(&rows[i]));
        }
    };
    let index: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.item.id, i))
        .collect();
    let here = index[&focus.item.id];
    // On a narrow screen show a vertical slice. On a very large graph,
    // bound the drawing, leaving every neighbour in the scrollable inspector.
    let nearby = || {
        let cap = if width < 530. {
            if width < 355. { 1 } else { 2 }
        } else {
            4
        };
        let side = |ids: &[Id]| {
            let mut found: Vec<_> = ids
                .iter()
                .filter_map(|id| index.get(id).copied())
                .take(cap)
                .collect();
            sort(&mut found);
            found
        };
        let mut levels = vec![side(&focus.requires), vec![here], side(&focus.dependents)];
        levels.retain(|v| !v.is_empty());
        Layers {
            levels,
            local: true,
        }
    };
    if width < 530. {
        return nearby();
    }
    let mut component = HashSet::from([here]);
    let mut queue = VecDeque::from([here]);
    while let Some(i) = queue.pop_front() {
        for id in rows[i].requires.iter().chain(&rows[i].dependents) {
            if let Some(&n) = index.get(id)
                && component.insert(n)
            {
                if component.len() > LIMIT {
                    return nearby();
                }
                queue.push_back(n);
            }
        }
    }
    let mut levels = Vec::new();
    let mut pending = component;
    while !pending.is_empty() {
        let mut next: Vec<_> = pending
            .iter()
            .copied()
            .filter(|&i| {
                rows[i]
                    .requires
                    .iter()
                    .all(|id| index.get(id).is_none_or(|j| !pending.contains(j)))
            })
            .collect();
        if next.is_empty() || next.len() > 6 || (levels.len() + 1) as f32 * 168. > width {
            return nearby();
        }
        sort(&mut next);
        for i in &next {
            pending.remove(i);
        }
        levels.push(next);
    }
    Layers {
        levels,
        local: false,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Node {
    pub index: usize,
    pub x: f32,
    pub y: f32,
}
pub(super) struct Layout {
    pub nodes: Vec<Node>,
    pub card: f32,
    pub width: f32,
    pub height: f32,
    pub vertical: bool,
}
impl Layout {
    fn new(levels: &[Vec<usize>], width: f32) -> Self {
        let vertical = width < 530.;
        let count = levels.len() as f32;
        let breadth = levels.iter().map(Vec::len).max().unwrap_or(1) as f32;
        let horizontal = if vertical { breadth } else { count };
        let gap = if vertical {
            16.
        } else {
            (width / horizontal * 0.245).clamp(28., 55.)
        };
        let card = ((width - 22. + gap) / horizontal - gap).clamp(108., 171.);
        let step = card + gap;
        let pitch = if vertical {
            148.
        } else if breadth <= 2. {
            246.
        } else {
            138.
        };
        let mut nodes = vec![];
        for (lane, items) in levels.iter().enumerate() {
            for (row, &index) in items.iter().enumerate() {
                let a = lane as f32;
                let b = row as f32 + (breadth - items.len() as f32) / 2.;
                let (x, y) = if vertical {
                    (b * step, a * pitch)
                } else {
                    (a * step, b * pitch)
                };
                nodes.push(Node { index, x, y });
            }
        }
        Self {
            nodes,
            card,
            width: step * horizontal - gap,
            height: HEIGHT + pitch * (if vertical { count } else { breadth } - 1.),
            vertical,
        }
    }
}

pub(super) fn links(
    layout: &Layout,
    rows: &[Row],
    selected: Id,
    local: bool,
    regions: bool,
    z: f32,
) -> impl IntoElement + use<> {
    let mut edges = vec![];
    let positions: HashMap<_, _> = layout
        .nodes
        .iter()
        .map(|&node| (rows[node.index].item.id, node))
        .collect();
    for &to in &layout.nodes {
        let r = &rows[to.index];
        // The local view is a star. A link between two neighbours can span
        // omitted levels and would suggest a false direction in this layout.
        for id in &r.requires {
            let active = *id == selected || r.item.id == selected;
            if (!local || active)
                && let Some(&from) = positions.get(id)
            {
                edges.push((from, to, active));
            }
        }
    }
    edges.sort_by_key(|edge| edge.2);
    let Layout {
        vertical,
        card,
        width,
        height,
        ..
    } = *layout;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let left = bounds.origin.x + (bounds.size.width - px(width * z)) * 0.5;
            let top = bounds.origin.y + (bounds.size.height - px(height * z)) * 0.5;
            let at = |x: f32, y: f32| {
                if vertical {
                    point(left + px(y * z), top + px(x * z))
                } else {
                    point(left + px(x * z), top + px(y * z))
                }
            };
            let center = |n: Node| {
                if vertical {
                    (n.y + HEIGHT / 2., n.x + card / 2.)
                } else {
                    (n.x + card / 2., n.y + HEIGHT / 2.)
                }
            };
            let half = if vertical { HEIGHT / 2. } else { card / 2. };
            for (from, to, active) in edges {
                let (x, y) = center(from);
                let (ex, ey) = center(to);
                let (x, ex) = (x + half, ex - half - 1.);
                let color = if active && regions {
                    colors().jade
                } else if active {
                    colors().blue
                } else {
                    colors().muted
                };
                let mid = (x + ex) / 2.;
                let mut line = PathBuilder::stroke(px(if active { 2.2 * z } else { 1.55 * z }));
                let skip = ex - x > card && !vertical;
                let (y, ey) = if regions && skip {
                    (y - 19., ey - 19.)
                } else {
                    (y, ey)
                };
                let folded = regions && !vertical && from.x == to.x;
                let mut arrow = PathBuilder::fill();
                if folded {
                    let cx = from.x + card / 2.;
                    let end = to.y - 1.;
                    line.move_to(at(cx, from.y + HEIGHT));
                    line.line_to(at(cx, end));
                    arrow.move_to(at(cx, end));
                    arrow.line_to(at(cx - 5., end - 7.));
                    arrow.line_to(at(cx + 5., end - 7.));
                } else {
                    line.move_to(at(x, y));
                    arrow.move_to(at(ex, ey));
                    arrow.line_to(at(ex - 7., ey - 5.));
                    arrow.line_to(at(ex - 7., ey + 5.));
                    if skip {
                        // Route an edge that skips a level above the intermediate cards.
                        let lane = if regions { -29. } else { -13. };
                        line.cubic_bezier_to(at(x + 15., lane), at(x + 12., y), at(x + 3., lane));
                        line.line_to(at(ex - 15., lane));
                        line.cubic_bezier_to(at(ex - 5., ey), at(ex - 4., lane), at(ex - 16., ey));
                    } else if regions && (ey - y).abs() > 86. && !vertical {
                        // Run through the empty gutter beside one card instead of
                        // tracing a membership border through the row gap.
                        let lane = x + 16.;
                        line.cubic_bezier_to(
                            at(lane, y + (ey - y).signum() * 15.),
                            at(lane, y),
                            at(lane, y),
                        );
                        line.line_to(at(lane, ey - (ey - y).signum() * 15.));
                        line.cubic_bezier_to(at(ex - 5., ey), at(lane, ey), at(lane, ey));
                    } else {
                        line.cubic_bezier_to(at(ex - 5., ey), at(mid, y), at(mid, ey));
                    }
                }
                if let Ok(p) = line.build() {
                    window.paint_path(p, rgb(color));
                }
                arrow.close();
                if let Ok(p) = arrow.build() {
                    window.paint_path(p, rgb(color));
                }
            }
        },
    )
    .absolute()
    .size_full()
}
impl Workbench {
    pub(super) fn graph(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let rows = &self.shown.view.rows;
        let Some(focus) = self.selected() else {
            return column()
                .flex_1()
                .justify_center()
                .items_center()
                .gap_3()
                .child(icon(Icon::Graph, colors().muted))
                .child(title("尚未选择工作项"))
                .child(caption("请在工作项列表中选择一项，查看前置和后续。"));
        };
        let selected = focus.item.id;
        let layers = layers(rows, focus, width, false);
        let layout = Layout::new(&layers.levels, width);
        let frame = Frame::new(self, &layout, selected, false);
        let z = frame.scale();
        let mut timeline: Vec<_> = layout.nodes.iter().map(|n| &rows[n.index]).collect();
        timeline.sort_by_key(|r| order(r));
        let blocked = timeline
            .iter()
            .filter(|r| r.item.status.is_active() && !r.ready)
            .count();
        let unscheduled = timeline.iter().filter(|r| r.item.block.is_none()).count();
        let outside = focus.outside_blockers.unwrap_or_default();
        let total = focus.requires.len() + outside;
        let done = total.saturating_sub(waiting(focus));
        let note = if outside > 0 {
            format!("另有 {outside} 项范围外前置")
        } else if total > 0 {
            format!("前置已完成   {done} / {total}")
        } else if focus.dependents.is_empty() {
            "暂无关联工作".into()
        } else {
            "没有前置工作".into()
        };
        let mut info = row()
            .h(px(50.))
            .px_5()
            .gap_3()
            .flex_none()
            .bg(rgb(colors().panel))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(caption(if layout.vertical {
                "前置  ↓  后续"
            } else {
                "前置   →   后续"
            }))
            .child(div().h(px(16.)).w(px(1.)).bg(rgb(colors().border)))
            .child(caption(note).truncate().flex_1());
        if layers.local && width >= 590. {
            let visible = timeline.len() - 1;
            let count = focus.requires.len() + focus.dependents.len();
            if visible < count {
                info = info.child(
                    caption(format!("直接关联 {visible}/{count}")).text_color(rgb(colors().amber)),
                );
            } else {
                info = info.child(caption("直接关联"));
            }
        }
        if width >= 850. {
            info = info.child(caption(format!(
                "{blocked} 项受阻     ·     {unscheduled} 项未排期"
            )));
        }
        if width >= 570. {
            info = info.child(frame.controls(cx));
        } else {
            info = column().flex_none().child(info).child(
                row()
                    .justify_center()
                    .h(px(38.))
                    .bg(rgb(colors().panel))
                    .child(frame.controls(cx)),
            );
        }
        let mut cards = div()
            .relative()
            .flex_none()
            .w(px(layout.width * z))
            .h(px(layout.height * z))
            .child(links(&layout, rows, selected, layers.local, false, z));
        let mut strip = row()
            .id("graph-order")
            .overflow_x_scroll()
            .gap_3()
            .min_w_0()
            .flex_none()
            .h(px(58.));
        for r in timeline {
            let id = r.item.id;
            let here = id == selected;
            let tint = if here {
                colors().blue
            } else if r.item.block.is_none() {
                colors().amber
            } else {
                colors().border
            };
            let label = r.item.block.map_or_else(
                || "未排期".to_owned(),
                |b| {
                    b.start
                        .with_timezone(&self.shown.zone)
                        .format("%m-%d  %R")
                        .to_string()
                },
            );
            strip = strip.child(
                column()
                    .id(format!("graph-order-{id}"))
                    .cursor_pointer()
                    .w(px(157.))
                    .h(px(56.))
                    .px_2()
                    .justify_center()
                    .gap_1()
                    .flex_none()
                    .border_l_2()
                    .border_color(rgb(tint))
                    .bg(rgb(if here {
                        colors().select
                    } else {
                        colors().panel
                    }))
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(mono(label).text_size(px(12.)).text_color(rgb(
                        if tint == colors().border {
                            colors().muted
                        } else {
                            tint
                        },
                    )))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .child(r.item.title.clone()),
                    )
                    .on_click(cx.listener(move |app, _, w, cx| app.follow(id, w, cx))),
            );
        }
        for node in &layout.nodes {
            let r = &rows[node.index];
            let id = r.item.id;
            let here = id == selected;
            let (name, ink) = inspect::status(r);
            let date = r.item.block.map_or_else(
                || "未排期".into(),
                |b| {
                    let day = b.start.with_timezone(&self.shown.zone);
                    if layout.card >= 154. {
                        format!("{}  {}", day.format("%m-%d"), time_label(&self.shown, b))
                    } else {
                        day.format("%m-%d %R").to_string()
                    }
                },
            );
            let label = if r.item.status.is_active() && !r.ready {
                "受阻"
            } else {
                name
            };
            let mut head = row().gap(px(4. * z)).child(
                caption(label)
                    .text_size(px(13. * z))
                    .text_color(rgb(ink))
                    .flex_1(),
            );
            if let Some(i) = self.nav.marked.iter().position(|v| *v == id) {
                head = head.child(
                    mono(format!("{}", i + 1))
                        .text_size(px(12. * z))
                        .text_color(rgb(colors().violet)),
                );
            }
            let card = column()
                .id(format!("graph-node-{id}"))
                .absolute()
                .left(px(node.x * z))
                .top(px(node.y * z))
                .w(px(layout.card * z))
                .h(px(HEIGHT * z))
                .line_height(px(18. * z))
                .overflow_hidden()
                .justify_between()
                .p(px(12. * z))
                .rounded(px(11. * z))
                .border(px(if here { 2. * z } else { z }))
                .border_color(rgb(if here { colors().blue } else { colors().border }))
                .bg(rgb(if here { colors().select } else { colors().card }))
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(colors().sky)))
                .child(head)
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15. * z))
                        .child(r.item.title.clone()),
                )
                .child(mono(date).text_size(px(12. * z)).text_color(rgb(
                    if r.item.block.is_some() {
                        colors().muted
                    } else {
                        colors().amber
                    },
                )))
                .on_click(cx.listener(move |app, _, w, cx| app.follow(id, w, cx)));
            cards = cards.child(card);
        }
        let plane = frame.viewport(self, cards, cx);
        column()
            .flex_1()
            .overflow_hidden()
            .child(info)
            .child(plane)
            .child(
                column()
                    .flex_none()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(colors().border))
                    .bg(rgb(colors().panel))
                    .child(
                        caption("计划顺序 · 拖动平移 · Ctrl + 滚轮缩放")
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(strip),
            )
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use mcbtodo_client::model::workspace::WorkItem;

    pub(in crate::desk::ui) fn fixture(size: usize, pairs: &[(usize, usize)]) -> Vec<Row> {
        let id = |i: usize| Id::from_u128(i as u128 + 1);
        let mut rows: Vec<_> = (0..size)
            .map(|i| Row {
                item: WorkItem {
                    id: id(i),
                    home: Id::nil(),
                    rev: 1,
                    title: i.to_string(),
                    status: Default::default(),
                    inbox: false,
                    due: None,
                    block: None,
                },
                requires: vec![],
                dependents: vec![],
                blocked_by: vec![],
                outside_blockers: None,
                ready: true,
                today: false,
                overdue: false,
                yesterday: false,
                unscheduled: true,
            })
            .collect();
        for &(source, sink) in pairs {
            rows[source].dependents.push(id(sink));
            rows[sink].requires.push(id(source));
            rows[sink].ready = false;
        }
        rows
    }

    #[test]
    fn fork_join_stays_in_place_when_selected_from_either_end() {
        let rows = fixture(7, &[(0, 2), (0, 1), (1, 3), (2, 3), (3, 4), (4, 5)]);
        for index in 0..6 {
            let view = layers(&rows, &rows[index], 1148., false);
            assert!(!view.local);
            assert_eq!(
                view.levels,
                vec![vec![0], vec![1, 2], vec![3], vec![4], vec![5]]
            );
            let layout = Layout::new(&view.levels, 1148.);
            assert!(layout.width <= 1148.);
            assert!(
                layout
                    .nodes
                    .iter()
                    .all(|n| n.x + layout.card <= layout.width && n.y + HEIGHT <= layout.height)
            );
        }
        let compact = layers(&rows, &rows[3], 440., false);
        assert_eq!(compact.levels, vec![vec![1, 2], vec![3], vec![4]]);
        let layout = Layout::new(&compact.levels, 440.);
        assert!(layout.vertical && layout.width <= 440.);
        assert!(layout.nodes[2].y > layout.nodes[0].y + HEIGHT);
    }

    #[test]
    fn high_fan_in_is_bounded_without_dropping_focus() {
        let rows = fixture(101, &(0..100).map(|i| (i, 100)).collect::<Vec<_>>());
        let view = layers(&rows, &rows[100], 1148., false);
        assert!(view.local);
        assert_eq!(view.levels[0].len(), 4);
        assert_eq!(view.levels[1], vec![100]);
    }
}
