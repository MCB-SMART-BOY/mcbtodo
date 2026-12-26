//! Read the selected revision only. Entries are independent resources;
//! older single-page notes remain individually addressable.
use super::*;
use mcbtodo_domain::workspace::service::Activity;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Reading {
    entries: Vec<Entry>,
    original: Option<Id>,
    pub(super) selected: Option<Entry>,
    pub(super) activity: Option<Result<Activity, String>>,
}

impl Reading {
    pub(super) fn read(
        desk: &Desk,
        inventory: &Environment,
        period: Period,
        sheet: Sheet,
        chosen: Option<Id>,
    ) -> Result<(Self, String)> {
        // The inventory authenticates the current desk and cursor. The
        // selected journal period is independent of its displayed workday.
        let scope = desk.scope;
        let mut reading = Self::default();
        let fixed = period.id(scope, sheet);
        let mut id = fixed;
        let mut version = if period.scale == Scale::Day && sheet == Sheet::Note {
            // A moved single-page note must not hide later independent entries.
            ensure!(
                inventory.scopes.iter().any(|s| s.id == scope),
                "工作范围不可见或已移除"
            );
            inventory
                .resources
                .iter()
                .find(|r| r.id == fixed && r.home == scope && r.media == "text/markdown")
                .map(|r| r.revision)
        } else {
            period.revision(inventory, scope, sheet)?
        };
        if period.scale == Scale::Day && sheet == Sheet::Note {
            reading.original = version.map(|_| fixed);
            reading.entries = Entry::visible(inventory, scope)
                .into_iter()
                .filter(|e| e.period == period)
                .collect();
            reading.selected = match chosen {
                Some(value) if value == fixed => None,
                Some(value) => Some(
                    *reading
                        .entries
                        .iter()
                        .find(|e| e.id == value)
                        .context("这篇记录已移动或无法读取")?,
                ),
                None => reading.entries.first().copied(),
            };
            if let Some(entry) = reading.selected {
                id = entry.id;
                version = entry.revision;
            }
        }
        let body = match version {
            Some(revision) => desk.read_resource(id, revision)?,
            None => String::new(),
        };
        reading.activity = Some(desk.activity(period).map_err(|e| escaped(&e.to_string())));
        Ok((reading, body))
    }

    fn index(&self) -> usize {
        self.selected
            .and_then(|entry| self.entries.iter().position(|v| v.id == entry.id))
            .unwrap_or(self.entries.len())
    }

    fn len(&self) -> usize {
        self.entries.len() + usize::from(self.original.is_some())
    }

    pub(super) fn step(&self, forward: bool) -> Option<Id> {
        let len = self.len();
        if len < 2 {
            return None;
        }
        let index = (self.index() + if forward { 1 } else { len - 1 }) % len;
        self.entries.get(index).map(|e| e.id).or(self.original)
    }

    pub(super) fn caption(&self, desk: &Desk) -> Option<String> {
        let title = if let Some(entry) = self.selected {
            entry
                .created
                .with_timezone(&desk.zone)
                .format("%H:%M:%S")
                .to_string()
        } else if self.original.is_some() {
            "原有记录".into()
        } else {
            return None;
        };
        Some(format!(
            " {}/{}  {}  {}",
            self.index() + 1,
            self.len(),
            title,
            if self.len() > 1 {
                ", . 切换记录"
            } else {
                "i 新记录"
            }
        ))
    }
}

// Shorter periods retain their exact page addresses. The owner can inspect
// recent changes separately from completion events in the selected period.
pub(super) fn overview(s: &Snapshot, period: Period, desk: &Desk) -> links::Browser {
    use links::Choice;
    use mcbtodo_domain::{
        WorkItemStatus,
        workspace::{RelationKind, service::RecentKind},
    };
    use std::collections::{HashMap, HashSet};
    let (env, scope) = (&s.inventory, s.scope);
    let entries = Entry::visible(env, scope);
    let mut pages = HashSet::from(SHEETS.map(|sheet| period.id(scope, sheet)));
    pages.extend(entries.iter().filter(|e| e.period == period).map(|e| e.id));
    let scheduled = period.items(env, scope, desk.zone);
    let work: HashMap<_, _> = env.items.iter().map(|w| (w.id, w)).collect();
    let mut listed: HashSet<_> = scheduled.iter().map(|w| w.id).collect();
    let complete = scheduled
        .iter()
        .filter(|w| w.status == WorkItemStatus::Completed)
        .count();
    let mut rows = vec![];
    for w in &scheduled {
        let state = if w.status == WorkItemStatus::Completed {
            "✓"
        } else {
            "·"
        };
        rows.push((
            format!("本期安排  {state} {}  {}", code(w.id), escaped(&w.title)),
            Choice::Work(w.id),
        ));
    }
    for edge in &env.relations {
        if edge.kind == RelationKind::Describes
            && pages.contains(&edge.target)
            && let Some(w) = work.get(&edge.source)
            && !w.inbox
            && (w.status.is_active() || w.status == WorkItemStatus::Completed)
            && listed.insert(w.id)
        {
            rows.push((
                format!("仅关联本期记录  {}  {}", code(w.id), escaped(&w.title)),
                Choice::Work(w.id),
            ));
        }
    }
    let mut docs = period
        .related(env, scope)
        .into_iter()
        .map(|(p, sheet, _)| (p, sheet, p.id(scope, sheet)))
        .collect::<Vec<_>>();
    let mut dates = HashSet::new();
    for entry in entries {
        if period.contains(entry.period.start)
            && (period.scale == Scale::Day || dates.insert(entry.period.start))
        {
            docs.push((entry.period, Sheet::Note, entry.id));
        }
    }
    for sheet in SHEETS {
        if matches!(period.revision(env, scope, sheet), Ok(Some(_))) {
            docs.push((period, sheet, period.id(scope, sheet)));
        }
    }
    docs.sort_by_key(|(when, _, _)| std::cmp::Reverse(when.start));
    for (when, sheet, id) in docs {
        let title = env
            .labels
            .get(&id)
            .map_or_else(|| code(id), |name| escaped(name));
        rows.push((
            format!(
                "{} {}{}   {title}",
                when.start,
                when.scale.label(),
                sheet.label()
            ),
            Choice::Period(when, sheet, id),
        ));
    }
    let mut title = format!(
        "本期概览   安排 {} 项 · 当前完成 {complete}",
        scheduled.len()
    );
    if let Some(Ok(activity)) = &s.reading.activity {
        title.push_str(&format!(
            "    本期完成 {} 次 · 重开 {} 次",
            activity.completed, activity.reopened
        ));
        if activity.omitted > 0 {
            title.push_str(&format!(" · 另 {} 条未展示", activity.omitted));
        }
        for event in &activity.events {
            let date = chrono::DateTime::from_timestamp_micros(event.at_micros)
                .map(|t| {
                    t.with_timezone(&desk.zone)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let state = if event.status == WorkItemStatus::Completed {
                "完成"
            } else {
                "重开"
            };
            rows.push((
                format!(
                    "本期发生  {date}  {state}  {}",
                    directory::label(env, event.item)
                ),
                Choice::Work(event.item),
            ));
        }
        for recent in &activity.recent {
            let target = match recent.kind {
                RecentKind::WorkCreated | RecentKind::WorkUpdated => Choice::Work(recent.id),
                _ => Choice::Open(recent.id),
            };
            rows.push((
                format!(
                    "最近修改  #{}  {}",
                    recent.seq,
                    directory::label(env, recent.id)
                ),
                target,
            ));
        }
    }
    links::Browser::overview(title, rows)
}
