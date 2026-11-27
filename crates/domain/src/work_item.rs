use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::{DependencyOperation, Id, WorkItemStatus};

/// A single edit to the prerequisites of an existing native WorkItem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkItemDependencyEdit {
    pub operation: DependencyOperation,
    pub prerequisite_id: Id,
}

/// One explicit planning change. Set operations require a value on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkItemPlanningEdit {
    SetEstimate {
        minutes: NonZeroU32,
    },
    ClearEstimate,
    SetPlan {
        start: DateTime<FixedOffset>,
        end: DateTime<FixedOffset>,
    },
    ClearPlan,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkItemReadiness {
    Ready,
    Blocked { prerequisite_ids: Vec<Id> },
    NotApplicable,
}

impl WorkItemReadiness {
    pub fn derive(
        status: WorkItemStatus,
        prerequisites: impl IntoIterator<Item = (Id, WorkItemStatus)>,
    ) -> Self {
        if !status.is_active() {
            return Self::NotApplicable;
        }
        let mut prerequisite_ids: Vec<_> = prerequisites
            .into_iter()
            .filter_map(|(id, status)| (status != WorkItemStatus::Completed).then_some(id))
            .collect();
        prerequisite_ids.sort_unstable();
        if prerequisite_ids.is_empty() {
            Self::Ready
        } else {
            Self::Blocked { prerequisite_ids }
        }
    }
}

/// Placement for a new item. A child inherits its Project from the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemPlacement {
    Project(Id),
    Parent(Id),
}

impl WorkItemPlacement {
    pub fn target(self) -> Id {
        match self {
            Self::Project(id) | Self::Parent(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WorkItemLinks {
    pub parent_id: Option<Id>,
    pub project_id: Option<Id>,
}

#[derive(Clone, Copy, Debug)]
pub struct WorkItemLocation {
    pub project_id: Option<Id>,
    /// Includes the Project row in the depth, when present.
    pub depth: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("WorkItem {id}: {problem}")]
pub struct WorkItemHierarchyError {
    pub id: Id,
    problem: HierarchyProblem,
}

#[derive(Debug, thiserror::Error)]
enum HierarchyProblem {
    #[error("cannot parent itself")]
    SelfParent,
    #[error("references missing WorkItem parent {0}")]
    MissingParent(Id),
    #[error("WorkItem parent cycle")]
    Cycle,
    #[error(
        "declared project {0} differs from the effective project inherited from the root ({1:?})"
    )]
    ProjectMismatch(Id, Option<Id>),
}

impl WorkItemLinks {
    pub fn check_parent(self, id: Id) -> Result<(), WorkItemHierarchyError> {
        if self.parent_id == Some(id) {
            return Err(WorkItemHierarchyError {
                id,
                problem: HierarchyProblem::SelfParent,
            });
        }
        Ok(())
    }

    pub fn child_location(
        self,
        id: Id,
        parent: WorkItemLocation,
    ) -> Result<WorkItemLocation, WorkItemHierarchyError> {
        if let Some(project) = self.project_id
            && Some(project) != parent.project_id
        {
            return Err(WorkItemHierarchyError {
                id,
                problem: HierarchyProblem::ProjectMismatch(project, parent.project_id),
            });
        }
        Ok(WorkItemLocation {
            project_id: parent.project_id,
            depth: parent.depth + 1,
        })
    }
}

/// Resolves each parent chain once. Traversal and validation do not use the call stack.
pub fn resolve_work_item_locations(
    links: &BTreeMap<Id, WorkItemLinks>,
) -> Result<BTreeMap<Id, WorkItemLocation>, WorkItemHierarchyError> {
    let mut locations = BTreeMap::new();
    let mut chain = Vec::new();
    let mut visiting = BTreeSet::new();
    for &start in links.keys() {
        let mut id = start;
        while !locations.contains_key(&id) {
            if !visiting.insert(id) {
                return Err(WorkItemHierarchyError {
                    id,
                    problem: HierarchyProblem::Cycle,
                });
            }
            let link = links[&id];
            link.check_parent(id)?;
            match link.parent_id {
                None => {
                    locations.insert(
                        id,
                        WorkItemLocation {
                            project_id: link.project_id,
                            depth: usize::from(link.project_id.is_some()),
                        },
                    );
                    break;
                }
                Some(parent) if links.contains_key(&parent) => {
                    chain.push(id);
                    id = parent;
                }
                Some(parent) => {
                    return Err(WorkItemHierarchyError {
                        id,
                        problem: HierarchyProblem::MissingParent(parent),
                    });
                }
            }
        }
        let mut location = locations[&id];
        while let Some(child) = chain.pop() {
            location = links[&child].child_location(child, location)?;
            locations.insert(child, location);
        }
        visiting.clear();
    }
    Ok(locations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_a_deep_chain_even_when_the_leaf_is_visited_first() {
        let links = (1..=20_000)
            .map(|i| {
                (
                    Id::from_u128(i),
                    WorkItemLinks {
                        parent_id: (i < 20_000).then(|| Id::from_u128(i + 1)),
                        project_id: (i == 20_000).then(|| Id::from_u128(30_000)),
                    },
                )
            })
            .collect();
        let locations = resolve_work_item_locations(&links).unwrap();
        assert_eq!(locations[&Id::from_u128(1)].depth, 20_000);
        assert_eq!(
            locations[&Id::from_u128(1)].project_id,
            Some(Id::from_u128(30_000))
        );
    }
}
