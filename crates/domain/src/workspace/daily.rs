//! The frequent path keeps one candidate per affected item and one final
//! decision per dependency pair. Mixed ownership edits use the full candidate.
use super::*;
use chrono::{Datelike, Duration};

/// Keep only the value owned by the edit. A creation additionally owns the
/// exact outgoing dependency identities inserted with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Previous {
    Absent {
        home: Id,
        dependencies: Vec<(Id, Id)>,
    },
    Title(String),
    Due(Option<NaiveDate>),
    Block(Option<TimeBlock>),
    Segments(Vec<TimeBlock>),
    Inbox(bool),
}

impl State {
    pub(super) fn direct_effect(
        &self,
        actions: &[Action],
        changes: &[Change],
    ) -> Option<access::Effect> {
        let Change::Item(work) = changes.last()? else {
            return None;
        };
        let previous = match actions {
            [Action::Add { id, .. }, tail @ ..]
                if tail.is_empty()
                    || matches!(tail, [Action::Inbox { id: target, present: true }] if id == target) =>
            {
                let dependencies = changes
                    .iter()
                    .filter_map(|c| match c {
                        Change::Relation(r) => Some((r.target, r.id)),
                        _ => None,
                    })
                    .collect();
                Previous::Absent {
                    home: work.home,
                    dependencies,
                }
            }
            [Action::Edit { .. }] => Previous::Title(self.item(work.id)?.title.clone()),
            [Action::Due { .. }] => Previous::Due(self.item(work.id)?.due),
            [Action::Schedule { .. }] => Previous::Block(self.item(work.id)?.block),
            [Action::Segments { .. }] => Previous::Segments(self.item(work.id)?.blocks().collect()),
            [Action::Inbox { .. }] => Previous::Inbox(self.item(work.id)?.inbox),
            _ => return None,
        };
        Some(access::Effect::Direct {
            item: work.id,
            revision: work.rev,
            previous,
        })
    }

    pub(super) fn undo_direct(
        &self,
        plan: &mut Plan,
        id: Id,
        revision: u64,
        previous: &Previous,
    ) -> Valid<()> {
        check(
            self.item(id).is_some_and(|w| w.rev == revision),
            "work changed since commit",
        )?;
        let action = match previous {
            Previous::Absent { home, dependencies } => {
                let removals = self.facts.withdraw_creation(id, *home, dependencies)?;
                self.edit(plan, &[], &BTreeMap::new(), removals)?;
                plan.receipt.effect = Some(access::Effect::Withdrawn {
                    item: id,
                    home: *home,
                    dependencies: dependencies.clone(),
                });
                return Ok(());
            }
            Previous::Title(title) => Action::Edit {
                id,
                title: title.clone(),
            },
            Previous::Due(due) => Action::Due { id, due: *due },
            Previous::Block(block) => Action::Schedule { id, block: *block },
            Previous::Segments(blocks) => Action::Segments {
                id,
                blocks: blocks.clone(),
            },
            Previous::Inbox(present) => Action::Inbox {
                id,
                present: *present,
            },
        };
        self.edit(plan, &[action], &BTreeMap::new(), vec![])
    }
}

impl TimeBlock {
    pub(super) fn validate(self) -> Valid<()> {
        let years = 1..=9999;
        check(
            years.contains(&self.start.year())
                && years.contains(&self.end.year())
                && self.start.timestamp_subsec_nanos() < 1_000_000_000
                && self.end.timestamp_subsec_nanos() < 1_000_000_000,
            "expected UTC instants in years 1..9999 without leap seconds",
        )?;
        check(
            self.start < self.end && self.end - self.start <= Duration::days(366),
            "expected a positive work interval of at most 366 days",
        )
    }
}

impl WorkItem {
    /// Every half-open appointment on this single item, in stable user order.
    pub fn blocks(&self) -> impl Iterator<Item = TimeBlock> + '_ {
        self.block
            .into_iter()
            .chain(self.extra_blocks.iter().copied())
    }

    /// All intervals touching the given civil date. Endpoints are half-open.
    pub fn blocks_on(
        &self,
        date: NaiveDate,
        zone: chrono_tz::Tz,
    ) -> impl Iterator<Item = TimeBlock> + '_ {
        self.blocks().filter(move |b| {
            b.start.with_timezone(&zone).date_naive() <= date
                && (b.end - Duration::nanoseconds(1))
                    .with_timezone(&zone)
                    .date_naive()
                    >= date
        })
    }

    /// The containing interval, or the nearest interval for an early/late start.
    pub fn planned_at(&self, at: chrono::DateTime<chrono::Utc>) -> Option<TimeBlock> {
        self.blocks().min_by_key(|b| {
            if at < b.start {
                b.start - at
            } else if at >= b.end {
                at - b.end + chrono::Duration::nanoseconds(1)
            } else {
                chrono::Duration::zero()
            }
        })
    }

    pub(super) fn executable(&self) -> bool {
        !self.inbox
            && matches!(
                self.status,
                WorkItemStatus::Todo | WorkItemStatus::InProgress
            )
    }

    pub(super) fn new(id: Id, home: Id, title: &str) -> Self {
        Self {
            id,
            home,
            rev: 1,
            title: title.to_owned(),
            status: WorkItemStatus::Todo,
            inbox: false,
            due: None,
            block: None,
            extra_blocks: vec![],
            execution: Execution::default(),
        }
    }

    pub(super) fn validate(&self) -> Valid<()> {
        label(&self.title)?;
        let years = 1..=9999;
        if let Some(date) = self.due {
            check(years.contains(&date.year()), "due date out of range")?;
        }
        check(
            self.block.is_some() || self.extra_blocks.is_empty(),
            "missing first work interval",
        )?;
        check(
            self.extra_blocks.len() < 32,
            "at most 32 intervals per work item",
        )?;
        for (index, block) in self.blocks().enumerate() {
            block.validate()?;
            check(
                self.blocks()
                    .take(index)
                    .all(|other| other.end <= block.start || block.end <= other.start),
                "overlapping intervals on the same work item",
            )?;
        }
        self.execution.validate()?;
        check(
            !self.inbox
                || (self.status == WorkItemStatus::Todo
                    && self.due.is_none()
                    && self.block.is_none()),
            "inbox work must be unscheduled, undated and pending",
        )
    }

    pub(super) fn edit(&mut self, action: &Action) -> Valid<()> {
        match action {
            Action::Edit { title, .. } => self.title.clone_from(title),
            Action::Due { due, .. } => self.due = *due,
            Action::Schedule { block, .. } => {
                check(self.status.is_active(), "cannot schedule inactive work")?;
                check(
                    block.is_some() || self.extra_blocks.is_empty(),
                    "multiple intervals: edit segments explicitly",
                )?;
                self.block = *block;
            }
            Action::Segments { blocks, .. } => {
                check(self.status.is_active(), "cannot schedule inactive work")?;
                self.block = blocks.first().copied();
                self.extra_blocks = blocks.iter().skip(1).copied().collect();
            }
            Action::Inbox { present, .. } => self.inbox = *present,
            _ => unreachable!(),
        }
        Ok(())
    }
}

pub(super) fn validate_dependency(source: &WorkItem, target: &WorkItem) -> Valid<()> {
    check(
        !source.inbox && !target.inbox,
        "inbox work cannot have dependencies",
    )?;
    check(
        source.status != WorkItemStatus::Completed || target.status == WorkItemStatus::Completed,
        "completed work requires a completed prerequisite",
    )
}

fn requires(source: &WorkItem, target: Id) -> Relation {
    Relation {
        id: Id::new_v4(),
        home: source.home,
        rev: 1,
        kind: RelationKind::Requires,
        source: source.id,
        target,
        binding: None,
    }
}

impl State {
    pub(super) fn allow_reopen(&self, plan: &mut Plan, id: Id, batch: &BTreeSet<Id>) -> Valid<()> {
        for successor in self.dependents(id) {
            check(
                batch.contains(&successor) || !self.done(successor),
                "completed successor requires this item",
            )?;
            let count = self.count(plan, successor);
            *count += 1;
            if *count == 1 && self.facts.items[&successor].executable() {
                plan.reblocked.push(successor);
            }
        }
        Ok(())
    }

    pub(super) fn reopen(&self, plan: &mut Plan, items: &[Id], at: i64) -> Valid<()> {
        check(
            (1..=crate::MAX_DONE_TARGETS).contains(&items.len()),
            "invalid reopen batch length",
        )?;
        let batch: BTreeSet<_> = items.iter().copied().collect();
        let mut pending = Vec::with_capacity(batch.len());
        for &id in &batch {
            let rank = self
                .dag
                .position(id)
                .ok_or(Invalid::Rule("unknown work item"))?;
            if self.done(id) {
                self.allow_reopen(plan, id, &batch)?;
                pending.push((rank, id));
            } else {
                check(
                    self.facts.items[&id].status.is_active(),
                    "cannot reopen inactive work",
                )?;
            }
        }
        pending.sort_unstable();
        for (_, id) in pending.into_iter().rev() {
            plan.transition(&self.facts.items[&id], WorkItemStatus::Todo, at);
        }
        Ok(())
    }

    pub(super) fn dependency_change<'a>(
        &self,
        item: impl Fn(Id) -> Option<&'a WorkItem>,
        id: Id,
        prerequisite: Id,
        present: bool,
    ) -> Valid<Option<Change>> {
        let source = item(id).ok_or(Invalid::Rule("unknown work item"))?;
        let target = item(prerequisite).ok_or(Invalid::Rule("unknown prerequisite"))?;
        check(id != prerequisite, "self dependency")?;
        let previous = self.requirements.get(&(id, prerequisite));
        match (previous, present) {
            (None, true) => {
                validate_dependency(source, target)?;
                Ok(Some(Change::Relation(requires(source, prerequisite))))
            }
            (Some(key), false) => Ok(Some(Change::RemovedRelation(
                self.facts.relations[key].clone(),
            ))),
            _ => Ok(None),
        }
    }

    pub(super) fn plan_daily(&self, plan: &mut Plan, actions: &[Action]) -> Valid<bool> {
        let mut fields = BTreeMap::new();
        let mut edges = BTreeMap::new();
        let mut leaf = None;
        for action in actions {
            match action {
                Action::Edit { id, .. }
                | Action::Due { id, .. }
                | Action::Schedule { id, .. }
                | Action::Segments { id, .. }
                | Action::Inbox { id, .. } => {
                    let row = match fields.entry(*id) {
                        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::btree_map::Entry::Vacant(e) => e.insert(
                            self.item(*id)
                                .ok_or(Invalid::Rule("unknown work item"))?
                                .clone(),
                        ),
                    };
                    row.edit(action)?;
                }
                Action::Add {
                    id,
                    home,
                    title,
                    requires,
                } if leaf.is_none() => {
                    check(
                        self.facts.available(*id),
                        "duplicate or nil business identity",
                    )?;
                    fields.insert(*id, WorkItem::new(*id, *home, title));
                    leaf = Some((*id, requires));
                }
                Action::Require {
                    id,
                    prerequisite,
                    present,
                } => {
                    edges.insert((*id, *prerequisite), *present);
                }
                _ => return Ok(false),
            }
        }
        let current = |key| fields.get(&key).or_else(|| self.item(key));
        if let Some((id, deps)) = leaf {
            // A separate graph edit could make the new node an internal node.
            if !edges.is_empty() {
                return Ok(false);
            }
            let item = &fields[&id];
            check(
                self.facts.scopes.contains_key(&item.home),
                "missing work home",
            )?;
            let mut seen = BTreeSet::new();
            for &target in deps {
                check(target != id, "self dependency")?;
                check(seen.insert(target), "duplicate prerequisite")?;
                let prior = current(target).ok_or(Invalid::Rule("unknown prerequisite"))?;
                validate_dependency(item, prior)?;
                if prior.status != WorkItemStatus::Completed {
                    *self.count(plan, id) += 1;
                }
                plan.changes.push(Change::Relation(requires(item, target)));
            }
            plan.graph = Some(GraphChange::InsertLeaf(id, deps.clone()));
            plan.receipt.created.push(id);
        }
        if !edges.is_empty() {
            let mut add = Vec::new();
            let mut remove = Vec::new();
            for (&(id, prerequisite), &present) in &edges {
                let Some(change) = self.dependency_change(current, id, prerequisite, present)?
                else {
                    continue;
                };
                if let Change::RemovedRelation(ref r) = change {
                    check(
                        !self.collected.contains(&r.id),
                        "remove memberships before detaching a dependency",
                    )?;
                    remove.push((prerequisite, id));
                } else {
                    add.push((prerequisite, id));
                }
                if !self.done(prerequisite) {
                    let count = self.count(plan, id);
                    if present {
                        *count += 1;
                    } else {
                        *count -= 1;
                    }
                }
                plan.changes.push(change);
            }
            let delta = self
                .dag
                .plan_changes(remove, add)
                .map_err(crate::graph::graph_error)?;
            plan.graph = Some(GraphChange::Edges(delta));
        }
        for (id, mut item) in fields {
            item.validate()?;
            if let Some(old) = self.item(id) {
                if old == &item {
                    continue;
                }
                if item.inbox && !old.inbox {
                    // New edges were checked above. Every old edge touching
                    // an item returned to inbox must disappear in this batch.
                    check(
                        self.prerequisites(id)
                            .all(|p| edges.get(&(id, p)) == Some(&false))
                            && self
                                .dependents(id)
                                .all(|d| edges.get(&(d, id)) == Some(&false)),
                        "inbox work cannot have dependencies",
                    )?;
                }
                item.rev += 1;
            }
            plan.changes.push(Change::Item(item));
        }
        Ok(true)
    }
}
