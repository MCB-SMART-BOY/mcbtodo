//! Hit targets are rebuilt with the actual ratatui layout on each paint.
//! Never derive an item ID from displayed text or a fixed screen coordinate.
use super::*;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use std::{cell::RefCell, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Key(KeyCode),
    Scope(Id),
    Plan,
    Search,
    Rail,
    Row(Option<usize>, Id),
    Node(Id),
    Edge(Id, Id),
    Divider(u16),
    Next,
}
#[derive(Default)]
pub(super) struct Pointer {
    targets: RefCell<Vec<(Rect, Hit)>>,
    pub(super) width: Option<u16>,
    drag: Option<u16>,
    last: Option<(Hit, Instant)>,
}
impl Pointer {
    pub(super) fn begin(&self) {
        self.targets.borrow_mut().clear();
    }
    pub(super) fn reset(&mut self) {
        self.begin();
        self.drag = None;
        self.last = None;
    }
    pub(super) fn bind(&self, r: Rect, h: Hit) {
        if !r.is_empty() {
            self.targets.borrow_mut().push((r, h));
        }
    }
    pub(super) fn link(&self, r: Rect, x: usize, len: usize, h: Hit) {
        if x < r.width as usize {
            let len = len.min(r.width as usize - x);
            self.bind(Rect::new(r.x + x as u16, r.y, len as u16, r.height), h);
        }
    }
}
pub(super) fn event(ui: &mut Ui, m: MouseEvent) -> Option<Action> {
    use Hit::*;
    use MouseButton::{Left, Right};
    use MouseEventKind::*;
    let p = Position::new(m.column, m.row);
    let rect = ui
        .pointer
        .targets
        .borrow()
        .iter()
        .rev()
        .find(|(r, _)| r.contains(p))
        .copied();
    if let Some(right) = ui.pointer.drag {
        match m.kind {
            Drag(Left) => ui.pointer.width = Some(right.saturating_sub(m.column)),
            Up(_) | Down(_) => ui.pointer.drag = None,
            _ => {}
        }
        return Some(Action::Draw);
    }
    if ui.page == Page::Graph
        && !ui.inspect
        && ui.lane != PLAN
        && let Some(action) = canvas::mouse(ui, m, rect.map(|(_, hit)| hit))
    {
        return Some(action);
    }
    if matches!(m.kind, ScrollUp | ScrollDown) && !ui.page.calendar() {
        let code = if m.kind == ScrollUp {
            KeyCode::Up
        } else {
            KeyCode::Down
        };
        return Some(ui.route(KeyEvent::new(code, KeyModifiers::NONE)));
    }
    let (_, hit) = rect?;
    if !matches!(m.kind, Down(Left | Right)) {
        return None;
    }
    let right = m.kind == Down(Right);
    let double = ui
        .pointer
        .last
        .take()
        .is_some_and(|(h, t)| h == hit && t.elapsed() < Duration::from_millis(350));
    if !double && !right && m.modifiers.is_empty() {
        ui.pointer.last = Some((hit, Instant::now()));
    }
    ui.error = None;
    if right && !matches!(hit, Row(..)) {
        return Some(Action::Draw);
    }
    let key = match hit {
        Key(k) => k,
        Node(id) => return Some(canvas::click(ui, id, double)),
        Edge(_, _) => return Some(Action::Draw),
        Rail => {
            ui.collapsed = !ui.collapsed;
            return Some(Action::Draw);
        }
        Next => return Some(Action::Window(windows::Change::Next)),
        Search => return Some(search::open(ui)),
        Plan => return Some(ui.navigate(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL))),
        Scope(id) => {
            return Some(if ui.desk.scope == id {
                Action::Draw
            } else {
                Action::control(DeskAction::Scope(id))
            });
        }
        Divider(right_edge) => {
            if double {
                ui.pointer.width = None;
            } else {
                ui.pointer.drag = Some(right_edge);
            }
            return Some(Action::Draw);
        }
        Row(lane, id) => {
            if let Some(lane) = lane {
                let index = ui
                    .groups
                    .get(lane)?
                    .iter()
                    .position(|&i| ui.desk.view.rows[i].item.id == id)?;
                ui.lane = lane;
                ui.selected[lane] = index;
                ui.sync_filter();
            } else {
                let index = ui
                    .items
                    .iter()
                    .position(|&i| ui.desk.view.rows[i].item.id == id)?;
                if m.modifiers.contains(KeyModifiers::SHIFT) {
                    return Some(batch::extend(ui, index));
                }
                ui.item_index = index;
            }
            ui.desk.focus = Some(id);
            if right {
                return Some(ui.open_picker(false));
            }
            if lane.is_none() && m.modifiers.contains(KeyModifiers::CONTROL) {
                KeyCode::Char('v')
            } else if double && m.modifiers.is_empty() {
                KeyCode::Char('e')
            } else {
                ui.hide_details = false;
                return Some(Action::Draw);
            }
        }
    };
    Some(ui.route(KeyEvent::new(key, KeyModifiers::NONE)))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key, screen};
    fn click(ui: &mut Ui, hit: Hit, modifiers: KeyModifiers) -> Action {
        let (area, _) = ui
            .pointer
            .targets
            .borrow()
            .iter()
            .find(|(_, h)| *h == hit)
            .copied()
            .unwrap();
        ui.handle(Event::Mouse(MouseEvent {
            column: area.x,
            row: area.y,
            modifiers,
            kind: MouseEventKind::Down(MouseButton::Left),
        }))
    }
    #[test]
    fn rail_and_table_rebind_after_layout_and_ignore_overlay_clicks() {
        let mut ui = board();
        screen(&ui, 133, 33);
        assert_eq!(
            click(&mut ui, Hit::Key(KeyCode::F(8)), KeyModifiers::NONE),
            Action::Draw
        );
        assert_eq!(ui.page, Page::Items);
        screen(&ui, 133, 33);
        let last = ui.desk.view.rows[1].item.id;
        click(&mut ui, Hit::Row(None, last), KeyModifiers::SHIFT);
        assert_eq!(ui.focus(), Some(last));
        assert_eq!(ui.batch.ids.len(), 2);
        key(&mut ui, KeyCode::Esc);
        key(&mut ui, KeyCode::Char('a'));
        click(&mut ui, Hit::Key(KeyCode::F(9)), KeyModifiers::NONE);
        assert_eq!(ui.page, Page::Items);
        key(&mut ui, KeyCode::Esc);
        ui.handle(Event::Resize(72, 16));
        assert!(ui.pointer.targets.borrow().is_empty());
        screen(&ui, 72, 16);
        assert!(
            !ui.pointer
                .targets
                .borrow()
                .iter()
                .any(|(_, h)| *h == Hit::Key(KeyCode::F(3)))
        );
    }
}
