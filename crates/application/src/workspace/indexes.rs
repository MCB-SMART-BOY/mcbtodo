//! Each index consumes the same published impacts, with its own cursor.
//! Catch-up uses the union of touched keys and reads only their final values.
use super::*;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use mcbtodo_domain::{MAX_DONE_TARGETS, workspace::TimeBlock};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Subscriber<T> {
    index: T,
    pending: Option<Pending>,
    pub(super) progress: Option<Progress>,
}

// Bound resident work by distinct keys, independently of the number or
// size of audit records retained in the external replay window.
pub(super) const MAX_PENDING: usize = 4096;

struct Pending {
    through: Cursor,
    ids: Vec<Id>,
}

impl Pending {
    fn compact(&mut self) {
        self.ids.sort_unstable();
        self.ids.dedup();
    }
}

pub(super) trait Index: Default {
    fn remove(&mut self, id: Id) -> Result<()>;
    fn refresh(&mut self, state: &State, item: &WorkItem) -> Result<()>;
}

impl<T: Index> Subscriber<T> {
    pub(super) fn track(&mut self, base: &Cursor, head: &Cursor, ids: Vec<Id>) {
        let Some(p) = &mut self.progress else { return };
        let last = self.pending.as_ref().map_or(&p.cursor, |q| &q.through);
        if last != base {
            // Stay behind until catch_up rebuilds. Never bridge a missing batch.
            self.pending = None;
            return;
        }
        if self.pending.is_none() && ids.is_empty() {
            p.cursor.clone_from(head);
            p.batches += 1;
            return;
        }
        // Adopt the classified vector directly on the first edit. Compact
        // only before a read or under pressure, never once per successor.
        if let Some(pending) = &mut self.pending {
            pending.through.clone_from(head);
            pending.ids.extend(ids);
        } else {
            self.pending = Some(Pending {
                through: head.clone(),
                ids,
            });
        }
        if let Some(pending) = &mut self.pending
            && pending.ids.len() > MAX_PENDING
        {
            pending.compact();
            if pending.ids.len() > MAX_PENDING {
                self.pending = None;
            }
        }
    }

    pub(super) fn catch_up(&mut self, state: &State, head: &Cursor) -> Result<&T> {
        if self.progress.as_ref().is_some_and(|p| p.cursor == *head) {
            return Ok(&self.index);
        }
        // Only install progress after every key succeeded. A partial failure
        // invalidates this index alone and forces a clean build on next read.
        let mut p = self.progress.take();
        if let (Some(progress), Some(mut pending)) = (p.as_mut(), self.pending.take())
            && pending.through == *head
        {
            pending.compact();
            for &id in &pending.ids {
                match state.item(id) {
                    Some(w) => self.index.refresh(state, w)?,
                    None => self.index.remove(id)?,
                }
            }
            progress.batches += head.seq - progress.cursor.seq;
            progress.refreshed_items += pending.ids.len() as u64;
            progress.cursor = head.clone();
        } else {
            let mut index = T::default();
            let mut count = 0;
            for w in state.items() {
                index.refresh(state, w)?;
                count += 1;
            }
            self.index = index;
            let progress = p.get_or_insert_with(|| Progress {
                cursor: head.clone(),
                batches: 0,
                rebuilds: 0,
                refreshed_items: 0,
            });
            progress.rebuilds += 1;
            progress.refreshed_items += count;
            progress.cursor = head.clone();
        }
        self.progress = p;
        Ok(&self.index)
    }
}

#[derive(Default)]
pub(super) struct Titles {
    names: BTreeMap<String, BTreeSet<Id>>,
    previous: BTreeMap<Id, String>,
}

impl Index for Titles {
    fn remove(&mut self, id: Id) -> Result<()> {
        if let Some(old) = self.previous.remove(&id) {
            let prior = self.names.get_mut(&old).context("missing title index")?;
            ensure!(prior.remove(&id), "missing title association");
            if prior.is_empty() {
                self.names.remove(&old);
            }
        }
        Ok(())
    }
    fn refresh(&mut self, _: &State, w: &WorkItem) -> Result<()> {
        self.remove(w.id)?;
        self.previous.insert(w.id, w.title.clone());
        self.names.entry(w.title.clone()).or_default().insert(w.id);
        Ok(())
    }
}

impl Subscriber<Titles> {
    pub(super) fn resolve<'a>(
        &mut self,
        targets: &[String],
        scope: Option<Id>,
        state: &'a State,
        head: &Cursor,
        strict: bool,
    ) -> Result<Vec<&'a WorkItem>> {
        if !(1..=MAX_DONE_TARGETS).contains(&targets.len()) {
            return Err(FailureCode::InvalidRequest).context("expected 1 to 1024 targets");
        }
        targets
            .iter()
            .map(|target| {
                let id = match target.parse::<Id>() {
                    Ok(id) => id,
                    Err(_) => {
                        let index = self.catch_up(state, head)?;
                        let mut visible = index
                            .names
                            .get(target)
                            .into_iter()
                            .flatten()
                            .filter(|&&id| state.visible(scope, id, strict));
                        let found = *visible
                            .next()
                            .context(FailureCode::InvalidRequest)
                            .context("unknown title in scope")?;
                        if visible.next().is_some() {
                            return Err(FailureCode::InvalidRequest)
                                .context("ambiguous title in scope, use the work UUID");
                        }
                        found
                    }
                };
                if !state.visible(scope, id, strict) {
                    return Err(FailureCode::InvalidRequest).context("unknown work item in scope");
                }
                state.item(id).context("unknown work item")
            })
            .collect()
    }
}

type Order = (bool, Option<NaiveDate>, String);
#[derive(Default)]
pub(super) struct Readiness {
    pub(super) next: BTreeSet<(Order, Id)>,
    ready: BTreeMap<Id, Order>,
}
impl Index for Readiness {
    fn remove(&mut self, id: Id) -> Result<()> {
        if let Some(key) = self.ready.remove(&id) {
            ensure!(self.next.remove(&(key, id)), "missing ready work");
        }
        Ok(())
    }
    fn refresh(&mut self, state: &State, w: &WorkItem) -> Result<()> {
        self.remove(w.id)?;
        if state.ready(w.id) {
            let key = (w.due.is_none(), w.due, w.title.clone());
            self.next.insert((key.clone(), w.id));
            self.ready.insert(w.id, key);
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Slot {
    due: Option<NaiveDate>,
    blocks: Vec<TimeBlock>,
    inbox: bool,
    active: bool,
}

#[derive(Default)]
pub(super) struct Calendar {
    slots: BTreeMap<Id, Slot>,
    pub(super) inbox: BTreeSet<Id>,
    due: BTreeSet<(NaiveDate, Id)>,
    occupied: BTreeSet<(NaiveDate, Id)>,
    undated: BTreeSet<Id>,
    ends: BTreeSet<(DateTime<Utc>, Id)>,
}

fn assign<K: Ord>(keys: &mut BTreeSet<K>, key: K, insert: bool) {
    if insert {
        keys.insert(key);
    } else {
        keys.remove(&key);
    }
}

impl Calendar {
    // UTC date buckets narrow candidates for arbitrary local days, including
    // DST boundaries. A block is bounded by the domain to 366 days.
    fn update(&mut self, id: Id, slot: &Slot, insert: bool) {
        if slot.inbox {
            assign(&mut self.inbox, id, insert);
        } else if slot.active {
            if let Some(due) = slot.due {
                assign(&mut self.due, (due, id), insert);
            }
            if let Some(last) = slot.blocks.iter().map(|b| b.end).max() {
                assign(&mut self.ends, (last, id), insert);
            } else {
                assign(&mut self.undated, id, insert);
            }
            for block in &slot.blocks {
                for day in
                    block.start.date_naive().iter_days().take_while(|day| {
                        *day <= (block.end - Duration::nanoseconds(1)).date_naive()
                    })
                {
                    assign(&mut self.occupied, (day, id), insert);
                }
            }
        }
    }
    pub(super) fn review(&self, date: NaiveDate, start: DateTime<Utc>) -> BTreeSet<Id> {
        self.undated
            .iter()
            .copied()
            .chain(self.ends.range(..=(start, Id::max())).map(|e| e.1))
            .chain(self.due.range(..(date, Id::nil())).map(|d| d.1))
            .collect()
    }
    pub(super) fn span(
        &self,
        date: NaiveDate,
        through: NaiveDate,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> BTreeSet<Id> {
        self.due
            .range((date, Id::nil())..=(through, Id::max()))
            .map(|d| d.1)
            .chain(self.overlaps(start, end))
            .collect()
    }

    pub(super) fn overlaps(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> impl Iterator<Item = Id> + '_ {
        let last = (end - Duration::nanoseconds(1)).date_naive();
        self.occupied
            .range((start.date_naive(), Id::nil())..=(last, Id::max()))
            .filter_map(move |&(_, id)| {
                self.slots[&id]
                    .blocks
                    .iter()
                    .any(|b| b.start < end && b.end > start)
                    .then_some(id)
            })
    }
}
impl Index for Calendar {
    fn remove(&mut self, id: Id) -> Result<()> {
        if let Some(old) = self.slots.remove(&id) {
            self.update(id, &old, false);
        }
        Ok(())
    }
    fn refresh(&mut self, _: &State, w: &WorkItem) -> Result<()> {
        let slot = Slot {
            due: w.due,
            blocks: w.blocks().collect(),
            inbox: w.inbox,
            active: w.status.is_active(),
        };
        self.remove(w.id)?;
        self.update(w.id, &slot, true);
        self.slots.insert(w.id, slot);
        Ok(())
    }
}

#[cfg(all(test, feature = "meros-graph"))]
impl Subscriber<Titles> {
    pub(super) fn forget_title(&mut self, name: &str) {
        self.index.names.remove(name);
    }
}
