//! Browse an entire visible dependency component without moving the editing
//! target. Coordinates and hit tests live only for the current projection.
use super::pointer::Hit;
use super::*;
use crate::tui::daily::escaped;
use crossterm::event::{KeyCode::*, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::Span,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Neighbors,
    List,
    Layers,
}
#[derive(Default)]
pub(super) struct Camera {
    mode: Mode,
    all: bool,
    selected: Option<Id>,
    zoom: i32,
    pan: (i32, i32),
    drag: Option<(u16, u16)>,
    extent: Cell<(i32, i32)>,
    area: Cell<Rect>,
}
impl Camera {
    fn reset(&mut self) {
        self.pan = (0, 0);
        self.drag = None;
        self.selected = None;
    }
}

fn component(ui: &Ui) -> Vec<(Id, i32)> {
    let Some(root) = ui.focus() else {
        return vec![];
    };
    let rows = &ui.desk.view.rows;
    let lookup: HashMap<_, _> = ui
        .items
        .iter()
        .map(|&idx| (rows[idx].item.id, &rows[idx]))
        .collect();
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue = VecDeque::from([root]);
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(row) = lookup.get(&id) {
            result.push((id, 0));
            for &to in row.requires.iter().chain(&row.dependents) {
                if !seen.contains(&to) {
                    queue.push_back(to);
                }
            }
        }
    }
    if ui.canvas.all {
        result.extend(
            ui.items
                .iter()
                .map(|&idx| rows[idx].item.id)
                .filter(|id| !seen.contains(id))
                .map(|id| (id, 0)),
        );
    }
    // Longest path from a visible source keeps every arrow left-to-right,
    // including shortcuts between layers. Hidden prerequisites never count.
    let mut layers: HashMap<_, _> = result.iter().map(|&(id, _)| (id, (0usize, 0i32))).collect();
    for (id, _) in &result {
        for next in &lookup[id].dependents {
            if let Some((count, _)) = layers.get_mut(next) {
                *count += 1;
            }
        }
    }
    queue.extend(
        layers
            .iter()
            .filter_map(|(&id, &(count, _))| (count == 0).then_some(id)),
    );
    while let Some(id) = queue.pop_front() {
        let depth = layers[&id].1;
        for next in &lookup[&id].dependents {
            if let Some((count, layer)) = layers.get_mut(next) {
                *layer = (*layer).max(depth + 1);
                *count -= 1;
                if *count == 0 {
                    queue.push_back(*next);
                }
            }
        }
    }
    let origin = layers.get(&root).map_or(0, |v| v.1);
    for (id, x) in &mut result {
        *x = layers[id].1 - origin;
    }
    result
}
fn list(ui: &Ui) -> Vec<(Id, i32)> {
    component(ui)
        .into_iter()
        .filter(|(id, _)| library::graph_hit(ui, *id))
        .collect()
}
fn positions(ids: &[(Id, i32)]) -> BTreeMap<Id, (i32, i32)> {
    let mut sizes = BTreeMap::new();
    for &(_, x) in ids {
        *sizes.entry(x).or_insert(0) += 1;
    }
    let mut used = BTreeMap::new();
    ids.iter()
        .map(|&(id, x)| {
            let i = used.entry(x).or_insert(0);
            let y = 2 * (*i) + 1 - sizes[&x];
            *i += 1;
            (id, (x, y))
        })
        .collect()
}
pub(super) fn preview(ui: &Ui) -> Option<Id> {
    if ui.page != Page::Graph || ui.inspect {
        return None;
    }
    if ui.canvas.mode == Mode::List {
        let rows = list(ui);
        return rows
            .iter()
            .find(|(id, _)| Some(*id) == ui.canvas.selected)
            .or_else(|| rows.first())
            .map(|&(id, _)| id);
    }
    ui.canvas.selected.filter(|id| {
        ui.items
            .iter()
            .any(|&i| ui.desk.view.rows[i].item.id == *id)
    })
}
pub(super) fn target(ui: &Ui) -> Option<Id> {
    if ui.page == Page::Graph && !ui.inspect && ui.canvas.mode == Mode::List {
        return preview(ui);
    }
    preview(ui).or_else(|| ui.focus())
}
fn focus(ui: &mut Ui, id: Id) {
    if let Some(i) = ui
        .items
        .iter()
        .position(|&i| ui.desk.view.rows[i].item.id == id)
    {
        ui.remember(ui.visit());
        ui.item_index = i;
        ui.desk.focus = Some(id);
        ui.neighbor = 0;
        ui.canvas.reset();
    }
}
pub(super) fn click(ui: &mut Ui, id: Id, double: bool) -> Action {
    let Some(row) = ui
        .desk
        .view
        .rows
        .iter()
        .find(|r| r.item.id == id && !r.item.inbox)
    else {
        return Action::Draw;
    };
    if double {
        let page = if row.item.block.is_some() {
            Page::Week
        } else {
            Page::Items
        };
        library::exit_graph(ui);
        focus(ui, id);
        return ui.open(page);
    }
    ui.canvas.selected = Some(id);
    ui.feedback = Some(format!(
        "已选 {} · Enter 设为中心 · 双击定位",
        escaped(&row.item.title)
    ));
    Action::Draw
}
pub(super) fn zoom(ui: &mut Ui, larger: bool) -> Action {
    ui.canvas.mode = Mode::Layers;
    ui.canvas.zoom = (ui.canvas.zoom + if larger { 1 } else { -1 }).clamp(-2, 3);
    ui.canvas.pan = (0, 0);
    Action::Draw
}
pub(super) fn key(ui: &mut Ui, key: KeyCode) -> Option<Action> {
    match key {
        Char('i') => {
            ui.canvas.mode = if ui.canvas.mode == Mode::List {
                Mode::Neighbors
            } else {
                Mode::List
            };
            ui.canvas.reset();
        }
        Char('V') => {
            ui.canvas.mode = if ui.canvas.mode == Mode::Layers {
                Mode::Neighbors
            } else {
                Mode::Layers
            };
            ui.canvas.reset();
        }
        Char('A') => {
            ui.canvas.all = !ui.canvas.all;
            ui.canvas.mode = Mode::List;
            ui.canvas.reset();
        }
        Char('=') => {
            ui.canvas.mode = Mode::Layers;
            ui.canvas.zoom = -2;
            ui.canvas.pan = (0, 0);
        }
        Char('o') if ui.canvas.mode == Mode::Layers => ui.canvas.pan = (0, 0),
        Enter if ui.canvas.mode == Mode::List || preview(ui).is_some() => {
            if let Some(id) = preview(ui) {
                focus(ui, id);
                ui.canvas.mode = Mode::Neighbors;
            }
        }
        Up | Down | Home | End | PageUp | PageDown | Char('j' | 'k')
            if ui.canvas.mode == Mode::List =>
        {
            let values = list(ui);
            let mut i = values
                .iter()
                .position(|&(id, _)| Some(id) == ui.canvas.selected)
                .unwrap_or_default();
            crate::tui::workbench::move_cursor(&mut i, values.len(), key);
            ui.canvas.selected = values.get(i).map(|p| p.0);
        }
        Left | Right | Up | Down | Char('h' | 'l' | 'j' | 'k')
            if ui.canvas.mode == Mode::Layers =>
        {
            let pos = positions(&component(ui));
            let selected = ui.canvas.selected.or_else(|| ui.focus())?;
            let &(x, y) = pos.get(&selected)?;
            let (hx, hy) = match key {
                Left | Char('h') => (-1, 0),
                Right | Char('l') => (1, 0),
                Up | Char('k') => (0, -1),
                _ => (0, 1),
            };
            if let Some((&id, _)) = pos
                .iter()
                .filter(|(_, p)| (p.0 - x) * hx + (p.1 - y) * hy > 0)
                .min_by_key(|(_, p)| {
                    ((p.0 - x) * hy + (p.1 - y) * hx).abs() * 3 + (p.0 - x).abs() + (p.1 - y).abs()
                })
            {
                ui.canvas.selected = Some(id);
                ui.canvas.pan = (0, 0);
            }
        }
        _ => {
            ui.canvas.selected = None;
            return None;
        }
    }
    Some(Action::Draw)
}

pub(super) fn mouse(ui: &mut Ui, m: MouseEvent, hit: Option<Hit>) -> Option<Action> {
    use MouseEventKind::*;
    match m.kind {
        Drag(MouseButton::Left) if ui.canvas.drag.is_some() => {
            let (px, py) = ui.canvas.drag.replace((m.column, m.row))?;
            ui.canvas.mode = Mode::Layers;
            let (x, y) = ui.canvas.pan;
            let (w, h) = ui.canvas.extent.get();
            ui.canvas.pan = (
                (x + i32::from(m.column) - i32::from(px)).clamp(-w, w),
                (y + i32::from(m.row) - i32::from(py)).clamp(-h, h),
            );
        }
        Up(_) if ui.canvas.drag.take().is_some() => {}
        _ if !ui.canvas.area.get().contains((m.column, m.row).into()) => return None,
        ScrollUp | ScrollDown if m.modifiers.contains(KeyModifiers::CONTROL) => {
            return Some(zoom(ui, m.kind == ScrollUp));
        }
        Down(MouseButton::Left) if hit.is_none() && ui.canvas.mode != Mode::List => {
            ui.canvas.drag = Some((m.column, m.row))
        }
        Down(MouseButton::Left) if matches!(hit, Some(Hit::Edge(..))) => {
            if let Some(Hit::Edge(a, b)) = hit {
                let title = |id| {
                    ui.desk
                        .view
                        .rows
                        .iter()
                        .find(|r| r.item.id == id)
                        .map(|r| escaped(&r.item.title))
                        .unwrap_or_default()
                };
                ui.feedback = Some(format!("{} → {}", title(a), title(b)));
            }
        }
        _ => return None,
    }
    Some(Action::Draw)
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) -> bool {
    let camera = &ui.canvas;
    camera.area.set(area);
    camera.extent.set((area.width.into(), area.height.into()));
    if camera.mode == Mode::Neighbors {
        return false;
    }
    let [head, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
    let by_id: HashMap<_, _> = ui.desk.view.rows.iter().map(|r| (r.item.id, r)).collect();
    if camera.mode == Mode::List {
        let rows = list(ui);
        let chosen = rows
            .iter()
            .position(|&(id, _)| Some(id) == camera.selected)
            .unwrap_or(0);
        let start = (chosen + 1).saturating_sub(body.height as usize);
        frame.render_widget(
            Span::styled(
                format!(
                    " 关系清单 · {} 项    i 返回图   A {}   Enter 设为中心",
                    rows.len(),
                    if camera.all {
                        "当前关联"
                    } else {
                        "全部工作"
                    }
                ),
                theme.title(),
            ),
            head,
        );
        let center = ui.focus();
        for (r, (i, (id, _))) in body.rows().zip(rows.into_iter().enumerate().skip(start)) {
            let row = by_id[&id];
            let role = if Some(id) == center {
                "中心"
            } else if center.is_some_and(|root| row.dependents.contains(&root)) {
                "前置"
            } else if center.is_some_and(|root| row.requires.contains(&root)) {
                "后续"
            } else {
                "其他"
            };
            let text = format!(
                " {} {} {}{}  {}   · 前置 {} 后续 {}",
                if chosen == i { "›" } else { " " },
                role,
                library::badge(ui, id),
                items::code(id),
                escaped(&row.item.title),
                row.requires.len(),
                row.dependents.len()
            );
            frame.render_widget(
                Span::styled(
                    text,
                    if i == chosen {
                        theme.selected()
                    } else {
                        theme.secondary()
                    },
                ),
                r,
            );
            ui.pointer.bind(r, Hit::Node(id));
        }
        return true;
    }
    let ids = component(ui);
    let pos = positions(&ids);
    let Some(root) = ui.focus() else {
        return false;
    };
    let focus = camera
        .selected
        .filter(|id| pos.contains_key(id))
        .unwrap_or(root);
    let (fx, fy) = pos.get(&focus).copied().unwrap_or_default();
    let w = (24 + camera.zoom * 7).max(10);
    let h = if camera.zoom < 0 { 1 } else { 2 };
    let step = w + 5;
    let left = i32::from(body.x);
    let right = i32::from(body.right());
    let top = i32::from(body.y);
    let bottom = i32::from(body.bottom());
    let origin = (
        left + (right - left - w) / 2 + camera.pan.0,
        top + (bottom - top) / 2 + camera.pan.1,
    );
    let point = |(x, y): (i32, i32)| (origin.0 + (x - fx) * step, origin.1 + (y - fy) * h);
    let max_x = pos
        .values()
        .map(|p| (p.0 - fx).abs())
        .max()
        .unwrap_or_default()
        * step;
    let max_y = pos
        .values()
        .map(|p| (p.1 - fy).abs())
        .max()
        .unwrap_or_default()
        * h;
    camera.extent.set((max_x + w, max_y + h));
    frame.render_widget(
        Span::styled(
            format!(
                " 依赖分层 · {} 项   +/- 缩放   o 定位   拖动平移   i 清单   V 返回",
                ids.len()
            ),
            theme.title(),
        ),
        head,
    );
    // Merge shared segments before painting. A fan of two prerequisites
    // must retain both branches whichever UUID sorts last.
    const L: u8 = 1;
    const R: u8 = 2;
    const U: u8 = 4;
    const D: u8 = 8;
    let mut wires = BTreeMap::new();
    for (&id, &coords) in &pos {
        let row = by_id[&id];
        let (x, y) = point(coords);
        for dest in &row.dependents {
            let Some(&to) = pos.get(dest) else {
                continue;
            };
            let (tx, ty) = point(to);
            let fixed = (x + w + 2).min(tx - 2);
            if tx <= x || tx < left || x + w >= right {
                continue;
            }
            let mut segment = |col: i32, line: i32, mask: u8| {
                if col >= left && col < right && line >= top && line < bottom {
                    let active = id == focus || *dest == focus;
                    let hit = Hit::Edge(id, *dest);
                    let wire = wires
                        .entry((col as u16, line as u16))
                        .or_insert((0u8, active, hit));
                    wire.0 |= mask;
                    if active {
                        wire.1 = true;
                        wire.2 = hit;
                    }
                }
            };
            for at in (x + w).max(left)..fixed.min(right) {
                segment(at, y, L | R);
            }
            for line in (y.min(ty) + 1).max(top)..y.max(ty).min(bottom) {
                segment(fixed, line, U | D);
            }
            segment(
                fixed,
                y,
                if y == ty {
                    L | R
                } else if y < ty {
                    L | D
                } else {
                    L | U
                },
            );
            if y != ty {
                segment(fixed, ty, if y < ty { R | U } else { R | D });
            }
            for at in (fixed + 1).max(left)..tx.min(right) {
                segment(at, ty, if at + 1 == tx { L } else { L | R });
            }
        }
    }
    const GLYPHS: [&str; 16] = [
        " ", "→", "─", "─", "│", "┘", "└", "┴", "│", "┐", "┌", "┬", "│", "┤", "├", "┼",
    ];
    for ((x, y), (mask, active, hit)) in wires {
        let area = Rect::new(x, y, 1, 1);
        frame.render_widget(
            Span::styled(
                GLYPHS[mask as usize],
                if active {
                    theme.accent()
                } else {
                    theme.muted()
                },
            ),
            area,
        );
        ui.pointer.bind(area, hit);
    }
    for (&id, &coords) in &pos {
        let (x, y) = point(coords);
        if x < left || x >= right || y < top || y >= bottom {
            continue;
        }
        let area = Rect::new(x as u16, y as u16, w.min(right - x) as u16, 1);
        let row = by_id[&id];
        let label = format!(
            "{}{}{}",
            if id == root { "◆" } else { " " },
            library::badge(ui, id),
            escaped(&row.item.title)
        );
        let style = if id == focus {
            theme.selected()
        } else if !library::graph_hit(ui, id) {
            theme.muted()
        } else {
            theme.title()
        };
        frame.render_widget(ratatui::widgets::Block::default().style(style), area);
        frame.render_widget(Span::styled(label, style), area);
        ui.pointer.bind(area, Hit::Node(id));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key as press, screen};
    #[test]
    fn reading_the_graph_and_changing_zoom_preserve_the_real_center() {
        let mut ui = board();
        let data = std::sync::Arc::make_mut(&mut ui.desk.view);
        let a = data.rows[0].item.id;
        let b = data.rows[1].item.id;
        data.rows[0].dependents.push(b);
        data.rows[1].requires.push(a);
        press(&mut ui, F(9));
        assert_eq!(ui.focus(), Some(a));
        assert_eq!(press(&mut ui, Char('V')), Action::Draw);
        assert!(screen(&ui, 108, 18).contains("依赖分层"));
        for (w, h) in [(1, 1), (24, 5), (28, 6), (120, 30)] {
            for _ in 0..4 {
                press(&mut ui, Char('-'));
                let _ = screen(&ui, w, h);
            }
            for _ in 0..4 {
                press(&mut ui, Char('+'));
                let _ = screen(&ui, w, h);
            }
        }
        press(&mut ui, Right);
        assert_eq!(preview(&ui), Some(b));
        assert_eq!(ui.focus(), Some(a));
        press(&mut ui, Enter);
        assert_eq!(ui.focus(), Some(b));
        press(&mut ui, Char('i'));
        let list = screen(&ui, 108, 18);
        assert!(
            list.contains("关系清单") && list.contains("整理资料") && list.contains("提交报告")
        );
        press(&mut ui, Down);
        press(&mut ui, Enter);
        assert_eq!(ui.focus(), Some(a));
    }
    #[test]
    fn all_predecessors_reach_the_center_through_a_join() {
        let mut ui = board();
        let data = std::sync::Arc::make_mut(&mut ui.desk.view);
        let a = data.rows[0].item.id;
        let b = data.rows[1].item.id;
        let mut third = data.rows[1].clone();
        let c = Id::new_v4();
        third.item.id = c;
        third.dependents.push(a);
        data.rows.push(third);
        data.rows[1].dependents.push(a);
        data.rows[0].requires.extend([b, c]);
        press(&mut ui, F(9));
        press(&mut ui, Char('V'));
        assert!(screen(&ui, 155, 23).contains("├─→"));
    }
    #[test]
    fn a_shortcut_does_not_collapse_the_last_two_layers() {
        let mut ui = board();
        let data = std::sync::Arc::make_mut(&mut ui.desk.view);
        let a = data.rows[0].item.id;
        let b = data.rows[1].item.id;
        let mut last = data.rows[0].clone();
        let c = Id::new_v4();
        last.item.id = c;
        last.requires.extend([a, b, Id::new_v4()]);
        data.rows.push(last);
        data.rows[0].dependents.extend([b, c]);
        data.rows[1].requires.push(a);
        data.rows[1].dependents.push(c);
        press(&mut ui, F(9));
        assert_eq!(component(&ui), vec![(a, 0), (b, 1), (c, 2)]);
        focus(&mut ui, b);
        let pos = positions(&component(&ui));
        assert_eq!((pos[&a].0, pos[&b].0, pos[&c].0), (-1, 0, 1));
    }
    #[test]
    fn list_includes_unconnected_items_only_on_request() {
        let mut ui = board();
        press(&mut ui, F(9));
        press(&mut ui, Char('i'));
        assert_eq!(list(&ui).len(), 1);
        assert_eq!(preview(&ui), ui.focus());
        press(&mut ui, Char('A'));
        assert_eq!(list(&ui).len(), 2);
        press(&mut ui, Down);
        assert_ne!(target(&ui), ui.focus());
        assert!(!screen(&ui, 110, 18).contains("##"));
        press(&mut ui, Char('A'));
        assert_eq!(list(&ui).len(), 1);
    }
}
