//! An ordered neighbourhood and a complete directory share one selection.
//! Recompute arrows as index reads finish; never silently reorder a target.
use super::*;
use history::Position;
const PER_GROUP: usize = 7;

pub(in crate::tui::desk::library) struct Map {
    pub(in crate::tui::desk::library) place: Position,
    order: Vec<Id>,
    sources: BTreeSet<Id>,
}
type Edges = BTreeSet<(Id, Id)>;

impl Index {
    fn edges(&self, env: &Environment, scope: Id) -> Edges {
        let mut titles = BTreeMap::<&str, Option<Id>>::new();
        for doc in documents(env, scope) {
            if let Some(title) = env.labels.get(&doc.id) {
                titles
                    .entry(title)
                    .and_modify(|id| *id = None)
                    .or_insert(Some(doc.id));
            }
        }
        let mut edges = Edges::default();
        for doc in documents(env, scope) {
            if let Some((rev, m)) = self.docs.get(&doc.id)
                && *rev == doc.revision
            {
                for title in &m.titles {
                    if let Some(Some(id)) = titles.get(title.as_str())
                        && doc.id != *id
                    {
                        edges.insert((doc.id, *id));
                    }
                }
            }
        }
        edges
    }
}

impl Map {
    pub(in crate::tui::desk::library) fn new(
        s: &Snapshot,
        index: &Index,
        work: Option<Id>,
        restore: Option<Position>,
    ) -> Result<Self> {
        let env = &s.inventory;
        let mut order = documents(env, s.scope).map(|r| r.id).collect::<Vec<_>>();
        let work = restore.and_then(|v| v.work).or(work);
        let mut sources: BTreeSet<_> = env
            .relations
            .iter()
            .filter(|r| r.kind == RelationKind::Describes && Some(r.source) == work)
            .map(|r| r.target)
            .collect();
        sources.retain(|id| order.contains(id));
        order.sort_by_key(|id| !sources.contains(id));
        let first = order.first().copied().context("当前范围内没有可读资料")?;
        let center = restore
            .map(|v| v.center)
            .or(s.id())
            .filter(|id| order.contains(id))
            .unwrap_or(first);
        let mut place = restore.unwrap_or(Position {
            center,
            selected: center,
            list: sources.len() > 1,
            work,
            page: 0,
        });
        place.center = center;
        if !order.contains(&place.selected) {
            place.selected = center;
        }
        let mut this = Self {
            place,
            order,
            sources,
        };
        this.place.page = this.place.page.min(this.groups() - 1);
        this.sort(index, s);
        if restore.is_none() && work.is_none() {
            let edges = index.edges(env, s.scope);
            if let Some(next) = this
                .order
                .iter()
                .find(|&&id| edges.contains(&(center, id)) || edges.contains(&(id, center)))
            {
                this.place.selected = *next;
            }
        }
        Ok(this)
    }
    fn groups(&self) -> usize {
        self.order
            .len()
            .saturating_sub(1)
            .div_ceil(PER_GROUP)
            .max(1)
    }
    fn sort(&mut self, index: &Index, s: &Snapshot) {
        let center = self.place.center;
        let edges = index.edges(&s.inventory, s.scope);
        self.order.sort_by_key(|&id| {
            (
                id != center,
                !self.sources.contains(&id),
                !edges.contains(&(center, id)),
                !edges.contains(&(id, center)),
            )
        });
    }
    fn shown(&self) -> Vec<Id> {
        if self.place.list {
            return self.order.clone();
        }
        std::iter::once(self.place.center)
            .chain(
                self.order
                    .iter()
                    .skip(1 + self.place.page * PER_GROUP)
                    .take(PER_GROUP)
                    .copied(),
            )
            .collect()
    }
    pub(in crate::tui::desk::library) fn key(
        &mut self,
        key: KeyEvent,
        s: &Snapshot,
        index: &Index,
    ) {
        use KeyCode::*;
        let p = self.place;
        let pressed = key.kind == KeyEventKind::Press;
        match key.code {
            Char('i') if pressed => {
                if p.list {
                    let current = self
                        .order
                        .iter()
                        .position(|&i| i == p.selected)
                        .unwrap_or(0);
                    self.place.page = current.saturating_sub(1) / PER_GROUP;
                }
                self.place.list = !p.list;
            }
            Char('c') if pressed => {
                self.place.center = p.selected;
                self.place.page = 0;
                self.place.list = false;
                self.sort(index, s);
            }
            PageUp | PageDown | Left | Right | Char('h' | 'l') if !p.list => {
                let next = matches!(key.code, PageDown | Right | Char('l'));
                self.place.page = if next {
                    (p.page + 1).min(self.groups() - 1)
                } else {
                    p.page.saturating_sub(1)
                };
                if p.page != self.place.page {
                    self.place.selected = self.shown().get(1).copied().unwrap_or(p.center);
                }
            }
            code => {
                let shown = self.shown();
                let mut row = shown.iter().position(|id| *id == p.selected).unwrap_or(0);
                move_cursor(&mut row, shown.len(), code);
                if let Some(id) = shown.get(row) {
                    self.place.selected = *id;
                }
            }
        }
    }
    pub(in crate::tui::desk::library) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        s: &Snapshot,
        index: &Index,
        theme: Theme,
    ) {
        if area.is_empty() {
            return;
        }
        let env = &s.inventory;
        let p = self.place;
        let edges = index.edges(env, s.scope);
        let shown = self.shown();
        let total = documents(env, s.scope)
            .filter(|d| d.media == "text/markdown")
            .count();
        let no_titles = self
            .order
            .iter()
            .filter(|id| !env.labels.contains_key(id))
            .count();
        let partial = index.docs.values().filter(|(_, m)| m.partial).count();
        let [heading, body, foot] = Layout::vertical([
            Length(1),
            Min(1),
            Length(if area.height >= 7 { 2 } else { 0 }),
        ])
        .areas(area);
        let label = if p.list {
            "列表".into()
        } else {
            format!("图 {}/{}", p.page + 1, self.groups())
        };
        let title = format!(
            " 资料引用{label} · 已读 {}/{total} · 未读失败 {} · 部分 {} · 缺标题 {no_titles}",
            index.docs.len(),
            index.failed.len(),
            partial
        );
        frame.render_widget(Span::styled(title, theme.accent()), heading);
        let side = if body.width >= 105 { 30 } else { 0 };
        let [left, info] = Layout::horizontal([Min(1), Length(side)]).areas(body);
        let selected = shown.iter().position(|&id| id == p.selected).unwrap_or(0);
        let start = (selected + 1).saturating_sub(usize::from(left.height));
        for (row, (i, &id)) in left.rows().zip(shown.iter().enumerate().skip(start)) {
            let label = directory::label(env, id);
            let edge = match (
                edges.contains(&(p.center, id)),
                edges.contains(&(id, p.center)),
            ) {
                _ if id == p.center => "◎ 中心",
                (true, true) => "↔ 互引",
                (true, false) => "→ 引用",
                (false, true) => "← 提及",
                _ => "· 资料",
            };
            let branch = if i == 0 || p.list {
                ""
            } else if i + 1 == shown.len() {
                "└─"
            } else {
                "├─"
            };
            let marker = if i == selected { "›" } else { " " };
            let home = if self.sources.contains(&id) {
                directory::home(env, id)
                    .map(|h| format!("工作原文 · {}  ", directory::label(env, h)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let text = format!("{marker} {branch}{edge}  {home}{label}  {id}");
            let style = if i == selected {
                theme.selected()
            } else if id == p.center {
                theme.title()
            } else {
                theme.secondary()
            };
            frame.render_widget(Span::styled(text, style), row);
        }
        let outgoing = edges.iter().filter(|(a, _)| *a == p.selected).count();
        let incoming = edges.iter().filter(|(_, b)| *b == p.selected).count();
        if !info.is_empty() {
            let mut lines = vec![Line::styled(
                directory::label(env, p.selected),
                theme.title(),
            )];
            for (out, name, count) in [(true, "有效出站", outgoing), (false, "反向链接", incoming)]
            {
                lines.push(Line::styled(format!("{name} {count}"), theme.accent()));
                for &(a, b) in &edges {
                    if (if out { a } else { b }) == p.selected {
                        lines.push(Line::styled(
                            directory::label(env, if out { b } else { a }),
                            theme.secondary(),
                        ));
                    }
                }
            }
            frame.render_widget(Paragraph::new(lines).block(inspector(theme)), info);
        }
        let subset: BTreeSet<_> = shown.iter().copied().collect();
        let visible = edges
            .iter()
            .filter(|(a, b)| subset.contains(a) && subset.contains(b))
            .count();
        let mut summary = format!(
            " 本组 {} 篇 · 引用 {visible}/{} · 有效出站 {outgoing} · 反向链接 {incoming}",
            shown.len(),
            edges.len()
        );
        if let Some(work) = p.work {
            if self.sources.is_empty() {
                summary = " 当前范围内没有关联的工作原文".into();
            } else {
                summary.push_str(&format!(
                    " · 工作原文 {} 篇 · {}",
                    self.sources.len(),
                    directory::label(env, work)
                ));
            }
        }
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(summary, theme.muted()),
                Line::styled(
                    format!(" {}  · r 查看链接和未匹配标题", p.selected),
                    theme.accent(),
                ),
            ]),
            foot,
        );
    }
}
