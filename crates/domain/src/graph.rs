use std::collections::{BTreeMap, BTreeSet};

use meros_dag::{Dag, DagError};
use thiserror::Error;

/// The plan is tied to one graph state. It may be installed only after
/// publication succeeds and while the source observation still matches.
pub type DependencyPlan = meros_dag::Plan<Id>;

use crate::{Id, WorkItem, WorkUnit, WorkUnitStatus};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphError {
    #[error("duplicate work unit {0}")]
    DuplicateUnit(Id),
    #[error("work unit {unit} depends on missing work unit {prerequisite}")]
    Missing { unit: Id, prerequisite: Id },
    #[error("work unit {unit} lists prerequisite {prerequisite} more than once")]
    DuplicateEdge { unit: Id, prerequisite: Id },
    #[error("unknown work unit {0}")]
    MissingOverride(Id),
    #[error("work-unit dependency cycle: {}", witness.iter().map(ToString::to_string).collect::<Vec<_>>().join(" → "))]
    Cycle { unresolved: Id, witness: Box<[Id]> },
    #[error("work unit {unit} no longer requires {prerequisite}")]
    MissingEdge { unit: Id, prerequisite: Id },
}

#[derive(Debug, PartialEq, Eq)]
struct State {
    status: WorkUnitStatus,
    unmet: usize,
}

impl State {
    fn active(&self) -> bool {
        matches!(
            self.status,
            WorkUnitStatus::Todo | WorkUnitStatus::InProgress
        )
    }
    fn actionable(&self) -> bool {
        self.active() && self.unmet == 0
    }
    fn completed(&self) -> bool {
        self.status == WorkUnitStatus::Completed
    }
}

#[derive(Debug)]
pub struct TaskGraph {
    dag: Dag<Id>,
    statuses: BTreeMap<Id, State>,
}

pub(crate) fn graph_error(error: DagError<Id>) -> GraphError {
    match error {
        DagError::DuplicateNode(id) => GraphError::DuplicateUnit(id),
        DagError::MissingEdge { node, prerequisite } => GraphError::MissingEdge {
            unit: node,
            prerequisite,
        },
        DagError::Missing { node, prerequisite } => GraphError::Missing {
            unit: node,
            prerequisite,
        },
        DagError::DuplicateEdge { node, prerequisite } => GraphError::DuplicateEdge {
            unit: node,
            prerequisite,
        },
        DagError::UnknownNode(id) => GraphError::MissingOverride(id),
        DagError::Cycle {
            unresolved,
            witness,
        } => GraphError::Cycle {
            unresolved,
            witness,
        },
        DagError::StalePlan => unreachable!("only applying an edit can fail its baseline check"),
    }
}

impl TaskGraph {
    pub fn work_item_order<'a>(
        items: impl IntoIterator<Item = &'a WorkItem>,
    ) -> Result<Vec<Id>, GraphError> {
        let dag = Dag::build(
            items
                .into_iter()
                .map(|item| (item.id, item.depends_on.iter().copied())),
        )
        .map_err(graph_error)?;
        Ok(dag.order().to_vec())
    }

    pub fn build<'a>(units: impl IntoIterator<Item = &'a WorkUnit>) -> Result<Self, GraphError> {
        let mut statuses = BTreeMap::new();
        let dag = Dag::build(units.into_iter().map(|unit| {
            statuses.insert(
                unit.id,
                State {
                    status: unit.status,
                    unmet: 0,
                },
            );
            (unit.id, unit.depends_on.iter().copied())
        }))
        .map_err(graph_error)?;
        for (prerequisite, dependent) in dag.edges() {
            if !statuses[&prerequisite].completed() {
                statuses.get_mut(&dependent).expect("known dependent").unmet += 1;
            }
        }
        Ok(Self { dag, statuses })
    }

    pub fn order(&self) -> &[Id] {
        self.dag.order()
    }

    /// Complete declarations for affected nodes, evaluated as one final state.
    pub fn plan_dependencies<'a>(
        &self,
        rows: impl IntoIterator<Item = (Id, &'a [Id])>,
    ) -> Result<DependencyPlan, GraphError> {
        self.dag
            .plan(
                rows.into_iter()
                    .map(|(id, deps)| (id, deps.iter().copied())),
            )
            .map_err(graph_error)
    }

    /// A command carrying the exact edit needs no scan of the old declaration.
    pub fn plan_dependency(
        &self,
        unit: Id,
        prerequisite: Id,
        add: bool,
    ) -> Result<DependencyPlan, GraphError> {
        let pair = (unit, prerequisite);
        self.plan_dependency_changes((!add).then_some(pair), add.then_some(pair))
    }

    /// Each reviewed (work, prerequisite) pair is selected at most once.
    /// Both directions use business UUIDs. The DAG accepts the opposite
    /// orientation and checks the final state after all withdrawals.
    pub fn plan_dependency_changes(
        &self,
        removed: impl IntoIterator<Item = (Id, Id)>,
        added: impl IntoIterator<Item = (Id, Id)>,
    ) -> Result<DependencyPlan, GraphError> {
        let reverse = |(work, pre)| (pre, work);
        self.dag
            .plan_changes(
                removed.into_iter().map(reverse),
                added.into_iter().map(reverse),
            )
            .map_err(graph_error)
    }

    /// Report a dependent once if its final blocked bit differs from the
    /// original. A stale plan changes nothing and calls no callbacks.
    #[must_use]
    pub fn apply_dependencies(
        &mut self,
        plan: &DependencyPlan,
        mut flipped: impl FnMut(Id),
    ) -> bool {
        if self.dag.apply(plan).is_err() {
            return false;
        }
        // With removals first, replacing an open prerequisite can cross zero
        // twice. Keep the first crossing in edge order and compare only after
        // both passes have installed their final counts.
        let mut seen = BTreeSet::new();
        let mut candidates = Vec::new();
        for (edges, add) in [(plan.removed(), false), (plan.added(), true)] {
            for &(prerequisite, unit) in edges {
                if !self.statuses[&prerequisite].completed() {
                    let state = self.statuses.get_mut(&unit).expect("verified dependent");
                    let was = state.unmet != 0;
                    if add {
                        state.unmet += 1;
                    } else {
                        state.unmet -= 1;
                    }
                    if was != (state.unmet != 0) && seen.insert(unit) {
                        candidates.push((unit, was));
                    }
                }
            }
        }
        for (unit, was) in candidates {
            if self.blocked(unit) != was {
                flipped(unit);
            }
        }
        true
    }

    /// Keep the workspace's topological order even when a prerequisite has
    /// already completed. Look up each rank so unknown targets cannot vanish.
    pub fn selected_order(&self, selected: &BTreeSet<Id>) -> Result<Vec<Id>, GraphError> {
        let mut ranked = Vec::with_capacity(selected.len());
        for &id in selected {
            let rank = self
                .dag
                .position(id)
                .ok_or(GraphError::MissingOverride(id))?;
            ranked.push((rank, id));
        }
        ranked.sort_unstable();
        Ok(ranked.into_iter().map(|(_, id)| id).collect())
    }

    #[must_use]
    pub fn try_insert_leaf(&mut self, unit: &WorkUnit) -> bool {
        if !self
            .dag
            .try_insert_leaf(unit.id, unit.depends_on.iter().copied())
        {
            return false;
        }
        let unmet = unit
            .depends_on
            .iter()
            .filter(|dep| !self.statuses[dep].completed())
            .count();
        self.statuses.insert(
            unit.id,
            State {
                status: unit.status,
                unmet,
            },
        );
        true
    }

    #[must_use]
    pub fn try_remove_leaf(&mut self, id: Id) -> bool {
        if !self.dag.try_remove_leaf(id) {
            return false;
        }
        self.statuses.remove(&id);
        true
    }

    /// Refresh a payload after the caller has checked that the UUID and
    /// dependency set are unchanged. No edge or ordering can change here.
    /// Report only direct successors whose blocked bit actually flipped.
    pub fn set_status(&mut self, id: Id, status: WorkUnitStatus) -> Result<Vec<Id>, GraphError> {
        let state = self
            .statuses
            .get_mut(&id)
            .ok_or(GraphError::MissingOverride(id))?;
        let was = state.completed();
        state.status = status;
        let mut changed = Vec::new();
        if was != state.completed() {
            for &dep in self.dag.dependents(id) {
                let next = self.statuses.get_mut(&dep).expect("verified successor");
                let blocked = next.unmet != 0;
                if was {
                    next.unmet += 1;
                } else {
                    next.unmet -= 1;
                }
                if blocked != (next.unmet != 0) {
                    changed.push(dep);
                }
            }
        }
        Ok(changed)
    }

    pub fn edges(&self) -> impl Iterator<Item = (Id, Id)> + '_ {
        self.dag.edges()
    }

    pub fn prerequisites(&self, unit: Id) -> Option<&BTreeSet<Id>> {
        self.dag.prerequisites(unit)
    }

    pub fn dependents(&self, unit: Id) -> &[Id] {
        self.dag.dependents(unit)
    }

    /// Daily execution excludes review, completed and cancelled work.
    pub fn actionable_units(&self) -> impl Iterator<Item = Id> + '_ {
        self.statuses
            .iter()
            .filter_map(|(&id, state)| state.actionable().then_some(id))
    }

    /// Exactly the active successors whose last blocker is this unit.
    pub fn unlocks(&self, unit: Id) -> impl Iterator<Item = Id> + '_ {
        let can_complete = self.statuses.get(&unit).is_some_and(|s| {
            !s.completed() && s.status != WorkUnitStatus::Cancelled && s.unmet == 0
        });
        self.dependents(unit).iter().copied().filter(move |id| {
            let next = &self.statuses[id];
            can_complete && next.active() && next.unmet == 1
        })
    }

    /// Evaluate only outgoing edges of actual transitions to completed.
    /// Already completed inputs are no-ops. A successor that also completes
    /// in this decision must never escape as intermediate work.
    pub fn batch_unlocks(&self, changed: &BTreeSet<Id>) -> BTreeSet<Id> {
        let mut removed = BTreeMap::<Id, usize>::new();
        for &from in changed {
            if self.statuses.get(&from).is_none_or(State::completed) {
                continue;
            }
            for &to in self.dependents(from) {
                if !changed.contains(&to) && self.statuses[&to].active() {
                    *removed.entry(to).or_default() += 1;
                }
            }
        }
        removed
            .into_iter()
            .filter_map(|(id, count)| (self.statuses[&id].unmet == count).then_some(id))
            .collect()
    }

    pub fn actionable(&self, unit: Id) -> bool {
        self.statuses.get(&unit).is_some_and(State::actionable)
    }

    pub fn blocked(&self, unit: Id) -> bool {
        self.statuses.get(&unit).is_some_and(|s| s.unmet != 0)
    }
}

pub fn validate_work_item_dependencies(
    items: impl IntoIterator<Item = (Id, Vec<Id>)>,
) -> Result<(), GraphError> {
    Dag::build(items).map(drop).map_err(graph_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(id: u128, depends_on: Vec<Id>) -> WorkUnit {
        WorkUnit {
            id: Id::from_u128(id),
            parent_task_id: Id::nil(),
            project_id: Id::nil(),
            status: if id.is_multiple_of(4) {
                WorkUnitStatus::Completed
            } else {
                WorkUnitStatus::Todo
            },
            priority: Default::default(),
            depends_on,
            estimated_minutes: None,
            deadline: None,
            time_blocks: vec![],
            workflow_revision: None,
            evidence: vec![],
            tags: vec![],
        }
    }

    fn same(actual: &TaskGraph, expected: &TaskGraph) {
        assert_eq!(actual.dag, expected.dag);
        assert_eq!(actual.statuses, expected.statuses);
    }

    #[test]
    fn replacing_blockers_reports_only_net_flips_in_transition_order() {
        let [a, b, ready, done, swapped, released] = [1, 2, 3, 4, 5, 6].map(Id::from_u128);
        let mut units = [
            unit(1, vec![]),
            unit(2, vec![]),
            unit(3, vec![done]),
            unit(4, vec![]),
            unit(5, vec![a]),
            unit(6, vec![a, b]),
        ];
        let mut graph = TaskGraph::build(&units).unwrap();
        units[2].depends_on = vec![a, b];
        units[4].depends_on = vec![b];
        units[5].depends_on = vec![done];
        let plan = graph
            .plan_dependencies(units.iter().map(|u| (u.id, u.depends_on.as_slice())))
            .unwrap();
        let mut flips = Vec::new();
        assert!(graph.apply_dependencies(&plan, |id| flips.push(id)));
        assert_eq!(flips, [released, ready]);
        assert!(graph.blocked(swapped));
        assert!(!graph.apply_dependencies(&plan, |_| panic!("stale plan")));
        same(&graph, &TaskGraph::build(&units).unwrap());
        assert_eq!(
            graph.set_status(b, WorkUnitStatus::Completed).unwrap(),
            [swapped]
        );
    }

    #[test]
    fn completion_order_keeps_global_positions_and_rejects_unknown_targets() {
        let [dependent, independent, done, missing] = [2, 3, 4, 5].map(Id::from_u128);
        let units = [unit(2, vec![done]), unit(3, vec![]), unit(4, vec![])];
        let graph = TaskGraph::build(&units).unwrap();
        assert_eq!(graph.order(), [independent, done, dependent]);
        assert_eq!(
            graph
                .selected_order(&[dependent, independent].into())
                .unwrap(),
            [independent, dependent]
        );
        assert_eq!(
            graph.selected_order(&[dependent, missing].into()),
            Err(GraphError::MissingOverride(missing))
        );
    }

    #[test]
    fn batch_unlocks_ignores_completed_inputs_without_hiding_real_unlocks() {
        let [first, other, done, last] = [1, 2, 4, 6].map(Id::from_u128);
        let units = [
            unit(1, vec![]),
            unit(2, vec![]),
            unit(3, vec![done, other]),
            unit(4, vec![]),
            unit(5, vec![first]),
            unit(6, vec![first, Id::from_u128(5), done]),
        ];
        let graph = TaskGraph::build(&units).unwrap();
        // The completed input neither satisfies the missing "other" nor
        // counts twice towards the final successor of the selected chain.
        let selected = [first, Id::from_u128(5), done].into();
        assert_eq!(graph.batch_unlocks(&selected), [last].into());
        assert!(graph.batch_unlocks(&[done].into()).is_empty());
    }

    #[test]
    fn leaf_updates_match_rebuilding_every_four_node_dag() {
        let ids = [2, 4, 6, 8];
        let mut graphs = 0;
        // All 12 possible directed edges, including orders where a larger
        // UUID must be selected before a smaller one becomes ready.
        for mask in 0..(1 << 12) {
            let mut bit = 0;
            let units = ids.map(|id| {
                let mut deps = vec![];
                for other in ids {
                    if id != other {
                        if mask & (1 << bit) != 0 {
                            deps.push(Id::from_u128(other));
                        }
                        bit += 1;
                    }
                }
                unit(id, deps)
            });
            let Ok(initial) = TaskGraph::build(&units) else {
                continue;
            };
            graphs += 1;
            let mut graph = TaskGraph::build(&units).unwrap();
            for candidate in &units {
                let after = TaskGraph::build(units.iter().filter(|u| u.id != candidate.id));
                assert_eq!(graph.try_remove_leaf(candidate.id), after.is_ok());
                if let Ok(after) = after {
                    same(&graph, &after);
                    assert!(graph.try_insert_leaf(candidate));
                }
                same(&graph, &initial);
            }
            // Each possible UUID rank and subset of prerequisites.
            for id in [1, 3, 5, 7, 9] {
                for subset in 0..16 {
                    let deps = units
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| subset & (1 << i) != 0)
                        .map(|(_, u)| u.id)
                        .collect();
                    let leaf = unit(id, deps);
                    let after = TaskGraph::build(units.iter().chain([&leaf])).unwrap();
                    assert!(graph.try_insert_leaf(&leaf));
                    same(&graph, &after);
                    assert!(graph.try_remove_leaf(leaf.id));
                    same(&graph, &initial);
                }
            }
        }
        assert_eq!(graphs, 543);
    }

    #[test]
    fn joins_report_only_actual_transitions_even_after_reopening() {
        let [a, b] = [Id::from_u128(1), Id::from_u128(2)];
        let mut units = vec![unit(1, vec![]), unit(2, vec![])];
        for (i, status) in [
            WorkUnitStatus::Todo,
            WorkUnitStatus::InProgress,
            WorkUnitStatus::WaitingReview,
            WorkUnitStatus::Cancelled,
            WorkUnitStatus::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            let mut next = unit(10 + i as u128, vec![a, b]);
            next.status = status;
            units.push(next);
        }
        let mut g = TaskGraph::build(&units).unwrap();
        for (i, status, flips, unlocks) in [
            (0, WorkUnitStatus::Completed, 0, 0),
            (1, WorkUnitStatus::Completed, 5, 2),
            (1, WorkUnitStatus::Completed, 0, 0),
            (0, WorkUnitStatus::Cancelled, 5, 0),
            (0, WorkUnitStatus::Todo, 0, 0),
            (0, WorkUnitStatus::Completed, 5, 2),
        ] {
            let id = units[i].id;
            assert_eq!(g.unlocks(id).count(), unlocks);
            units[i].status = status;
            assert_eq!(g.set_status(id, status).unwrap().len(), flips);
            same(&g, &TaskGraph::build(&units).unwrap());
        }
    }

    #[test]
    fn actionable_depends_on_both_status_and_unmet_prerequisites() {
        let first = unit(1, vec![]);
        let child = unit(2, vec![first.id]);
        let mut graph = TaskGraph::build([&first, &child]).unwrap();
        use WorkUnitStatus::*;
        for (status, expected) in [
            (Todo, Some(first.id)),
            (InProgress, Some(first.id)),
            (WaitingReview, None),
            (Cancelled, None),
            (Completed, Some(child.id)),
        ] {
            graph.set_status(first.id, status).unwrap();
            assert!(graph.actionable_units().eq(expected));
            assert_eq!(graph.actionable(first.id), expected == Some(first.id));
            assert_eq!(graph.actionable(child.id), expected == Some(child.id));
            assert_eq!(graph.blocked(child.id), status != Completed);
        }
    }

    #[test]
    fn invalid_leaf_operations_leave_the_original_graph_intact() {
        let first = unit(1, vec![]);
        let initial = TaskGraph::build([&first]).unwrap();
        let mut graph = TaskGraph::build([&first]).unwrap();
        assert!(!graph.try_remove_leaf(Id::from_u128(2)));
        same(&graph, &initial);
        for invalid in [
            unit(1, vec![]),
            unit(2, vec![Id::from_u128(2)]),
            unit(2, vec![first.id, first.id]),
            unit(2, vec![first.id, Id::from_u128(3)]),
        ] {
            assert!(TaskGraph::build([&first, &invalid]).is_err());
            assert!(!graph.try_insert_leaf(&invalid));
            same(&graph, &initial);
        }
        assert!(graph.try_remove_leaf(first.id));
        same(&graph, &TaskGraph::build([]).unwrap());
        assert!(graph.try_insert_leaf(&first));
        same(&graph, &initial);
    }
}
