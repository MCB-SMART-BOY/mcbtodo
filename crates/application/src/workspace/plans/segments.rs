//! A row identifies its source by exact interval. Resolve every source against
//! the same preimage, then validate the final set in the domain. A move can
//! land in a slot that another row of the same work is vacating.
use super::*;

struct Changes {
    selected: bool,
    before: Vec<TimeBlock>,
    after: Vec<Option<TimeBlock>>,
    touched: BTreeSet<usize>,
}

#[derive(Default)]
pub(super) struct Schedules(BTreeMap<Id, Changes>);

fn intervals(edit: &Edit, zone: Tz) -> Result<(Option<TimeBlock>, Option<TimeBlock>)> {
    match edit {
        Edit::Schedule {
            start,
            end,
            replace,
            preview,
            ..
        } => {
            ensure!(!preview, "plan rows cannot include a nested preview");
            let next = parse_block(start, end, zone).map_err(anyhow::Error::msg)?;
            Ok((replace.map(block), Some(block(next))))
        }
        Edit::Unschedule { remove, .. } => Ok((Some(block(*remove)), None)),
        _ => bail!("expected a time edit"),
    }
}

impl Schedules {
    pub(super) fn stage(
        &mut self,
        row: &mut PlanRow,
        number: usize,
        work: &WorkItem,
        zone: Tz,
        issues: &mut Vec<String>,
    ) -> Result<()> {
        let (from, to) = intervals(&row.edit, zone)?;
        let group = self.0.entry(row.id).or_insert_with(|| Changes {
            selected: row.selected,
            before: work.blocks().collect(),
            // One empty slot represents the first booking of unscheduled work.
            after: std::iter::once(work.block)
                .chain(work.extra_blocks.iter().copied().map(Some))
                .collect(),
            touched: BTreeSet::new(),
        });
        let index = match from {
            Some(b) => group.before.iter().position(|old| *old == b),
            None => group.before.is_empty().then_some(0),
        };
        row.before = interval(from, zone);
        row.after = interval(to, zone);
        if row.selected != group.selected {
            issues.push(format!("{number} · 同一工作的多条时段变更请一起勾选或取消"));
        } else if row.selected {
            if let Some(index) = index {
                if !group.touched.insert(index) {
                    issues.push(format!(
                        "{number} · multiple selections for the same interval"
                    ));
                } else if from == to {
                    issues.push(format!("{number} · no change"));
                } else {
                    group.after[index] = to;
                }
            } else {
                row.before = work
                    .blocks()
                    .map(|b| interval(Some(b), zone))
                    .collect::<Vec<_>>()
                    .join(" · ");
                if row.before.is_empty() {
                    row.before = interval(None, zone);
                }
                issues.push(format!(
                    "{number} · time block changed. Specify the original interval to move it"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn finish(self, actions: &mut Vec<Action>, inverse: &mut Vec<Action>) {
        for (id, changes) in self.0 {
            if !changes.selected {
                continue;
            }
            let next: Vec<_> = changes.after.into_iter().flatten().collect();
            if changes.before.len() <= 1 {
                actions.push(Action::Schedule {
                    id,
                    block: next.first().copied(),
                });
                inverse.push(Action::Schedule {
                    id,
                    block: changes.before.first().copied(),
                });
            } else {
                actions.push(Action::Segments { id, blocks: next });
                inverse.push(Action::Segments {
                    id,
                    blocks: changes.before,
                });
            }
        }
    }
}

// Preserve the exact author-zone instants when another client redoes or
// compensates an approved plan. Do not rewrite the durable draft or its proof.
pub(super) fn qualify_decision(plan: &mut DayPlan, zone: Tz) {
    for row in &mut plan.rows {
        if let Edit::Schedule { start, end, .. } = &mut row.edit
            && let Ok(next) = parse_block(start, end, zone)
        {
            *start = next.start_utc().to_rfc3339();
            *end = next.end_utc().to_rfc3339();
        }
    }
}

pub(super) struct Target {
    id: Id,
    slot: TimeBlock,
    row: Option<usize>,
}

pub(super) fn targets(plan: &DayPlan, zone: Tz) -> Result<Vec<Target>> {
    let mut targets = vec![];
    for (i, r) in plan.rows.iter().enumerate() {
        if !r.selected || !matches!(r.edit, Edit::Schedule { .. } | Edit::Unschedule { .. }) {
            continue;
        }
        let (from, to) = intervals(&r.edit, zone)?;
        let destination = if plan.status == PlanStatus::Draft {
            to
        } else {
            from
        };
        if let Some(slot) = destination {
            let multiple = plan.rows.iter().filter(|peer| peer.id == r.id).count() > 1;
            targets.push(Target {
                id: r.id,
                slot,
                row: multiple.then_some(i + 1),
            });
        }
    }
    Ok(targets)
}

pub(super) fn changed_target(
    targets: &[Target],
    state: &State,
    id: Id,
    b: TimeBlock,
) -> Option<Option<usize>> {
    if targets.is_empty() {
        (!state
            .item(id)
            .is_some_and(|w| w.blocks().any(|old| old == b)))
        .then_some(None)
    } else {
        targets
            .iter()
            .find(|t| t.id == id && t.slot == b)
            .map(|t| t.row)
    }
}
