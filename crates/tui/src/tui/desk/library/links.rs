//! Metadata only. Read authorized Markdown revisions one at a time. Keep
//! extracted mentions, never copies of the indexed documents.
use super::*;
mod map;
use crate::tui::workbench::move_cursor;
pub(super) use map::Map;
use mcbtodo_domain::workspace::{RelationKind, Resource};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn documents(env: &Environment, scope: Id) -> impl Iterator<Item = &Resource> {
    let linked: BTreeSet<_> = env
        .members
        .iter()
        .filter(|m| m.scope == scope)
        .map(|m| m.item)
        .chain(
            env.relations
                .iter()
                .filter(|r| r.source == scope && r.kind == RelationKind::Describes)
                .map(|r| r.target),
        )
        .collect();
    env.resources
        .iter()
        .filter(move |r| r.home == scope || linked.contains(&r.id))
}

#[derive(Default)]
pub(super) struct Index {
    docs: BTreeMap<Id, (Id, Mentions)>,
    failed: BTreeSet<(Id, Id)>,
    pending: Vec<(Id, Id)>,
    active: Option<(Id, Id, std::sync::mpsc::Receiver<Option<Mentions>>)>,
}

#[derive(Default)]
struct Mentions {
    titles: BTreeSet<String>,
    partial: bool,
}

// Match Desktop's inline and fenced code exclusions. Offsets always refer to
// the untouched input bytes, including CRLF and indentation.
fn prose(body: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut base = 0;
    let mut fence: Option<(char, usize)> = None;
    body.split_inclusive('\n').filter_map(move |line| {
        base += line.len();
        let value = line.trim_start();
        if let Some((kind, len)) = fence {
            let tail = value.trim_start_matches(kind);
            if value.len() - tail.len() >= len && tail.trim().is_empty() {
                fence = None;
            }
            return None;
        }
        if let Some(kind @ ('`' | '~')) = value.chars().next() {
            let tail = value.trim_start_matches(kind);
            let len = value.len() - tail.len();
            if len >= 3 && (kind != '`' || !tail.contains(kind)) {
                fence = Some((kind, len));
                return None;
            }
        }
        Some((base - value.len(), value.trim_end_matches(['\n', '\r'])))
    })
}

impl Mentions {
    fn read(body: &str) -> Self {
        let mut this = Self::default();
        for (_, line) in prose(body) {
            for segment in line
                .split('`')
                .step_by(2)
                .flat_map(|s| s.split_inclusive("]]"))
            {
                let Some((_, name)) = segment.strip_suffix("]]").and_then(|s| s.rsplit_once("[["))
                else {
                    continue;
                };
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                if name.len() > 512 || this.titles.len() >= 96 && !this.titles.contains(name) {
                    this.partial = true;
                    continue;
                }
                this.titles.insert(name.into());
            }
        }
        this
    }
}

impl Index {
    pub(super) fn poll(&mut self, s: &Snapshot, desk: &Desk) -> bool {
        let mut changed = false;
        if let Some((id, rev, rx)) = &self.active {
            let result = match rx.try_recv() {
                Ok(mentions) => mentions,
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(_) => None,
            };
            if documents(&s.inventory, s.scope)
                .any(|r| r.id == *id && r.revision == *rev && r.media == "text/markdown")
                && !self.docs.contains_key(id)
            {
                if let Some(mentions) = result {
                    self.docs.insert(*id, (*rev, mentions));
                } else {
                    self.failed.insert((*id, *rev));
                }
                changed = true;
            }
            self.active = None;
        }
        while let Some((id, rev)) = self.pending.pop() {
            if self.docs.contains_key(&id) || self.failed.contains(&(id, rev)) {
                continue;
            }
            let desk = desk.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("tui-index".into())
                .spawn(move || {
                    let _ = tx.send(
                        desk.read_resource(id, rev)
                            .ok()
                            .map(|text| Mentions::read(&text)),
                    );
                })
                .is_err()
            {
                self.failed.insert((id, rev));
                return true;
            }
            self.active = Some((id, rev, rx));
            break;
        }
        changed
    }
    pub(super) fn observe(&mut self, s: &Snapshot) {
        let revisions: BTreeMap<_, _> = documents(&s.inventory, s.scope)
            .filter(|r| r.media == "text/markdown")
            .map(|r| (r.id, r.revision))
            .collect();
        self.pending = revisions.iter().map(|(&id, &rev)| (id, rev)).collect();
        self.failed.clear();
        self.docs
            .retain(|id, (version, _)| revisions.get(id) == Some(version));
        if let Some(id) = s.id()
            && let Some(&revision) = revisions.get(&id)
        {
            self.docs
                .entry(id)
                .or_insert_with(|| (revision, Mentions::read(&s.body)));
        }
    }

    pub(super) fn references(&self, s: &Snapshot, current: Id) -> Result<Browser> {
        let env = &s.inventory;
        let mut titles = BTreeMap::<&str, Vec<Id>>::new();
        let mut total = 0;
        let mut missing = 0;
        for doc in documents(env, s.scope) {
            total += usize::from(doc.media == "text/markdown");
            if let Some(title) = env.labels.get(&doc.id) {
                titles.entry(title).or_default().push(doc.id);
            } else {
                missing += 1;
            }
        }
        let mut rows = vec![];
        if let Some((_, outgoing)) = self.docs.get(&current) {
            for name in &outgoing.titles {
                if let Some(ids) = titles.get(name.as_str()) {
                    for &id in ids {
                        let marker = if ids.len() == 1 {
                            "→ 引用"
                        } else {
                            "? 同名"
                        };
                        rows.push((
                            format!("{marker}  {id}  {}", escaped(name)),
                            Choice::Open(id),
                        ));
                    }
                } else if env.editable {
                    rows.push((
                        format!("+ 未匹配，起草  {}", escaped(name)),
                        Choice::Create(name.clone()),
                    ));
                } else {
                    rows.push((format!("? 未匹配  {}", escaped(name)), Choice::Missing));
                }
            }
        }
        if let Some(title) = env.labels.get(&current)
            && titles
                .get(title.as_str())
                .is_some_and(|ids| ids == &[current])
        {
            for (&id, (_, index)) in &self.docs {
                if id != current && index.titles.contains(title) {
                    rows.push((
                        format!("← 提及  {id}  {}", directory::label(env, id)),
                        Choice::Open(id),
                    ));
                }
            }
        }
        let partial = self.docs.values().filter(|(_, m)| m.partial).count();
        Ok(Browser {
            title: format!(
                "资料引用 · 已读 {}/{total}  标题缺失 {missing}  部分索引 {partial}",
                self.docs.len()
            ),
            rows,
            index: 0,
        })
    }
}

pub(super) fn headings(body: &str) -> Vec<(usize, String)> {
    let mut line = 0;
    let mut from = 0;
    prose(body)
        .filter_map(|(offset, value)| {
            line += body[from..offset].bytes().filter(|&b| b == b'\n').count();
            from = offset;
            let tail = value.trim_start_matches('#');
            let depth = value.len() - tail.len();
            if !(1..=6).contains(&depth)
                || !tail.starts_with(char::is_whitespace)
                || tail.trim().is_empty()
            {
                return None;
            }
            Some((
                line,
                format!("{}{}", "  ".repeat(depth - 1), escaped(tail.trim())),
            ))
        })
        .collect()
}

pub(super) struct Browser {
    title: String,
    rows: Vec<(String, Choice)>,
    index: usize,
}

#[derive(Clone)]
pub(super) enum Choice {
    Period(Period, Sheet, Id),
    Work(Id),
    Open(Id),
    Create(String),
    Toggle(usize),
    Section(usize),
    Missing,
}

impl Browser {
    pub(super) fn contents(s: &Snapshot, outline: bool) -> Result<Self> {
        let id = s.id().context("请先打开文档")?;
        ensure!(
            s.inventory.resources.iter().any(|r| r.id == id),
            "请先打开已保存的文档"
        );
        let env = &s.inventory;
        if outline {
            let rows = headings(&s.body)
                .into_iter()
                .map(|(line, label)| {
                    (
                        format!(" {:>4}  {}", line + 1, label),
                        Choice::Section(line),
                    )
                })
                .collect();
            return Ok(Self::overview("文档大纲 · Enter 跳转至章节".into(), rows));
        }
        let rows = env
            .relations
            .iter()
            .filter(|r| {
                r.kind == RelationKind::Describes
                    && r.target == id
                    && env.items.iter().any(|w| w.id == r.source)
            })
            .map(|r| {
                (
                    format!("  {}   {}", directory::label(env, r.source), r.source),
                    Choice::Work(r.source),
                )
            })
            .collect();
        Ok(Self::overview("关联工作 · Enter 查看".into(), rows))
    }

    pub(super) fn overview(title: String, rows: Vec<(String, Choice)>) -> Self {
        Self {
            title,
            rows,
            index: 0,
        }
    }
    pub(super) fn checklist(s: &Snapshot) -> Result<Self> {
        ensure!(
            s.editable()
                && s.inventory
                    .resources
                    .iter()
                    .any(|r| Some(r.id) == s.id() && r.media == "text/markdown"),
            "请选择本范围内已保存的 Markdown 文档"
        );
        let rows: Vec<_> = prose(&s.body)
            .filter(|(_, line)| {
                matches!(
                    line.as_bytes(),
                    [b'-' | b'*', b' ', b'[', b' ' | b'x' | b'X', b']', b' ', ..]
                )
            })
            .map(|(offset, line)| (escaped(line), Choice::Toggle(offset + 3)))
            .collect();
        ensure!(!rows.is_empty(), "当前文档没有可勾选的清单项");
        Ok(Self {
            title: "勾选正文清单 · 保存后只修改文档，不改变工作状态".into(),
            rows,
            index: 0,
        })
    }
    pub(super) fn key(&mut self, event: Event) -> Option<Choice> {
        let Event::Key(key) = event else {
            return None;
        };
        if key.code == KeyCode::Enter && key.kind == KeyEventKind::Press {
            return self.rows.get(self.index).map(|(_, choice)| choice.clone());
        }
        move_cursor(&mut self.index, self.rows.len(), key.code);
        None
    }
    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let [title, rest] = Layout::vertical([Length(1), Min(1)]).areas(area);
        frame.render_widget(Span::styled(self.title.as_str(), theme.accent()), title);
        if self.rows.is_empty() {
            frame.render_widget(Span::styled(" 当前暂无可见内容", theme.muted()), rest);
            return;
        }
        let start = (self.index + 1).saturating_sub(usize::from(rest.height));
        for (row, (i, (name, _))) in rest.rows().zip(self.rows.iter().enumerate().skip(start)) {
            frame.render_widget(
                Paragraph::new(name.as_str()).style(if i == self.index {
                    theme.selected()
                } else {
                    theme.secondary()
                }),
                row,
            );
        }
    }
}
