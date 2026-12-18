use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::{Id, WorkItem, WorkUnit, WorkUnitStatus};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphError {
    #[error("duplicate work unit {0}")]
    DuplicateUnit(Id),
    #[error("work unit {unit} depends on missing work unit {prerequisite}")]
    Missing { unit: Id, prerequisite: Id },
    #[error("work unit {unit} lists prerequisite {prerequisite} more than once")]
    DuplicateEdge { unit: Id, prerequisite: Id },
    #[error("cannot override dependencies for missing work unit {0}")]
    MissingOverride(Id),
    #[error("work-unit dependencies contain a cycle (unresolved work unit {0})")]
    Cycle(Id),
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
    incoming: BTreeMap<Id, BTreeSet<Id>>,
    // Already built for topological sorting. Keep direct successors for
    // small work queries and reevaluate only affected ready candidates.
    outgoing: BTreeMap<Id, Vec<Id>>,
    statuses: BTreeMap<Id, State>,
    order: Vec<Id>,
}

impl TaskGraph {
    /// Check the dependency DAG of migrated WorkItems. Parent and recurrence
    /// references do not introduce execution dependencies.
    pub fn work_item_order<'a>(
        items: impl IntoIterator<Item = &'a WorkItem>,
    ) -> Result<Vec<Id>, GraphError> {
        let mut incoming = BTreeMap::new();
        for item in items {
            insert_edges(&mut incoming, item.id, item.depends_on.iter().copied())?;
        }
        dependency_order(&incoming, &mut BTreeMap::new())
    }

    pub fn build<'a>(units: impl IntoIterator<Item = &'a WorkUnit>) -> Result<Self, GraphError> {
        Self::build_inner(
            units
                .into_iter()
                .map(|unit| (unit.id, unit.status, unit.depends_on.clone())),
        )
    }

    pub fn build_with_dependencies<'a>(
        units: impl IntoIterator<Item = &'a WorkUnit>,
        target: Id,
        dependencies: &[Id],
    ) -> Result<Self, GraphError> {
        let units: Vec<_> = units.into_iter().collect();
        if !units.iter().any(|unit| unit.id == target) {
            return Err(GraphError::MissingOverride(target));
        }
        Self::build_inner(units.into_iter().map(|unit| {
            (
                unit.id,
                unit.status,
                if unit.id == target {
                    dependencies.to_vec()
                } else {
                    unit.depends_on.clone()
                },
            )
        }))
    }

    fn build_inner(
        units: impl IntoIterator<Item = (Id, WorkUnitStatus, Vec<Id>)>,
    ) -> Result<Self, GraphError> {
        let mut incoming = BTreeMap::new();
        let mut statuses = BTreeMap::new();
        for (unit, status, depends_on) in units {
            insert_edges(&mut incoming, unit, depends_on)?;
            statuses.insert(unit, State { status, unmet: 0 });
        }
        let mut outgoing = BTreeMap::new();
        let order = dependency_order(&incoming, &mut outgoing)?;
        for (id, dependents) in &outgoing {
            if !statuses[id].completed() {
                for dep in dependents {
                    statuses.get_mut(dep).expect("verified successor").unmet += 1;
                }
            }
        }
        Ok(Self {
            incoming,
            outgoing,
            statuses,
            order,
        })
    }

    pub fn order(&self) -> &[Id] {
        &self.order
    }

    /// Insert a new unit with existing prerequisites. On false the graph is
    /// untouched and the caller can use `build` for a complete diagnostic.
    #[must_use]
    pub fn try_insert_leaf(&mut self, unit: &WorkUnit) -> bool {
        let id = unit.id;
        if self.incoming.contains_key(&id) {
            return false;
        }
        let mut prerequisites = BTreeSet::new();
        for &dep in &unit.depends_on {
            // A valid graph has no references to a new ID. Requiring every
            // prerequisite to exist also excludes a self-edge.
            if !self.incoming.contains_key(&dep) || !prerequisites.insert(dep) {
                return false;
            }
        }
        // Kahn's minimum-ready-ID choice only changes once this leaf is
        // ready and wins over the previous choice. It unlocks no other unit.
        let mut pending = prerequisites.len();
        let index = self
            .order
            .iter()
            .position(|next| {
                if pending == 0 {
                    return *next > id;
                }
                pending -= usize::from(prerequisites.contains(next));
                false
            })
            .unwrap_or(self.order.len());
        for prerequisite in &prerequisites {
            let successors = self.outgoing.entry(*prerequisite).or_default();
            let index = successors.partition_point(|other| *other < id);
            successors.insert(index, id);
        }
        let unmet = prerequisites
            .iter()
            .filter(|dep| !self.statuses[dep].completed())
            .count();
        self.incoming.insert(id, prerequisites);
        self.statuses.insert(
            id,
            State {
                status: unit.status,
                unmet,
            },
        );
        self.order.insert(index, id);
        true
    }

    /// Remove an existing unit only if nothing depends on it. This preserves
    /// the relative order of all other units. On false nothing is changed.
    #[must_use]
    pub fn try_remove_leaf(&mut self, id: Id) -> bool {
        let Some(index) = self.order.iter().position(|&next| next == id) else {
            return false;
        };
        if self.outgoing.contains_key(&id) {
            return false;
        }
        for prerequisite in self.incoming.remove(&id).expect("present leaf") {
            let successors = self.outgoing.get_mut(&prerequisite).expect("known edge");
            successors.remove(successors.binary_search(&id).expect("direct successor"));
            if successors.is_empty() {
                self.outgoing.remove(&prerequisite);
            }
        }
        self.statuses.remove(&id);
        self.order.remove(index);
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
            for &dep in self.outgoing.get(&id).into_iter().flatten() {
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
        self.incoming.iter().flat_map(|(&unit, prerequisites)| {
            prerequisites
                .iter()
                .map(move |&prerequisite| (prerequisite, unit))
        })
    }

    /// All direct prerequisites in UUID order.
    pub fn prerequisites(&self, unit: Id) -> Option<&BTreeSet<Id>> {
        self.incoming.get(&unit)
    }

    /// All direct successors in UUID order.
    pub fn dependents(&self, unit: Id) -> &[Id] {
        self.outgoing.get(&unit).map_or(&[], Vec::as_slice)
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

    /// Evaluate only outgoing edges of the transitions. A successor that
    /// also completes in this decision must never escape as intermediate work.
    pub fn batch_unlocks(&self, changed: &BTreeSet<Id>) -> BTreeSet<Id> {
        let mut removed = BTreeMap::<Id, usize>::new();
        for &from in changed {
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

fn insert_edges(
    incoming: &mut BTreeMap<Id, BTreeSet<Id>>,
    unit: Id,
    depends_on: impl IntoIterator<Item = Id>,
) -> Result<(), GraphError> {
    let std::collections::btree_map::Entry::Vacant(entry) = incoming.entry(unit) else {
        return Err(GraphError::DuplicateUnit(unit));
    };
    let prerequisites = entry.insert(BTreeSet::new());
    for prerequisite in depends_on {
        if !prerequisites.insert(prerequisite) {
            return Err(GraphError::DuplicateEdge { unit, prerequisite });
        }
    }
    Ok(())
}

fn dependency_order(
    incoming: &BTreeMap<Id, BTreeSet<Id>>,
    outgoing: &mut BTreeMap<Id, Vec<Id>>,
) -> Result<Vec<Id>, GraphError> {
    let mut counts = BTreeMap::new();
    let mut ready = BTreeSet::new();
    for (&unit, prerequisites) in incoming {
        if prerequisites.is_empty() {
            ready.insert(unit);
        }
        counts.insert(unit, prerequisites.len());
        for &prerequisite in prerequisites {
            if !incoming.contains_key(&prerequisite) {
                return Err(GraphError::Missing { unit, prerequisite });
            }
            outgoing.entry(prerequisite).or_default().push(unit);
        }
    }
    let mut order = Vec::with_capacity(incoming.len());
    while let Some(unit) = ready.pop_first() {
        order.push(unit);
        for dependent in outgoing.get(&unit).into_iter().flatten() {
            let count = counts.get_mut(dependent).expect("known dependent");
            *count -= 1;
            if *count == 0 {
                ready.insert(*dependent);
            }
        }
    }
    if let Some((&unit, _)) = counts.iter().find(|(_, count)| **count > 0) {
        return Err(GraphError::Cycle(unit));
    }
    Ok(order)
}

pub fn validate_work_item_dependencies(
    items: impl IntoIterator<Item = (Id, Vec<Id>)>,
) -> Result<(), GraphError> {
    let mut incoming = BTreeMap::new();
    for (id, deps) in items {
        insert_edges(&mut incoming, id, deps)?;
    }
    dependency_order(&incoming, &mut BTreeMap::new()).map(|_| ())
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
        assert_eq!(actual.order, expected.order);
        assert_eq!(actual.incoming, expected.incoming);
        assert_eq!(actual.outgoing, expected.outgoing);
        assert_eq!(actual.statuses, expected.statuses);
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
