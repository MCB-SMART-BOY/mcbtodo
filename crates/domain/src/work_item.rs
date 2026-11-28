use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::{
    DependencyOperation, Id, Priority, WorkItemStatus,
    time::{Deadline, ZonedMoment},
};

/// A patch to the properties of one displayed WorkItem. Identity, placement,
/// status and relationships are outside the property editor's contract.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkItemPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub priority: Option<Priority>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tags: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub estimate: Option<WorkItemFieldEdit<NonZeroU32>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub plan: Option<WorkItemFieldEdit<WorkItemPlan>>,
    #[serde(
        default,
        deserialize_with = "present_deadline",
        skip_serializing_if = "Option::is_none"
    )]
    pub deadline: Option<WorkItemFieldEdit<Deadline>>,
}

/// A change applied to the explicit selected rows of one WorkItem query page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkItemBatchChange {
    Patch { patch: WorkItemPatch },
    Status { status: WorkItemStatus },
    Move { destination: WorkItemDestination },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkItemDestination {
    Independent,
    Project { id: Id },
    Parent { id: Id },
}

fn present_deadline<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<WorkItemFieldEdit<Deadline>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Input {
        Date {
            value: NaiveDate,
        },
        DateTime {
            value: DateTime<FixedOffset>,
            timezone: chrono_tz::Tz,
        },
    }
    use WorkItemFieldEdit::{Clear, Set};
    match WorkItemFieldEdit::<Input>::deserialize(de)? {
        Clear {} => Ok(Some(Clear {})),
        Set {
            value: Input::Date { value },
        } => Ok(Some(Set {
            value: Deadline::Date { value },
        })),
        Set {
            value: Input::DateTime { value, timezone },
        } => {
            let moment = ZonedMoment::new(value, timezone).map_err(serde::de::Error::custom)?;
            Ok(Some(Set {
                value: Deadline::DateTime(moment),
            }))
        }
    }
}

fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(de).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkItemFieldEdit<T> {
    Set { value: T },
    Clear {},
}

impl<T> WorkItemFieldEdit<T> {
    pub fn into_value(self) -> Option<T> {
        match self {
            Self::Set { value } => Some(value),
            Self::Clear {} => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkItemPlan {
    pub start: DateTime<FixedOffset>,
    pub end: DateTime<FixedOffset>,
}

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

impl From<WorkItemPlanningEdit> for WorkItemPatch {
    fn from(value: WorkItemPlanningEdit) -> Self {
        use WorkItemFieldEdit::{Clear, Set};
        let mut patch = Self::default();
        match value {
            WorkItemPlanningEdit::SetEstimate { minutes } => {
                patch.estimate = Some(Set { value: minutes })
            }
            WorkItemPlanningEdit::ClearEstimate => patch.estimate = Some(Clear {}),
            WorkItemPlanningEdit::SetPlan { start, end } => {
                patch.plan = Some(Set {
                    value: WorkItemPlan { start, end },
                })
            }
            WorkItemPlanningEdit::ClearPlan => patch.plan = Some(Clear {}),
        }
        patch
    }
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
