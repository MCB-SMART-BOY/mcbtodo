//! A, C, D are direct memberships. B is the SDK's projection for the board
//! date. A trial changes just one bit in the local table, never the inventory.
use super::*;
use std::collections::BTreeMap;

const LETTERS: [char; 4] = ['A', 'B', 'C', 'D'];
const PAIRS: [(usize, usize); 6] = [(0, 1), (0, 2), (1, 2), (2, 3), (0, 3), (1, 3)];

#[derive(Default)]
pub(super) struct Comparison {
    scopes: [Option<Id>; 4],
    pair: usize,
    op: usize,
    exact: bool,
    filter: bool,
    grouped: bool,
    trial: Option<(NaiveDate, Id)>,
    cursor: Option<Cursor>,
    boundary: bool,
    slots: Vec<[Option<Id>; 3]>,
    masks: BTreeMap<Id, u8>,
    result: usize,
}

impl Comparison {
    fn matches(&self, mask: u8) -> bool {
        let (a, b) = PAIRS[self.pair];
        let (x, y) = (mask & (1 << a) != 0, mask & (1 << b) != 0);
        match self.op {
            1 => x || y,
            2 => x && !y,
            3 => y && !x,
            _ => x && y && !(self.exact && b < 3 && mask & (1 << (3 - a - b)) != 0),
        }
    }

    fn expression(&self) -> String {
        let (a, b) = PAIRS[self.pair];
        let (x, y) = (LETTERS[a], LETTERS[b]);
        match self.op {
            1 => format!("{x} ∪ {y}"),
            2 => format!("{x} − {y}"),
            3 => format!("{y} − {x}"),
            _ if self.exact && b < 3 => format!("({x} ∩ {y}) − {}", LETTERS[3 - a - b]),
            _ => format!("{x} ∩ {y}"),
        }
    }

    pub(super) fn candidate(env: &Environment, id: Id) -> bool {
        !env.today.contains(&id)
            && env
                .items
                .iter()
                .any(|w| w.id == id && !w.inbox && w.status.is_active())
    }

    pub(super) fn reset_trial(&mut self) {
        self.trial = None;
    }
    pub(super) fn trial(&self) -> Option<Id> {
        self.trial.map(|(_, id)| id)
    }

    pub(super) fn rows(&mut self, env: &Environment, scope: Id, boundary: bool) -> Vec<Id> {
        if self.cursor.as_ref() != Some(&env.cursor) {
            self.cursor = Some(env.cursor.clone());
            self.reset_trial();
        }
        self.boundary = boundary;
        if boundary {
            self.pair %= 3;
        }
        for index in [0, 2, 3] {
            if !env.scopes.iter().any(|s| Some(s.id) == self.scopes[index]) {
                self.scopes[index] = std::iter::once(scope)
                    .chain(env.scopes.iter().map(|s| s.id))
                    .find(|id| !self.scopes.contains(&Some(*id)));
            }
        }
        self.masks.clear();
        for link in &env.members {
            if let Some(index) = self.scopes.iter().position(|s| *s == Some(link.scope))
                && (!boundary || index != 3)
            {
                *self.masks.entry(link.item).or_default() |= 1 << index;
            }
        }
        for &id in &env.today {
            *self.masks.entry(id).or_default() |= 2;
        }
        if let Some((day, id)) = self.trial {
            if day == env.date && self.masks.contains_key(&id) && Self::candidate(env, id) {
                *self.masks.entry(id).or_default() |= 2;
            } else {
                self.trial = None;
            }
        }
        let mut rows = Vec::with_capacity(self.masks.len());
        self.result = 0;
        for (&id, &mask) in &self.masks {
            let matches = self.matches(mask);
            self.result += usize::from(matches);
            if matches || !self.filter {
                rows.push(id);
            }
        }
        self.slots.clear();
        if boundary && self.masks.len() <= 36 {
            // Keep each trial on its original card, including when it gains B.
            let mut counts = [0_usize; 3];
            for &id in &rows {
                let column = match (self.masks[&id] & 1 != 0, env.today.contains(&id)) {
                    (true, false) => 0,
                    (false, true) => 2,
                    _ => 1,
                };
                let index = counts[column];
                if self.slots.len() <= index {
                    self.slots.push([None; 3]);
                }
                self.slots[index][column] = Some(id);
                counts[column] += 1;
            }
            return self.slots.iter().flatten().flatten().copied().collect();
        }
        if self.grouped {
            rows.sort_by_cached_key(|id| self.masks[id]);
        }
        rows
    }

    pub(super) fn key(&mut self, env: &Environment, selected: Option<Id>, key: KeyCode) -> bool {
        use KeyCode::Char;
        match key {
            Char(',') => {
                self.pair = (self.pair + 1) % if self.boundary { 3 } else { PAIRS.len() };
                self.exact = false;
            }
            Char('.' | 'l') => self.op = (self.op + 1) % 4,
            Char('h') => self.op = (self.op + 3) % 4,
            Char('=') if self.op == 0 && PAIRS[self.pair].1 < 3 => self.exact = !self.exact,
            Char('w') if !self.boundary => self.grouped = !self.grouped,
            Char('f') => self.filter = !self.filter,
            Char('!' | ' ') => {
                if self.trial.take().is_none()
                    && let Some(id) = selected.filter(|id| Self::candidate(env, *id))
                {
                    self.trial = Some((env.date, id));
                }
            }
            Char(ch @ ('d' | 'g' | 'u')) if !env.scopes.is_empty() => {
                let index = match ch {
                    'd' => 0,
                    'g' => 2,
                    _ => 3,
                };
                let next = env
                    .scopes
                    .iter()
                    .position(|s| self.scopes[index] == Some(s.id))
                    .map_or(0, |i| (i + 1) % env.scopes.len());
                let next = Some(env.scopes[next].id);
                if let Some(old) = self.scopes.iter().position(|scope| *scope == next) {
                    self.scopes.swap(old, index);
                } else {
                    self.scopes[index] = next;
                }
                self.trial = None;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn marker(&self, id: Id) -> String {
        let mask = self.masks[&id];
        let symbol = if self.matches(mask) { '●' } else { '·' };
        let cells: String = LETTERS
            .into_iter()
            .take(if self.boundary { 3 } else { 4 })
            .enumerate()
            .map(|(i, c)| if mask & (1 << i) != 0 { c } else { '·' })
            .collect();
        let trial = if self.trial.is_some_and(|(_, item)| item == id) {
            "试排 "
        } else {
            ""
        };
        format!("{symbol} {cells}  {trial}")
    }

    pub(super) fn cards(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        env: &Environment,
        selected: Id,
        theme: Theme,
    ) -> bool {
        if area.width < 72 || area.height < 4 || self.slots.is_empty() {
            return false;
        }
        let columns = Layout::horizontal([ratatui::layout::Constraint::Fill(1); 3]).split(area);
        let focus = self
            .slots
            .iter()
            .position(|row| row.contains(&Some(selected)))
            .unwrap_or_default();
        let height = usize::from(area.height / 4);
        let start = focus
            .saturating_sub(height / 2)
            .min(self.slots.len().saturating_sub(height));
        for (rank, row) in self.slots.iter().skip(start).take(height).enumerate() {
            for (column, cell) in row.iter().enumerate() {
                let Some(id) = *cell else {
                    continue;
                };
                let rect = columns[column];
                let card = Rect::new(rect.x, rect.y + 4 * rank as u16, rect.width, 4);
                let style = if selected == id {
                    theme.selected()
                } else if self.matches(self.masks[&id]) {
                    theme.accent()
                } else {
                    theme.secondary()
                };
                let outline = Block::bordered()
                    .title(format!(" {}{}", self.marker(id), code(id)))
                    .border_style(style);
                let content = vec![
                    Line::styled(directory::label(env, id), style),
                    Line::styled(directory::kind(env, id), theme.muted()),
                ];
                frame.render_widget(Paragraph::new(content).block(outline), card);
            }
        }
        true
    }

    pub(super) fn header(
        &self,
        frame: &mut Frame<'_>,
        body: Rect,
        env: &Environment,
        theme: Theme,
    ) -> Rect {
        let name = |index: usize| {
            self.scopes[index].map_or_else(|| "未选".into(), |id| directory::label(env, id))
        };
        let mut controls = format!(
            " A[d] {}  B 当日待办 {}  C[g] {}",
            name(0),
            env.date,
            name(2)
        );
        if !self.boundary {
            controls.push_str(&format!("  D[u] {}", name(3)));
        }
        let operation = format!(
            " {}  命中 {} / {}  {}  {}    , 对照组   . 运算   = 排他交集",
            self.expression(),
            self.result,
            self.masks.len(),
            if self.filter { "仅结果" } else { "全部" },
            if self.grouped && !self.boundary {
                "按成员关系分组"
            } else {
                ""
            }
        );
        let height = body
            .height
            .saturating_sub(1)
            .min(if self.trial.is_some() { 3 } else { 2 });
        let [head, rest] = Layout::vertical([Length(height), Min(1)]).areas(body);
        let mut lines = vec![
            Line::styled(operation, theme.accent()),
            Line::styled(controls, theme.secondary()),
        ];
        if let Some((_, id)) = self.trial {
            lines.push(Line::styled(
                format!(
                    " 试排至 B · 未写入日程 · ! 撤销    {}",
                    directory::label(env, id)
                ),
                theme.warning(),
            ));
        }
        frame.render_widget(Paragraph::new(lines), head);
        rest
    }
}
