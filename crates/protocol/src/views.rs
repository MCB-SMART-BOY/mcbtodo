use std::{collections::HashSet, sync::Arc};

use mcbtodo_domain::{CalendarItem, OutlineItem, WorkUnitGraphNode, time::DateSpan};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ProtocolError, ProtocolError::InvalidViews, Request, Response};

/// Positions are zero-based. Removals identify an old position and UUID.
/// Inserts and replacements use final positions. A move removes and reinserts
/// the same UUID. Unmentioned rows retain their order. A complete calendar
/// starts with CalendarClear, even when empty. Sparse updates use CalendarReplace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewRow {
    Graph {
        index: usize,
        item: WorkUnitGraphNode,
    },
    /// A flag-only graph patch, in increasing index order. Requires a
    /// matching base and cannot accompany other kinds of graph rows.
    GraphState {
        index: usize,
        id: Uuid,
        status: mcbtodo_domain::WorkUnitStatus,
        blocked: bool,
    },
    GraphInsert {
        index: usize,
        item: WorkUnitGraphNode,
    },
    GraphRemove {
        index: usize,
        id: Uuid,
    },
    Outline {
        index: usize,
        item: OutlineItem,
    },
    OutlineInsert {
        index: usize,
        item: OutlineItem,
    },
    OutlineRemove {
        index: usize,
        id: Uuid,
    },
    CalendarClear,
    Calendar(CalendarItem),
    /// An existing position, bound to both document and recurrence identity.
    CalendarReplace {
        index: usize,
        item: CalendarItem,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Scope {
    timezone: String,
    window: DateSpan,
    version: Uuid,
}

/// The last complete, validated set of views for one daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewCache {
    scope: Option<Scope>,
    graph_version: Option<Uuid>,
    graph: Vec<WorkUnitGraphNode>,
    graph_ids: HashSet<Uuid>,
    outline: Arc<Vec<OutlineItem>>,
    outline_ids: HashSet<Uuid>,
    calendar: Vec<CalendarItem>,
}

impl ViewCache {
    pub fn graph(&self) -> &[WorkUnitGraphNode] {
        &self.graph
    }

    /// The last version that changed graph rows. Unrelated changes leave
    /// client-side graph indices valid.
    pub fn graph_version(&self) -> Option<Uuid> {
        self.graph_version
    }

    pub fn outline(&self) -> &[OutlineItem] {
        &self.outline
    }

    /// A rendering or search operation can hold the rows without copying them.
    pub fn shared_outline(&self) -> Arc<Vec<OutlineItem>> {
        Arc::clone(&self.outline)
    }

    pub fn calendar(&self) -> &[CalendarItem] {
        &self.calendar
    }

    pub fn version(&self) -> Option<Uuid> {
        self.scope.as_ref().map(|scope| scope.version)
    }

    fn base(&self, timezone: &str, window: DateSpan) -> Option<Uuid> {
        self.scope
            .as_ref()
            .filter(|scope| scope.timezone == timezone && scope.window == window)
            .map(|scope| scope.version)
    }

    pub fn request(&self, timezone: &str, window: DateSpan) -> Request {
        Request::Views {
            timezone: timezone.to_owned(),
            start: window.start(),
            through: window.through(),
            base: self.base(timezone, window),
        }
    }

    /// Apply a complete reply to a request made with this cache. Validate only
    /// the incoming rows before changing anything, so sparse patches stay sparse.
    pub fn apply(&mut self, request: &Request, response: Response) -> Result<(), ProtocolError> {
        let Request::Views {
            timezone,
            start,
            through,
            base: requested,
        } = request
        else {
            return Err(InvalidViews("expected a views request"));
        };
        let Response::Views {
            base,
            version,
            rows,
            more: false,
        } = response
        else {
            return Err(InvalidViews("expected a complete views response"));
        };
        let window = DateSpan::new(*start, *through).map_err(|_| InvalidViews("invalid window"))?;
        if *requested != self.base(timezone, window) || (base.is_some() && base != *requested) {
            return Err(InvalidViews("stale or mismatched base"));
        }
        if base == Some(version) {
            return if rows.is_empty() {
                Ok(())
            } else {
                Err(InvalidViews("changed rows at the same version"))
            };
        }
        let mut graph = Changes::new();
        let mut flags = Vec::new();
        let mut outline = Changes::new();
        let mut calendar = None;
        let mut replacements = Vec::new();
        for row in rows {
            match row {
                ViewRow::Graph { index, item } => graph.replaced.push((index, item)),
                ViewRow::GraphState {
                    index,
                    id,
                    status,
                    blocked,
                } => {
                    if base.is_none()
                        || self.graph.get(index).map(|node| node.id) != Some(id)
                        || flags.last().is_some_and(|&(i, _)| i >= index)
                    {
                        return Err(InvalidViews("invalid graph flag or missing base"));
                    }
                    flags.push((index, (status, blocked)));
                }
                ViewRow::GraphInsert { index, item } => graph.inserted.push((index, item)),
                ViewRow::GraphRemove { index, id } => graph.removed.push((index, id)),
                ViewRow::Outline { index, item } => outline.replaced.push((index, item)),
                ViewRow::OutlineInsert { index, item } => outline.inserted.push((index, item)),
                ViewRow::OutlineRemove { index, id } => outline.removed.push((index, id)),
                ViewRow::CalendarReplace { index, item } => {
                    if base.is_none()
                        || calendar.is_some()
                        || replacements
                            .last()
                            .is_some_and(|&(prior, _)| prior >= index)
                        || !self.calendar.get(index).is_some_and(|old| {
                            (old.id, old.occurrence_key) == (item.id, item.occurrence_key)
                        })
                    {
                        return Err(InvalidViews("invalid calendar position or identity"));
                    }
                    replacements.push((index, item));
                }
                ViewRow::CalendarClear if calendar.is_none() && replacements.is_empty() => {
                    calendar = Some(Vec::new())
                }
                ViewRow::Calendar(item) => calendar
                    .as_mut()
                    .ok_or(InvalidViews("missing calendar clear"))?
                    .push(item),
                _ => return Err(InvalidViews("invalid calendar replacement")),
            }
        }
        let scope = Some(Scope {
            timezone: timezone.clone(),
            window,
            version,
        });
        if base.is_none() {
            let calendar = calendar.ok_or(InvalidViews("reset requires a calendar replacement"))?;
            let (graph, graph_ids) = graph.into_reset(|item| item.id)?;
            let (outline, outline_ids) = outline.into_reset(|item| item.id)?;
            if self.version() == Some(version) {
                if *requested != Some(version)
                    || graph != self.graph
                    || outline != *self.outline
                    || calendar != self.calendar
                {
                    return Err(InvalidViews("conflicting reset for the same version"));
                }
                return Ok(());
            }
            *self = Self {
                scope,
                graph_version: Some(version),
                graph,
                graph_ids,
                outline: Arc::new(outline),
                outline_ids,
                calendar,
            };
            return Ok(());
        }
        if !flags.is_empty() && !graph.is_empty() {
            return Err(InvalidViews("graph flags mixed with full graph rows"));
        }
        graph.validate(&self.graph, &self.graph_ids, |item| item.id)?;
        outline.validate(&self.outline, &self.outline_ids, |item| item.id)?;
        if !flags.is_empty() {
            for (index, (status, blocked)) in flags {
                self.graph[index].status = status;
                self.graph[index].blocked = blocked;
            }
            self.graph_version = Some(version);
        } else if !graph.is_empty() {
            graph.install(&mut self.graph, &mut self.graph_ids, |item| item.id);
            self.graph_version = Some(version);
        }
        if !outline.is_empty() {
            outline.install(
                Arc::make_mut(&mut self.outline),
                &mut self.outline_ids,
                |item| item.id,
            );
        }
        for (index, item) in replacements {
            self.calendar[index] = item;
        }
        if let Some(calendar) = calendar {
            self.calendar = calendar;
        }
        self.scope = scope;
        Ok(())
    }
}

struct Changes<T> {
    removed: Vec<(usize, Uuid)>,
    inserted: Vec<(usize, T)>,
    replaced: Vec<(usize, T)>,
}

impl<T> Changes<T> {
    fn new() -> Self {
        Self {
            removed: Vec::new(),
            inserted: Vec::new(),
            replaced: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.inserted.is_empty() && self.replaced.is_empty()
    }

    fn into_reset(self, id: impl Fn(&T) -> Uuid) -> Result<(Vec<T>, HashSet<Uuid>), ProtocolError> {
        if !self.removed.is_empty() || !self.inserted.is_empty() {
            return Err(InvalidViews("structural operation in a reset"));
        }
        let mut items = Vec::with_capacity(self.replaced.len());
        let mut ids = HashSet::with_capacity(self.replaced.len());
        for (index, item) in self.replaced {
            if index != items.len() || !ids.insert(id(&item)) {
                return Err(InvalidViews("invalid or duplicate reset row"));
            }
            items.push(item);
        }
        Ok((items, ids))
    }

    fn validate(
        &mut self,
        old: &[T],
        ids: &HashSet<Uuid>,
        id: impl Fn(&T) -> Uuid,
    ) -> Result<(), ProtocolError> {
        self.removed.sort_unstable_by_key(|r| r.0);
        self.inserted.sort_unstable_by_key(|r| r.0);
        self.replaced.sort_unstable_by_key(|r| r.0);
        let mut removed = HashSet::new();
        for &(index, expected) in &self.removed {
            if old.get(index).map(&id) != Some(expected) || !removed.insert(expected) {
                return Err(InvalidViews("invalid or duplicate removal"));
            }
        }
        let len = old.len() - self.removed.len() + self.inserted.len();
        let mut added = HashSet::new();
        let mut last = None;
        for (index, item) in &self.inserted {
            let key = id(item);
            if *index >= len
                || last == Some(*index)
                || !added.insert(key)
                || (ids.contains(&key) && !removed.contains(&key))
            {
                return Err(InvalidViews("invalid or duplicate insertion"));
            }
            last = Some(*index);
        }
        // Merge the three sorted lists to map each replacement back to its
        // original UUID without scanning any untouched prefix or suffix.
        let (mut ins, mut del) = (0, 0);
        let mut previous = None;
        for (index, item) in &self.replaced {
            while self.inserted.get(ins).is_some_and(|r| r.0 < *index) {
                ins += 1;
            }
            if *index >= len
                || previous == Some(*index)
                || self.inserted.get(ins).is_some_and(|r| r.0 == *index)
            {
                return Err(InvalidViews("invalid or duplicate replacement"));
            }
            while self
                .removed
                .get(del)
                .is_some_and(|r| r.0 <= *index - ins + del)
            {
                del += 1;
            }
            if old.get(*index - ins + del).map(&id) != Some(id(item)) {
                return Err(InvalidViews("replacement changes identity"));
            }
            previous = Some(*index);
        }
        Ok(())
    }

    fn install(self, items: &mut Vec<T>, ids: &mut HashSet<Uuid>, id: impl Fn(&T) -> Uuid) {
        for &(_, key) in &self.removed {
            ids.remove(&key);
        }
        for (_, item) in &self.inserted {
            ids.insert(id(item));
        }
        match (self.removed.len(), self.inserted.len()) {
            (0, 0) => {}
            (1, 0) => {
                items.remove(self.removed[0].0);
            }
            (0, 1) => {
                let (index, item) = self.inserted.into_iter().next().unwrap();
                items.insert(index, item);
            }
            (1, 1) => {
                // A single move touches only the interval between positions.
                let from = self.removed[0].0;
                let (to, item) = self.inserted.into_iter().next().unwrap();
                if from < to {
                    items[from..=to].rotate_left(1);
                } else {
                    items[to..=from].rotate_right(1);
                }
                items[to] = item;
            }
            _ => {
                // Merge the affected suffix once, even for a large reorder.
                let start = self
                    .removed
                    .first()
                    .map_or(items.len(), |r| r.0)
                    .min(self.inserted.first().map_or(items.len(), |r| r.0));
                let mut deletions = self.removed.into_iter().peekable();
                let mut additions = self.inserted.into_iter().peekable();
                for (offset, item) in items.split_off(start).into_iter().enumerate() {
                    if deletions.next_if(|r| r.0 == start + offset).is_some() {
                        continue;
                    }
                    while let Some((_, inserted)) = additions.next_if(|r| r.0 == items.len()) {
                        items.push(inserted);
                    }
                    items.push(item);
                }
                items.extend(additions.map(|(_, item)| item));
            }
        }
        for (index, item) in self.replaced {
            items[index] = item;
        }
    }
}

type Edits<T> = (Vec<(usize, T)>, Vec<(usize, Uuid)>, Vec<usize>);
type GraphEdits = (
    Vec<(usize, WorkUnitGraphNode)>,
    Vec<(usize, Uuid)>,
    Vec<usize>,
    Vec<(usize, Uuid, mcbtodo_domain::WorkUnitStatus, bool)>,
);

/// Encode changed rows, original removals, final insertion indices and
/// (for an unchanged graph layout) status and blocking flags.
pub fn view_patch(
    graph: GraphEdits,
    outline: Edits<OutlineItem>,
    calendar: Option<Vec<CalendarItem>>,
    replacements: Vec<(usize, CalendarItem)>,
) -> Result<Vec<ViewRow>, ProtocolError> {
    if calendar.is_some() && !replacements.is_empty() {
        return Err(InvalidViews("calendar reset mixed with position changes"));
    }
    let (graph, graph_removed, graph_inserted, flags) = graph;
    if !flags.is_empty()
        && !(graph.is_empty() && graph_removed.is_empty() && graph_inserted.is_empty())
    {
        return Err(InvalidViews("graph flags mixed with full graph rows"));
    }
    let (outline, outline_removed, outline_inserted) = outline;
    let mut gi = graph_inserted.iter().copied().collect::<HashSet<_>>();
    let mut oi = outline_inserted.iter().copied().collect::<HashSet<_>>();
    if gi.len() != graph_inserted.len() || oi.len() != outline_inserted.len() {
        return Err(InvalidViews("duplicate insertion index"));
    }
    let mut rows = Vec::with_capacity(
        graph.len()
            + flags.len()
            + outline.len()
            + graph_removed.len()
            + outline_removed.len()
            + replacements.len()
            + calendar.as_ref().map_or(0, |items| items.len() + 1),
    );
    rows.extend(
        graph_removed
            .into_iter()
            .map(|(index, id)| ViewRow::GraphRemove { index, id }),
    );
    rows.extend(
        outline_removed
            .into_iter()
            .map(|(index, id)| ViewRow::OutlineRemove { index, id }),
    );
    rows.extend(
        flags
            .into_iter()
            .map(|(index, id, status, blocked)| ViewRow::GraphState {
                index,
                id,
                status,
                blocked,
            }),
    );
    rows.extend(graph.into_iter().map(|(index, item)| {
        if gi.remove(&index) {
            ViewRow::GraphInsert { index, item }
        } else {
            ViewRow::Graph { index, item }
        }
    }));
    rows.extend(outline.into_iter().map(|(index, item)| {
        if oi.remove(&index) {
            ViewRow::OutlineInsert { index, item }
        } else {
            ViewRow::Outline { index, item }
        }
    }));
    if !gi.is_empty() || !oi.is_empty() {
        return Err(InvalidViews("missing inserted row"));
    }
    rows.extend(
        replacements
            .into_iter()
            .map(|(index, item)| ViewRow::CalendarReplace { index, item }),
    );
    if let Some(items) = calendar {
        rows.push(ViewRow::CalendarClear);
        rows.extend(items.into_iter().map(ViewRow::Calendar));
    }
    Ok(rows)
}

/// Encode a full observation or its replacement rows in a stable order.
pub fn view_rows(
    graph: Vec<(usize, WorkUnitGraphNode)>,
    outline: Vec<(usize, OutlineItem)>,
    calendar: Option<Vec<CalendarItem>>,
) -> Vec<ViewRow> {
    view_patch(
        (graph, vec![], vec![], vec![]),
        (outline, vec![], vec![]),
        calendar,
        Vec::new(),
    )
    .expect("a replacement has no insertion indices")
}
