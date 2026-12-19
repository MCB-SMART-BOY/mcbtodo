//! Three columns favour exclusive A, overlap, and exclusive B. Slot choice
//! uses the original day. A trial changes outlines and never moves a card.
use super::*;
use gpui_kit::{PathBuilder, canvas, point, relative};
use sets::{MARK, bits, group_inks};
pub(super) fn slots(e: &Environment, t: &[BTreeSet<Id>; 4]) -> Vec<Option<Id>> {
    let mut groups: [Vec<Id>; 3] = Default::default();
    for id in t[..3].iter().flatten().copied().collect::<BTreeSet<_>>() {
        let side = match (t[0].contains(&id), e.today.contains(&id)) {
            (true, true) => 1,
            (false, true) => 2,
            (true, false) => 0,
            _ => 1,
        };
        groups[side].push(id);
    }
    for g in &mut groups {
        g.sort_by_key(|id| {
            let at = e
                .items
                .iter()
                .find(|i| i.id == *id)
                .and_then(|i| i.block.map(|b| b.start));
            (t[2].contains(id), at.is_none(), at)
        });
    }
    let rows = groups.iter().map(Vec::len).max().unwrap_or_default();
    let mut slots = Vec::new();
    for i in 0..rows {
        for g in &groups {
            slots.push(g.get(i).copied());
        }
    }
    slots
}
// Emit only exterior edges. At each corner the diagonal neighbour
// distinguishes concave bends from convex and disjoint corners.
fn outline_cells(
    cells: &[u8],
    columns: usize,
    mask: u8,
    cell: [f32; 2],
    pad: f32,
) -> Vec<[(f32, f32); 2]> {
    let has = |x: i32, y: i32| {
        (0..columns as i32).contains(&x)
            && y >= 0
            && cells
                .get(columns * y as usize + x as usize)
                .is_some_and(|b| b & mask != 0)
    };
    let mut edges = vec![];
    let [w, h] = cell;
    for i in 0..cells.len() {
        let (x, y) = ((i % columns) as i32, (i / columns) as i32);
        if !has(x, y) {
            continue;
        }
        for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            if has(x + dx, y + dy) {
                continue;
            }
            let end = |dir: i32| {
                let (sx, sy) = (-dy * dir, dx * dir);
                let inset = if !has(x + sx, y + sy) {
                    pad
                } else if has(x + sx + dx, y + sy + dy) {
                    -pad
                } else {
                    0.
                };
                (
                    (x as f32 + 0.5) * w
                        + dx as f32 * (w / 2. - pad)
                        + sx as f32 * (w / 2. - inset),
                    (y as f32 + 0.5) * h
                        + dy as f32 * (h / 2. - pad)
                        + sy as f32 * (h / 2. - inset),
                )
            };
            edges.push([end(-1), end(1)]);
        }
    }
    edges
}
pub(in crate::desk::ui) fn outlines(
    inks: Vec<u8>,
    cols: usize,
    h: f32,
    scale: f32,
    order: [usize; 3],
    hues: [u32; 3],
) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| {},
        move |b, _, w, _| {
            let cw = b.size.width.to_f64() as f32 / cols as f32;
            let pt = |(x, y)| point(b.origin.x + px(x), b.origin.y + px(y));
            for (rank, n) in order.into_iter().enumerate() {
                if !inks.iter().any(|m| m & (1 << n) != 0) {
                    continue;
                }
                let pad = (4. + rank as f32 * 9.) * scale;
                let mut fill = PathBuilder::fill();
                for (i, mask) in inks.iter().enumerate() {
                    if mask & (1 << n) == 0 {
                        continue;
                    }
                    let x = (i % cols) as f32 * cw;
                    let y = (i / cols) as f32 * h;
                    let same = |i: usize| inks.get(i).is_some_and(|m| m & (1 << n) != 0);
                    let l = x + if i % cols == 0 || !same(i - 1) {
                        pad
                    } else {
                        0.
                    };
                    let r = x + cw
                        - if i % cols == cols - 1 || !same(i + 1) {
                            pad
                        } else {
                            0.
                        };
                    let top = y + if i < cols || !same(i - cols) { pad } else { 0. };
                    let bot = y + h - if !same(i + cols) { pad } else { 0. };
                    fill.move_to(pt((l, top)));
                    fill.line_to(pt((r, top)));
                    fill.line_to(pt((r, bot)));
                    fill.line_to(pt((l, bot)));
                    fill.close();
                }
                if let Ok(p) = fill.build() {
                    let mut ink = rgb(hues[n]);
                    ink.a = 0.055;
                    w.paint_path(p, ink);
                }
                let mut path = PathBuilder::stroke(px(1.6 * scale));
                for [start, end] in outline_cells(&inks, cols, 1 << n, [cw, h], pad) {
                    path.move_to(pt(start));
                    path.line_to(pt(end));
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, rgb(hues[n]));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

pub(super) fn tag(id: Id) -> String {
    let key = id.to_string();
    let prefix = &key[..8];
    if prefix.starts_with("000000") && prefix != "00000000" {
        prefix.trim_start_matches('0').into()
    } else {
        prefix.into()
    }
}
impl Workbench {
    pub(super) fn boundary(
        &self,
        e: &Environment,
        t: &[BTreeSet<Id>; 4],
        result: &BTreeSet<Id>,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let slots = slots(e, t);
        if slots.is_empty() {
            return column()
                .flex_1()
                .justify_center()
                .items_center()
                .child(caption("还没有直接成员。打开工作环境，收录已有工作。"));
        }
        let masks: Vec<_> = slots
            .iter()
            .map(|id| id.map_or(0, |i| bits(t, i)))
            .collect();
        let rows = slots.len() / 3;
        let h = ((height - 266.) / rows as f32).max(136.);
        let mut layer = div().relative().flex_none().w_full().h(px(h * rows as f32));
        let mut order = [0, 1, 2];
        order.sort_by_key(|&i| std::cmp::Reverse(t[i].len()));
        layer = layer.child(outlines(
            masks.clone(),
            3,
            h,
            1.,
            order,
            [group_inks()[0], group_inks()[1], group_inks()[2]],
        ));
        for (i, id) in slots.into_iter().enumerate() {
            let Some(id) = id else { continue };
            let trial = self.room.sets.trial == Some(id);
            let selected = self.room.sets.selected == Some(id);
            let hit = result.contains(&id);
            let mut marks =
                row()
                    .gap_1p5()
                    .child(mono(format!("#{}", tag(id))).text_color(rgb(if hit {
                        colors().blue
                    } else {
                        colors().muted
                    })));
            for (n, mark) in MARK.into_iter().take(3).enumerate() {
                if masks[i] & (1 << n) != 0 {
                    marks = marks.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(group_inks()[n]))
                            .child(mark),
                    );
                }
            }
            let mut card = column()
                .flex_1()
                .gap_1()
                .p_3()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(colors().hover)))
                .child(marks)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(17.))
                        .truncate()
                        .child(directory::label(e, id)),
                )
                .child(if trial {
                    caption("今天  ·  试排").text_color(rgb(colors().amber))
                } else {
                    caption(sets::moment(&self.shown, e, id))
                });
            if hit {
                card = card.bg(rgb(colors().green_fill));
            }
            if selected || hit {
                card = card.border_1().border_color(rgb(if trial {
                    colors().amber
                } else if selected {
                    colors().text
                } else {
                    colors().blue
                }));
            }
            let mut slot = row()
                .absolute()
                .left(relative((i % 3) as f32 / 3.))
                .w(relative(1. / 3.))
                .top(px(h * (i / 3) as f32))
                .h(px(h))
                .px(px(32.))
                .justify_center()
                .child(card.id(("slot", i)).on_click(cx.listener(
                    move |a, event: &gpui_kit::ClickEvent, w, cx| {
                        a.pick_member(id, cx);
                        if event.click_count() == 2 {
                            a.scope_key("enter", w, cx);
                        }
                    },
                )));
            for (rank, &n) in order.iter().enumerate() {
                if masks.iter().position(|m| m & (1 << n) != 0) == Some(i) {
                    slot = slot.child(
                        div()
                            .absolute()
                            .top(px(rank as f32 * 10.))
                            .left(px(34. + rank as f32 * 36.))
                            .bg(rgb(group_inks()[n]))
                            .text_color(rgb(colors().bg))
                            .px_2()
                            .text_size(px(12.))
                            .child(["A", "B", "C"][n]),
                    );
                }
            }
            layer = layer.child(slot);
        }
        column().flex_1().child(
            column()
                .id("boundaries")
                .flex_1()
                .overflow_y_scroll()
                .child(layer),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_three_by_three_occupancy_has_closed_correct_outlines() {
        for mask in 0..512 {
            let cells = (0..9).map(|i| ((mask >> i) & 1) as u8).collect::<Vec<_>>();
            let edges = outline_cells(&cells, 3, 1, [80., 60.], 4.);
            for [a, _] in &edges {
                assert!(edges.iter().any(|[_, end]| end == a));
            }
            for (i, &occupied) in cells.iter().enumerate() {
                let x = 40. + (i % 3) as f32 * 80.;
                let y = 30. + (i / 3) as f32 * 60.;
                let count = edges
                    .iter()
                    .filter(|[(u, v), (_, w)]| *u > x && (*v > y) != (*w > y))
                    .count();
                assert_eq!(count % 2, occupied as usize);
            }
        }
    }
}
