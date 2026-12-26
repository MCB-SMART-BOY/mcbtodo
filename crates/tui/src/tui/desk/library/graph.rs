//! Reuse the dependency renderer. Only cards drawn by it count towards the
//! comparison; the visible totals must not include inventory-only objects.
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
};

pub(super) struct Overlay {
    // None denotes the SDK's projection of the displayed civil day.
    groups: [Option<Id>; 2],
    owned: [bool; 2],
    single: bool,
    members: [BTreeSet<Id>; 2],
    recursive: bool,
    op: usize,
    trial: Option<Id>,
    area: Cell<Rect>,
    visible: RefCell<BTreeSet<Id>>,
}

impl Overlay {
    pub(super) fn new(snapshot: &Snapshot) -> Self {
        let mut this = Self {
            groups: [Some(snapshot.scope), None],
            owned: [false; 2],
            single: false,
            members: Default::default(),
            recursive: false,
            op: 0,
            trial: None,
            area: Default::default(),
            visible: Default::default(),
        };
        this.refresh(&snapshot.inventory);
        this
    }

    fn refresh(&mut self, env: &Environment) {
        self.trial = None;
        self.members = std::array::from_fn(|i| match self.groups[i] {
            Some(id) if self.owned[i] => env
                .items
                .iter()
                .filter(|w| w.home == id && !w.inbox)
                .map(|w| w.id)
                .collect(),
            Some(id) => directory::members(env, id, self.recursive),
            None => env.today.clone(),
        });
    }

    pub(super) fn membership(&self, id: Id) -> [bool; 3] {
        let [a, b] = std::array::from_fn(|i| {
            self.members[i].contains(&id) || self.groups[i].is_none() && self.trial == Some(id)
        });
        [
            a,
            b,
            match self.op {
                _ if self.single => a,
                1 => a || b,
                2 => a && !b,
                3 => b && !a,
                _ => a && b,
            },
        ]
    }

    pub(super) fn badge(&self, id: Id) -> String {
        self.visible.borrow_mut().insert(id);
        let [a, b, hit] = self.membership(id);
        let trial = if self.trial == Some(id) {
            "试排 "
        } else {
            ""
        };
        format!(
            "{}{}{} {trial}",
            if hit { "●" } else { "·" },
            if a { "A" } else { "·" },
            if b { "B" } else { "·" }
        )
    }

    fn cycle(&mut self, env: &Environment, slot: usize) {
        let next = self.groups[slot].map_or(0, |id| {
            env.scopes
                .iter()
                .position(|s| s.id == id)
                .map_or(0, |i| i + 1)
        });
        let value = env.scopes.get(next).map(|s| s.id);
        if self.groups[1 - slot] == value && self.owned[0] == self.owned[1] {
            self.groups.swap(0, 1);
        } else {
            self.groups[slot] = value;
        }
        self.refresh(env);
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        ui: &Ui,
        s: &Snapshot,
        theme: Theme,
    ) {
        let [bar, graph] =
            Layout::vertical([Length(area.height.saturating_sub(1).min(2)), Min(1)]).areas(area);
        self.visible.borrow_mut().clear();
        self.area.set(graph);
        super::super::items::graph(frame, graph, ui, theme);
        let visible = self.visible.borrow();
        let mut count = [0_usize; 3];
        for &id in visible.iter() {
            for (n, member) in count.iter_mut().zip(self.membership(id)) {
                *n += usize::from(member);
            }
        }
        let mode = if self.recursive {
            "沿引用展开"
        } else {
            "仅直接收录"
        };
        let op = if self.single {
            "仅 A"
        } else {
            ["A ∩ B", "A ∪ B", "A − B", "B − A"][self.op]
        };
        let trial = if self.trial.is_some() {
            "试排 · 未写入日程   "
        } else {
            ""
        };
        let name = |i: usize| {
            self.groups[i].map_or_else(
                || format!("当日待办 {}", s.inventory.date),
                |id| {
                    format!(
                        "{} · {}",
                        if self.owned[i] { "归属" } else { "收录" },
                        directory::label(&s.inventory, id)
                    )
                },
            )
        };
        let lines = vec![
            Line::styled(
                format!(
                    " {trial}{op}   ● 命中 {} / {}    {mode}",
                    count[2],
                    visible.len()
                ),
                if self.trial.is_some() {
                    theme.warning()
                } else {
                    theme.accent()
                },
            ),
            Line::styled(
                format!(
                    " A {} 项  {}     B {} 项  {}",
                    count[0],
                    name(0),
                    count[1],
                    name(1)
                ),
                theme.secondary(),
            ),
        ];
        frame.render_widget(Paragraph::new(lines), bar);
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Some(s) = ui.library.snapshot.as_ref().filter(|s| s.current(&ui.desk)) else {
        ui.library.graph = None;
        ui.error = Some("工作区已变化，按 G 重读集合".into());
        return Action::Draw;
    };
    if let Event::Mouse(m) = event {
        // Only route pointer events on the graph itself. The header behind
        // this panel must not be able to switch account, page or window.
        if !ui
            .library
            .graph
            .as_ref()
            .is_some_and(|g| g.area.get().contains((m.column, m.row).into()))
            && !matches!(m.kind, crossterm::event::MouseEventKind::Up(_))
        {
            return Action::Draw;
        }
        return super::super::pointer::event(ui, m).unwrap_or(Action::Draw);
    }
    let Event::Key(key) = event else {
        return Action::Draw;
    };
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return Action::Draw;
    }
    let focus = super::super::canvas::target(ui);
    let env = &s.inventory;
    let graph = ui.library.graph.as_mut().unwrap();
    match key.code {
        Esc | Char('G') => ui.library.graph = None,
        Char('i' | 'V' | 'A' | '+' | '-' | '=' | 'o') => return ui.route(key),
        Char('z') => return super::sources(ui),
        Char('Z') => return super::collections(ui),
        Char('t') if key.kind == KeyEventKind::Press => {
            let Some(id) = graph.trial else {
                ui.error = Some("请先按空格试排一项工作".into());
                return Action::Draw;
            };
            return super::schedule_trial(ui, id);
        }
        Char('a' | 'b') => graph.cycle(env, usize::from(key.code == Char('b'))),
        Char('1' | '2') => {
            let index = usize::from(key.code == Char('2'));
            graph.owned[index] = !graph.owned[index];
            if graph.groups[index].is_none() {
                graph.groups[index] = Some(s.scope);
            }
            graph.refresh(env);
        }
        Char('f') => graph.single = !graph.single,
        Char('.') => graph.op = (graph.op + 1) % 4,
        Char('r') => {
            graph.recursive = !graph.recursive;
            graph.refresh(env);
        }
        Char(' ' | '!') if key.kind == KeyEventKind::Press => {
            if graph.trial.take().is_none() {
                if !graph.groups.contains(&None) {
                    ui.error = Some("请先选择当日待办作为 A 或 B".into());
                } else if let Some(id) = focus.filter(|&id| sets::Comparison::candidate(env, id)) {
                    graph.trial = Some(id);
                } else {
                    ui.error = Some("请选择尚未进入当日待办的未完成工作".into());
                }
            }
        }
        Left
        | Right
        | Tab
        | BackTab
        | Enter
        | Home
        | End
        | Up
        | Down
        | PageUp
        | PageDown
        | Char('h' | 'j' | 'k' | 'l') => {
            if key.code == Enter {
                graph.trial = None;
            }
            return ui.route(key);
        }
        _ => {}
    }
    Action::Draw
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::{
        canvas,
        tests::{board, key, screen},
    };
    use crossterm::event::{KeyCode::Char, MouseButton, MouseEvent, MouseEventKind};
    use mcbtodo_domain::workspace::{Member, Scope, TimeBlock};
    use std::sync::Arc;

    fn fixture() -> (Ui, Id) {
        let mut ui = board();
        let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
        let center = rows[0].item.id;
        let target = rows[1].item.id;
        rows[0].requires.push(target);
        rows[1].dependents.push(center);
        rows[1].unscheduled = false;
        rows[1].item.block = Some(TimeBlock {
            start: "2026-12-22T01:15:00Z".parse().unwrap(),
            end: "2026-12-22T02:45:00Z".parse().unwrap(),
        });
        ui.open(Page::Graph);
        ui.rebuild(Some(center));
        let scope = ui.desk.scope;
        let snapshot = Snapshot {
            scope,
            identity: (ui.desk.user_id(), ui.desk.session_id()),
            target: Target::Directory,
            reading: Default::default(),
            body: String::new(),
            inventory: Environment {
                cursor: ui.desk.view.cursor.clone(),
                date: ui.desk.view.date,
                scopes: vec![Scope {
                    id: scope,
                    home: None,
                    name: "根".into(),
                    rev: 1,
                    project: None,
                }],
                items: ui.desk.view.rows.iter().map(|r| r.item.clone()).collect(),
                members: vec![Member {
                    scope,
                    item: target,
                }],
                resources: vec![],
                relations: vec![],
                labels: Default::default(),
                today: Default::default(),
                editable: true,
            },
        };
        ui.library.graph = Some(Overlay::new(&snapshot));
        ui.library.snapshot = Some(snapshot);
        (ui, target)
    }

    fn click_card(ui: &mut Ui) {
        let text = screen(ui, 150, 34);
        let (y, before) = text
            .lines()
            .enumerate()
            .find_map(|(y, line)| line.split_once("提交报告").map(|(before, _)| (y, before)))
            .expect("card should be drawn");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: Span::raw(before).width() as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        };
        ui.handle(Event::Mouse(mouse));
    }

    #[test]
    fn sources_and_trials_use_the_clicked_work_while_the_center_stays_put() {
        let (mut ui, id) = fixture();
        click_card(&mut ui);
        assert_eq!(canvas::target(&ui), Some(id));
        assert_ne!(ui.focus(), Some(id));
        let Action::Send(Submission::Library(req)) = key(&mut ui, Char('z')) else {
            panic!()
        };
        assert_eq!(req.after, After::Sources(id));
        assert!(!ui.library.editing());
    }

    #[test]
    fn schedule_after_trial_moves_the_future_target_to_the_selected_day_only_in_the_form() {
        for matrix in [false, true] {
            let (mut ui, id) = fixture();
            let original = ui.desk.view.rows[1].item.block;
            if matrix {
                ui.library.graph = None;
                ui.page = Page::Library;
                let s = ui.library.snapshot.as_ref().unwrap();
                ui.library.directory.refresh(s);
                ui.library.directory.selected = Some(id);
                key(&mut ui, Char('6'));
                ui.query = "整理资料".into();
            } else {
                click_card(&mut ui);
            }
            key(&mut ui, Char(' '));
            assert_eq!(
                key(&mut ui, Char(if matrix { 'P' } else { 't' })),
                Action::Draw
            );
            let input = ui.composer.as_ref().expect("trial editor");
            assert_eq!(input.focus, Some(id));
            assert_eq!(input.text, "09:15 10:45");
            assert_eq!(input.date, ui.desk.view.date);
            assert_eq!(ui.desk.view.rows[1].item.block, original);
            assert!(!ui.library.editing());
        }
    }

    #[test]
    fn empty_filtered_list_cannot_preselect_the_hidden_center_for_trial() {
        let (mut ui, _) = fixture();
        key(&mut ui, Char('i'));
        assert_eq!(canvas::target(&ui), None);
        key(&mut ui, Char(' '));
        assert!(ui.library.graph.as_ref().unwrap().trial.is_none());
        assert!(ui.error.is_some());
    }
}
