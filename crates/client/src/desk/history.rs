//! A window's edit history contains acknowledged intentions, never a Vault
//! snapshot. A replay is a new, scoped, authorized command against the live
//! cursor. A shared decision always goes through the normal preview again.
use super::*;
use mcbtodo_domain::workspace::{Previous, Receipt, access::Effect};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub label: String,
    /// Stable local number within this window and scope, not a Vault cursor.
    pub seq: u64,
    pub undone: bool,
    pub item: Option<Id>,
    pub plan: Option<Id>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Direction {
    Undo,
    Redo,
}

impl Direction {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Undo => "已撤回。",
            Self::Redo => "已重做。",
        }
    }
}

#[derive(Clone, Debug)]
enum Operation {
    Direct {
        action: Action,
        commit: Id,
        revision: u64,
        inverse: Option<Box<Action>>,
    },
    Plan {
        edits: Vec<Edit>,
        inverse: Option<Vec<(Id, FocusEdit)>>,
        local_changes: bool,
    },
}

#[derive(Clone, Debug)]
struct Step {
    entry: HistoryEntry,
    operation: Operation,
    // Expected revisions on the side from which this step will next run.
    revisions: BTreeMap<Id, u64>,
    // The other end of the step. Multiple undos can skip several local
    // revision numbers. Only reconnect an exactly matching neighbour.
    back: BTreeMap<Id, u64>,
}

#[derive(Default, Debug, Clone)]
pub(super) struct History {
    sequence: u64,
    applied: Vec<Arc<Step>>,
    reversed: Vec<Arc<Step>>,
    pending: Option<(Id, String, Direction)>,
}

impl History {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
    pub(super) fn discard_redo(&mut self) {
        self.reversed.clear();
        self.cancel();
    }
    fn stack(&self, d: Direction) -> &[Arc<Step>] {
        match d {
            Direction::Undo => &self.applied,
            Direction::Redo => &self.reversed,
        }
    }
    fn append(&mut self, mut step: Step) {
        self.sequence += 1;
        step.entry.seq = self.sequence;
        self.discard_redo();
        if self.applied.len() >= 100 {
            self.applied.remove(0);
        }
        if step.entry.undone {
            self.reversed.push(Arc::new(step));
        } else {
            self.applied.push(Arc::new(step));
        }
    }
    // Cross only revisions advanced by our own acknowledged write. A
    // separate writer's edit, even restoring the same value, breaks the chain.
    fn advance(&mut self, d: Direction, mut step: Step) {
        self.pending = None;
        let (from, to) = match d {
            Direction::Undo => (&mut self.applied, &mut self.reversed),
            Direction::Redo => (&mut self.reversed, &mut self.applied),
        };
        let old = from.pop().expect("advancing a recorded step");
        for (&id, &revision) in &step.revisions {
            // Each edited item advances once per decision. A read-only
            // endpoint or a gap from a stale board cannot join two edits.
            if old.revisions.get(&id).and_then(|r| r.checked_add(1)) != Some(revision) {
                continue;
            }
            if let Some(prior) = from
                .iter_mut()
                .rev()
                .find(|s| s.revisions.contains_key(&id))
                && old.back.get(&id) == prior.revisions.get(&id)
            {
                let prior = Arc::make_mut(prior);
                prior.revisions.insert(id, revision);
                if let Operation::Plan { local_changes, .. } = &mut prior.operation {
                    *local_changes = true;
                }
            }
        }
        step.back.clone_from(&old.revisions);
        step.entry.undone = d == Direction::Undo;
        to.push(Arc::new(step));
    }
}

impl Desk {
    /// Only the exact preview which will move this window's history cursor.
    pub fn pending_redo(&self) -> Option<bool> {
        let (id, proof, d) = self.history.pending.as_ref()?;
        let current = self.plan.as_ref()?;
        (self.confirm && *id == current.id && *proof == current.proof)
            .then_some(*d == Direction::Redo)
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        self.history
            .reversed
            .iter()
            .chain(self.history.applied.iter().rev())
            .map(|s| s.entry.clone())
            .collect()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.history.applied.last().map(|s| s.entry.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.history.reversed.last().map(|s| s.entry.label.as_str())
    }
    pub fn can_undo(&self) -> bool {
        self.history
            .applied
            .last()
            .is_some_and(|step| match &step.operation {
                Operation::Direct {
                    revision, inverse, ..
                } => {
                    self.can_write_work()
                        && (inverse.is_some() || step.revisions.values().next() == Some(revision))
                        && self.no_newer_revision(step)
                }
                Operation::Plan { .. } => self.can_decide(),
            })
    }
    pub fn can_redo(&self) -> bool {
        self.history
            .reversed
            .last()
            .is_some_and(|step| match &step.operation {
                Operation::Direct { .. } => self.can_write_work() && self.no_newer_revision(step),
                Operation::Plan { .. } => self.can_draft() && self.can_decide(),
            })
    }

    // The board may lag an acknowledgement or omit completed work. Only a
    // known newer revision rules out a step before the authoritative check.
    fn no_newer_revision(&self, step: &Step) -> bool {
        step.revisions
            .iter()
            .all(|(&id, &expected)| self.revision(id).is_none_or(|current| current <= expected))
    }

    fn revision(&self, id: Id) -> Option<u64> {
        self.view
            .rows
            .iter()
            .find(|r| r.item.id == id)
            .map(|r| r.item.rev)
    }

    pub(super) fn bind_replay(&mut self, d: Direction) -> Result<()> {
        let p = self.current()?;
        self.history.pending = Some((p.id, p.proof.clone(), d));
        Ok(())
    }
    pub(super) fn review_replay(
        &mut self,
        source: &str,
        edits: Vec<Edit>,
        d: Direction,
    ) -> Result<()> {
        ensure!(
            self.can_draft() && self.can_decide(),
            "重新拟定并采纳计划需要 draft 和 decide 权限"
        );
        self.change_as(
            PlanRequest::Draft {
                source: source.into(),
                edits,
            },
            None,
            Some(d),
        )?;
        self.drafting = false;
        if self.write_needs_refresh() {
            return Ok(());
        }
        ensure!(
            self.history.pending.is_some(),
            "草稿或相关工作已变化，请重新核对"
        );
        self.execute(DeskAction::Review)
    }

    pub(super) fn replay(&mut self, d: Direction) -> Result<()> {
        let step = self.history.stack(d).last().cloned().context(match d {
            Direction::Undo => "当前范围没有可撤回的操作",
            Direction::Redo => "当前范围没有可重做的操作",
        })?;
        ensure!(
            match d {
                Direction::Undo => self.can_undo(),
                Direction::Redo => self.can_redo(),
            },
            "操作已失效或权限不足"
        );
        match &step.operation {
            Operation::Direct {
                action,
                commit,
                revision,
                inverse,
            } => {
                let id = step.entry.item.unwrap();
                let op = match d {
                    Direction::Undo if step.revisions[&id] == *revision => {
                        Action::Undo { commit: *commit }
                    }
                    Direction::Undo => inverse
                        .as_deref()
                        .cloned()
                        .context("工作已有后续变更，不能直接撤回")?,
                    Direction::Redo => match action {
                        Action::Add {
                            title,
                            home,
                            requires,
                            ..
                        } => Action::Add {
                            id: Id::new_v4(),
                            title: title.clone(),
                            home: *home,
                            requires: requires.clone(),
                        },
                        _ => action.clone(),
                    },
                };
                if !matches!(op, Action::Undo { .. } | Action::Add { .. }) {
                    self.check_revisions(&step)?;
                }
                return self.perform(op, Some(d));
            }
            Operation::Plan {
                edits,
                inverse,
                local_changes,
            } => match d {
                Direction::Undo => {
                    self.select_plan(step.entry.plan.unwrap())?;
                    ensure!(
                        self.current()?.status == PlanStatus::Applied,
                        "这份计划已经撤回"
                    );
                    // The original decision still owns its exact revisions.
                    // Never weaken that proof. Offer a separate compensating
                    // draft only for a continuous chain of our own changes.
                    if *local_changes
                        && !self.current()?.issues.is_empty()
                        && let Some(inverse) = inverse
                    {
                        self.check_revisions(&step)?;
                        let edits = inverse
                            .iter()
                            .map(|(id, edit)| {
                                let row = self
                                    .view
                                    .rows
                                    .iter()
                                    .find(|r| r.item.id == *id)
                                    .context("找不到要撤回的工作")?;
                                edit.clone().bind_to(&row.item, self)
                            })
                            .collect::<Result<_>>()?;
                        return self.review_replay("撤销 · 补偿计划", edits, d);
                    }
                }
                Direction::Redo => {
                    self.check_revisions(&step)?;
                    let mut edits = edits.clone();
                    for edit in &mut edits {
                        match edit {
                            Edit::Rename { revision, .. }
                            | Edit::Due { revision, .. }
                            | Edit::Schedule { revision, .. }
                            | Edit::Unschedule { revision, .. }
                            | Edit::Dependency { revision, .. } => {
                                *revision = Some(self.view.cursor.digest.clone())
                            }
                            _ => {}
                        }
                    }
                    return self.review_replay("重做", edits, d);
                }
            },
        }
        self.bind_replay(d)?;
        self.execute(DeskAction::Review)
    }

    fn check_revisions(&self, step: &Step) -> Result<()> {
        // One creation can name more prerequisites than a single Resolve accepts.
        let ids: Vec<_> = step.revisions.keys().copied().collect();
        for chunk in ids.chunks(mcbtodo_domain::MAX_DONE_TARGETS) {
            let (items, cursor) = self.resolve_items(chunk.iter().map(Id::to_string).collect())?;
            ensure!(
                cursor == self.view.cursor
                    && items.len() == chunk.len()
                    && items
                        .iter()
                        .all(|w| step.revisions.get(&w.id) == Some(&w.rev)),
                "工作已变化，请核对后重新操作"
            );
        }
        Ok(())
    }

    pub(super) fn record_direct(
        &mut self,
        action: Action,
        commit: Id,
        r: &Receipt,
        d: Option<Direction>,
    ) {
        // A successful Undo advances the existing step. Other edits must
        // themselves support a later Undo before they can enter the stack.
        if d != Some(Direction::Undo) && !r.supports_undo() {
            return;
        }
        let (id, revision, inverse) = match &r.effect {
            Some(Effect::Direct {
                item,
                revision,
                previous,
            }) => {
                let id = *item;
                let inverse = match previous {
                    Previous::Title(t) => Some(Action::Edit {
                        id,
                        title: t.clone(),
                    }),
                    Previous::Due(date) => Some(Action::Due { id, due: *date }),
                    Previous::Segments(blocks) => Some(Action::Segments {
                        id,
                        blocks: blocks.clone(),
                    }),
                    Previous::Block(b) => Some(Action::Schedule { id, block: *b }),
                    _ => None,
                };
                (id, *revision, inverse)
            }
            _ if d == Some(Direction::Undo) => {
                let Some(step) = self.history.applied.last() else {
                    return;
                };
                let id = step.entry.item.unwrap();
                (id, step.revisions[&id] + 1, None)
            }
            _ if r.events.len() == 1 && r.completed == [r.events[0].item] => {
                (r.events[0].item, r.events[0].rev, None)
            }
            _ => return,
        };
        if revision > 0 {
            self.record_step(action, commit, (id, revision), inverse, d);
        }
    }

    pub(super) fn record_step(
        &mut self,
        action: Action,
        commit: Id,
        (id, revision): (Id, u64),
        inverse: Option<Action>,
        d: Option<Direction>,
    ) {
        if let Some(d) = d {
            let mut step = (**self.history.stack(d).last().unwrap()).clone();
            step.revisions = BTreeMap::from([(id, revision)]);
            if d == Direction::Redo {
                step.entry.item = Some(id);
                step.operation = Operation::Direct {
                    action,
                    commit,
                    revision,
                    inverse: inverse.map(Box::new),
                };
            }
            self.history.advance(d, step);
            return;
        }
        let name = self
            .view
            .rows
            .iter()
            .find(|w| w.item.id == id)
            .map_or("", |r| r.item.title.as_str());
        let label = match &action {
            Action::Add { title, .. } => format!("新建 · {title}"),
            Action::Edit { title, .. } => format!("改名 · {name} → {title}"),
            Action::Segments { blocks, .. } => format!("分段排期 · {name} · {} 段", blocks.len()),
            Action::Schedule { block: None, .. } => format!("取消排期 · {name}"),
            Action::Schedule { .. } => format!("安排时间 · {name}"),
            Action::Due { .. } => format!("调整截止日 · {name}"),
            _ => format!("完成 · {name}"),
        };
        self.history.append(Step {
            entry: HistoryEntry {
                label,
                seq: 0,
                undone: false,
                item: Some(id),
                plan: None,
            },
            operation: Operation::Direct {
                action,
                commit,
                revision,
                inverse: inverse.map(Box::new),
            },
            revisions: BTreeMap::from([(id, revision)]),
            back: BTreeMap::from([(id, revision - 1)]),
        });
    }

    // Save only the fields owned by this approval. Creation, dependencies
    // and unavailable items require the service's exact original inverse.
    fn prior_field(&self, row: &PlanRow) -> Option<(Id, FocusEdit)> {
        let work = &self.view.rows.iter().find(|r| r.item.id == row.id)?.item;
        let edit = match row.edit {
            Edit::Rename { .. } => FocusEdit::Edit {
                title: work.title.clone(),
            },
            Edit::Due { .. } => match work.due {
                Some(date) => FocusEdit::Due { date },
                None => FocusEdit::Clear {},
            },
            // The service returns absolute instants after a decision. For
            // each row reverse its own destination, even across time zones.
            Edit::Schedule {
                ref start,
                ref end,
                replace,
                ..
            } => {
                let dest = mcbtodo_domain::edit::parse_block(start, end, self.zone).ok()?;
                let after = TimeBlock {
                    start: dest.start_utc(),
                    end: dest.end_utc(),
                };
                if let Some(old) = replace {
                    FocusEdit::Schedule {
                        replace: Some(after),
                        start: old.start_utc().to_rfc3339(),
                        end: old.end_utc().to_rfc3339(),
                    }
                } else {
                    FocusEdit::Unschedule {
                        remove: Some(after),
                    }
                }
            }
            // Restoring one removed interval alongside surviving siblings
            // requires the exact service inverse. Never replace a sibling.
            Edit::Unschedule { remove, .. } if work.extra_blocks.is_empty() => {
                FocusEdit::Schedule {
                    replace: None,
                    start: remove.start_utc().to_rfc3339(),
                    end: remove.end_utc().to_rfc3339(),
                }
            }
            _ => return None,
        };
        Some((row.id, edit))
    }

    // Only redo needs the read-only endpoints. The original inverse is
    // checked by the service. Resolve completed work omitted from this board
    // before sending Undo, while its proof still guards the observation.
    pub(super) fn redo_dependencies(&self) -> Result<BTreeMap<Id, u64>> {
        let mut missing = BTreeSet::new();
        for row in self.current()?.rows.iter().filter(|r| r.selected) {
            let keys = match &row.edit {
                Edit::Dependency { prerequisite, .. } => {
                    missing.insert(row.id);
                    std::slice::from_ref(prerequisite)
                }
                Edit::Create { requires, .. } => requires.as_slice(),
                _ => continue,
            };
            missing.extend(keys.iter().filter_map(|key| key.parse::<Id>().ok()));
        }
        let mut revisions = BTreeMap::new();
        for row in &self.view.rows {
            if missing.is_empty() {
                break;
            }
            if missing.remove(&row.item.id) {
                revisions.insert(row.item.id, row.item.rev);
            }
        }
        let missing: Vec<_> = missing.into_iter().collect();
        for chunk in missing.chunks(mcbtodo_domain::MAX_DONE_TARGETS) {
            let (items, _) = self.resolve_items(chunk.iter().map(Id::to_string).collect())?;
            revisions.extend(items.into_iter().map(|item| (item.id, item.rev)));
        }
        Ok(revisions)
    }

    pub(super) fn record_decision(&mut self, result: &DayPlan, mut revisions: BTreeMap<Id, u64>) {
        let selected: Vec<_> = result.rows.iter().filter(|r| r.selected).collect();
        let pending = self.history.pending.take().and_then(|(id, proof, d)| {
            (result.id == id
                && self
                    .plan
                    .as_ref()
                    .is_some_and(|old| old.id == id && old.proof == proof))
            .then_some(d)
        });
        for row in &selected {
            let rev = match row.edit {
                Edit::Dependency { .. } => continue,
                Edit::Create { .. } if result.status == PlanStatus::Undone => continue,
                Edit::Create { .. } => 1,
                _ => self.revision(row.id).map_or(0, |rev| rev + 1),
            };
            revisions.insert(row.id, rev);
        }
        let step = Step {
            entry: HistoryEntry {
                label: format!("{} · {} 项", result.source, selected.len()),
                seq: 0,
                undone: result.status == PlanStatus::Undone,
                item: None,
                plan: Some(result.id),
            },
            operation: Operation::Plan {
                inverse: selected.iter().map(|r| self.prior_field(r)).collect(),
                edits: selected.into_iter().map(|r| r.edit.clone()).collect(),
                local_changes: false,
            },
            back: revisions
                .keys()
                .filter_map(|id| self.revision(*id).map(|rev| (*id, rev)))
                .collect(),
            revisions,
        };
        if result.status == PlanStatus::Undone {
            if self
                .history
                .applied
                .last()
                .is_some_and(|s| s.entry.plan == Some(result.id))
            {
                let prior = self.history.applied.last().unwrap();
                let mut reversed = (**prior).clone();
                reversed.revisions = step.revisions;
                reversed.operation = step.operation;
                self.history.advance(Direction::Undo, reversed);
            } else {
                // Undoing another user's shared plan is a fresh branch.
                self.history
                    .applied
                    .retain(|s| s.entry.plan != Some(result.id));
                self.history.append(step);
            }
        } else if let Some(d) = pending
            && let Some(prior) = self.history.stack(d).last()
        {
            let mut revised = (**prior).clone();
            revised.revisions = step.revisions;
            if d == Direction::Redo {
                revised.entry.plan = Some(result.id);
                revised.entry.item = None;
                revised.operation = step.operation;
            }
            self.history.advance(d, revised);
        } else {
            self.history.append(step);
        }
    }
}
