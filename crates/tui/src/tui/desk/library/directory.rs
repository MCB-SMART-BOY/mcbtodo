//! Home, direct membership and graph reachability are separate projections.
use super::*;
use mcbtodo_domain::workspace::RelationKind;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Directory {
    tab: usize,
    pub(super) selected: Option<Id>,
    rows: Vec<Id>,
    sets: sets::Comparison,
    member_scope: Option<Id>,
}

const TABS: [&str; 7] = [
    "文档",
    "归属",
    "直接收录",
    "递归可达",
    "引用此范围",
    "成员矩阵",
    "边界",
];

pub(super) fn members(env: &Environment, scope: Id, recursive: bool) -> BTreeSet<Id> {
    let mut links: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for edge in &env.members {
        links.entry(edge.scope).or_default().push(edge.item);
    }
    let mut ids = BTreeSet::new();
    let mut queue = vec![scope];
    while let Some(id) = queue.pop() {
        for next in links.remove(&id).unwrap_or_default() {
            if ids.insert(next) && recursive {
                queue.push(next);
            }
        }
    }
    ids
}

pub(super) fn label(env: &Environment, id: Id) -> String {
    if let Some(s) = env.scopes.iter().find(|s| s.id == id) {
        return escaped(&s.name);
    }
    if let Some(w) = env.items.iter().find(|w| w.id == id) {
        return escaped(&w.title);
    }
    if let Some(note) = env.labels.get(&id) {
        return escaped(note);
    }
    if let Some(edge) = env.relations.iter().find(|r| r.id == id) {
        if edge.kind == RelationKind::Cites {
            return format!("{} → 跨库引用 {}", code(edge.source), code(edge.id));
        }
        return format!("{} → {}", code(edge.source), code(edge.target));
    }
    id.to_string()[..8].into()
}

pub(super) fn kind(env: &Environment, id: Id) -> &'static str {
    if let Some(doc) = env.resources.iter().find(|r| r.id == id) {
        return match doc.media.as_str() {
            "text/markdown" => "文档",
            "text/plain" => "文本",
            _ => "资源",
        };
    }
    if let Some(w) = env.items.iter().find(|w| w.id == id) {
        return if w.inbox { "收件" } else { "工作" };
    }
    if env.scopes.iter().any(|s| s.id == id) {
        return "范围";
    }
    match env
        .relations
        .iter()
        .find(|edge| edge.id == id)
        .map(|edge| edge.kind)
    {
        Some(RelationKind::Requires) => "依赖",
        Some(RelationKind::Describes) => "说明",
        Some(RelationKind::Cites) => "跨库引用",
        None => "对象",
    }
}

pub(super) fn home(env: &Environment, id: Id) -> Option<Id> {
    env.scopes
        .iter()
        .find(|s| s.id == id)
        .and_then(|s| s.home)
        .or_else(|| env.items.iter().find(|w| w.id == id).map(|w| w.home))
        .or_else(|| env.resources.iter().find(|r| r.id == id).map(|r| r.home))
}

pub(super) fn related(env: &Environment, id: Id) -> Vec<String> {
    let mut lines: Vec<_> = env
        .members
        .iter()
        .filter(|edge| edge.item == id)
        .map(|edge| format!("收录于  {}", label(env, edge.scope)))
        .collect();
    for edge in &env.relations {
        // The external target has its own UUID namespace. Never look it up
        // as a local document, even when an ID happens to match.
        if edge.kind == RelationKind::Cites {
            if edge.source == id {
                lines.push(format!("跨库引用  {} · 目标另需授权", code(edge.id)));
            }
            continue;
        }
        let (name, other) = match (edge.kind, edge.source == id, edge.target == id) {
            (RelationKind::Requires, true, _) => ("前置", edge.target),
            (RelationKind::Requires, _, true) => ("后续", edge.source),
            (RelationKind::Describes, true, _) => ("说明", edge.target),
            (RelationKind::Describes, _, true) => ("描述", edge.source),
            _ => continue,
        };
        lines.push(format!("{name}  {}", label(env, other)));
    }
    lines
}

pub(super) fn details(env: &Environment, id: Id) -> String {
    let mut lines = vec![
        format!("{}  ·  {}", kind(env, id), label(env, id)),
        id.to_string(),
    ];
    let home = if let Some(r) = env.resources.iter().find(|r| r.id == id) {
        lines.push(format!("{}  ·  {} 字节", escaped(&r.media), r.len));
        lines.push(format!("版本  {}", code(r.revision)));
        Some(r.home)
    } else if let Some(w) = env.items.iter().find(|w| w.id == id) {
        if let Some(date) = w.due {
            lines.push(format!("截止  {date}"));
        }
        Some(w.home)
    } else if let Some(edge) = env.relations.iter().find(|edge| edge.id == id) {
        if edge.kind == RelationKind::Cites {
            lines.push(format!("本地来源  {}", label(env, edge.source)));
            if let Some(binding) = &edge.binding {
                lines.push(format!(
                    "目标库  {} · 世代 {}",
                    binding.vault, binding.epoch
                ));
                lines.push(format!("目标  {} · 读取另需授权", edge.target));
                lines.push(binding.pin.as_ref().map_or_else(
                    || "跟随该世代的目标".into(),
                    |value| format!("固定版本  {}", escaped(value)),
                ));
            }
        } else {
            lines.push(format!(
                "{} → {}",
                label(env, edge.source),
                label(env, edge.target)
            ));
        }
        Some(edge.home)
    } else {
        env.scopes.iter().find(|s| s.id == id).and_then(|s| s.home)
    };
    if let Some(home) = home {
        lines.push(format!("归属  {}", label(env, home)));
    }
    lines.push(String::new());
    lines.extend(related(env, id));
    lines.join("\n")
}

impl Directory {
    pub(super) fn collection(&mut self) {
        self.tab = 2;
        self.member_scope = None;
        self.selected = None;
    }
    pub(super) fn trial(&self) -> Option<Id> {
        self.comparing().then(|| self.sets.trial()).flatten()
    }
    pub(super) fn other_collection(&self) -> bool {
        (2..=4).contains(&self.tab) && self.member_scope.is_some()
    }
    pub(super) fn collection_tab(&self) -> bool {
        (2..=4).contains(&self.tab)
    }
    pub(super) fn group(&self) -> Option<Id> {
        self.member_scope
    }
    pub(super) fn comparing(&self) -> bool {
        self.tab >= 5
    }
    pub(super) fn after(&mut self, edit: &ResourceEdit) {
        match edit {
            ResourceEdit::Collect { item, .. } => {
                self.tab = 2;
                self.selected = Some(*item);
            }
            ResourceEdit::Child { .. } => self.tab = 1,
            ResourceEdit::Create { .. } => self.tab = 0,
            ResourceEdit::Revise { id, .. } => {
                self.tab = 0;
                self.selected = Some(*id);
            }
            _ => {}
        }
    }
    pub(super) fn refresh(&mut self, snapshot: &Snapshot) {
        let (env, scope) = (&snapshot.inventory, snapshot.scope);
        self.member_scope = self
            .member_scope
            .filter(|id| env.scopes.iter().any(|s| s.id == *id) && *id != scope);
        let group = self.member_scope.unwrap_or(scope);
        if !self.comparing() {
            self.sets.reset_trial();
        }
        self.rows = match self.tab {
            0 => links::documents(env, scope).map(|doc| doc.id).collect(),
            1 => env
                .scopes
                .iter()
                .filter(|s| s.home == Some(scope))
                .map(|s| s.id)
                .chain(env.items.iter().filter(|w| w.home == scope).map(|w| w.id))
                .chain(
                    env.resources
                        .iter()
                        .filter(|doc| doc.home == scope)
                        .map(|doc| doc.id),
                )
                .chain(
                    env.relations
                        .iter()
                        .filter(|edge| edge.home == scope)
                        .map(|edge| edge.id),
                )
                .collect(),
            2 | 3 => members(env, group, self.tab == 3).into_iter().collect(),
            5 | 6 => self.sets.rows(env, scope, self.tab == 6),
            _ => env
                .members
                .iter()
                .filter(|edge| edge.item == group)
                .map(|edge| edge.scope)
                .collect(),
        };
        self.selected = self
            .selected
            .filter(|id| self.rows.contains(id))
            .or_else(|| self.rows.first().copied());
    }

    fn index(&self) -> usize {
        self.rows
            .iter()
            .position(|id| Some(*id) == self.selected)
            .unwrap_or(0)
    }

    pub(super) fn key(&mut self, snapshot: &Snapshot, code: KeyCode) -> Option<Id> {
        use KeyCode::*;
        let old = self.tab;
        self.tab = match code {
            Char(' ') if old == 2 => 3,
            Char(' ') if old == 3 => 2,
            Char(',' | '.') if (2..=4).contains(&old) => {
                let scope = snapshot.scope;
                let groups: Vec<_> = std::iter::once(scope)
                    .chain(
                        snapshot
                            .inventory
                            .scopes
                            .iter()
                            .map(|s| s.id)
                            .filter(|id| *id != scope),
                    )
                    .collect();
                let i = groups
                    .iter()
                    .position(|&id| id == self.member_scope.unwrap_or(scope))
                    .unwrap_or(0);
                let index = if code == Char('.') {
                    (i + 1) % groups.len()
                } else {
                    (i + groups.len() - 1) % groups.len()
                };
                self.member_scope = Some(groups[index]).filter(|id| *id != scope);
                self.selected = None;
                old
            }
            _ if self.comparing() && self.sets.key(&snapshot.inventory, self.selected, code) => old,
            Tab | Right | Char('l' | ']') => (old + 1) % TABS.len(),
            BackTab | Left | Char('h' | '[') => (old + TABS.len() - 1) % TABS.len(),
            Char(n @ '1'..='7') => n as usize - '1' as usize,
            Enter => return self.selected,
            _ => {
                let mut index = self.index();
                crate::tui::workbench::move_cursor(&mut index, self.rows.len(), code);
                self.selected = self.rows.get(index).copied();
                return None;
            }
        };
        self.refresh(snapshot);
        None
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        s: &Snapshot,
        ui: &Ui,
        theme: Theme,
    ) {
        let env = &s.inventory;
        let [head, body] =
            Layout::vertical([Length(u16::from(area.height >= 2)), Min(1)]).areas(area);
        let mut tabs = vec![];
        for (i, name) in TABS.into_iter().enumerate() {
            if i == self.tab {
                tabs.push(Span::styled(
                    format!(" {} {name} {} ", i + 1, self.rows.len()),
                    theme.selected(),
                ));
            } else if area.width >= 84 {
                tabs.push(Span::styled(format!(" {} {name} ", i + 1), theme.muted()));
            }
        }
        frame.render_widget(Line::from(tabs), head);
        let body = if self.comparing() {
            self.sets.header(frame, body, env, theme)
        } else if (2..=4).contains(&self.tab) && body.height >= 4 {
            let [tools, rest] = Layout::vertical([Length(1), Min(1)]).areas(body);
            let group = self.member_scope.unwrap_or(s.scope);
            frame.render_widget(
                Span::styled(
                    format!(
                        " 集合  {}   , . 换集合   空格 切换递归   E 进入集合",
                        label(env, group)
                    ),
                    theme.accent(),
                ),
                tools,
            );
            rest
        } else if env.editable && body.height >= 6 {
            let [tools, rest] = Layout::vertical([Length(1), Min(1)]).areas(body);
            frame.render_widget(Span::styled(" a 新建文档   m 范围说明   t 文本   n 子范围   + 跨范围收录   V 关联工作   r 刷新",theme.muted()),tools);
            rest
        } else {
            body
        };
        let Some(selected) = self.selected else {
            let tip = match self.tab {
                0 if env.editable => " 这里还没有文档 · J 打开手账",
                2..=4 if !env.editable => " 当前身份无法查看集合",
                _ => " 此分类暂无可见内容",
            };
            frame.render_widget(Span::styled(tip, theme.muted()), body);
            return;
        };
        if self.tab == 6 && !ui.inspect && self.sets.cards(frame, body, env, selected, theme) {
            ui.wide.set(false);
            return;
        }
        let [list, side] = panels(ui, body, 39);
        let height = usize::from(list.height);
        let start = self
            .index()
            .saturating_sub(height / 2)
            .min(self.rows.len().saturating_sub(height));
        for (&id, row) in self.rows.iter().skip(start).zip(list.rows()) {
            let marker = if selected == id { "›" } else { " " };
            let short = if self.comparing() {
                self.sets.marker(id)
            } else if row.width >= 20 {
                format!("{}  ", code(id))
            } else {
                String::new()
            };
            let style = if selected == id {
                theme.selected()
            } else {
                theme.secondary()
            };
            let meta = if selected == id { style } else { theme.muted() };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(format!("{marker} {}  {short}", kind(env, id)), meta),
                    Span::styled(label(env, id), style),
                ]))
                .style(style),
                row,
            );
        }
        if !side.is_empty() {
            let mut lines = vec![Line::styled("对象详情  F4", theme.title()), Line::default()];
            lines.extend(
                details(env, selected)
                    .lines()
                    .map(|s| Line::styled(s.to_owned(), theme.secondary())),
            );
            frame.render_widget(Paragraph::new(lines).block(inspector(theme)), side);
        }
    }
}
