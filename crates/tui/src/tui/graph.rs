use std::collections::BTreeMap;

use mcbtodo_domain::{Id, WorkUnitDependencyPreview, WorkUnitGraphNode};

pub(super) struct Node {
    pub(super) id: Id,
    pub(super) title: String,
    pub(super) blocked: bool,
    pub(super) status: mcbtodo_domain::WorkUnitStatus,
    pub(super) prerequisites: Vec<usize>,
    pub(super) dependents: Vec<usize>,
}

pub(super) type Edit = WorkUnitDependencyPreview;

pub(super) fn nodes(items: &[WorkUnitGraphNode]) -> Vec<Node> {
    let indices: BTreeMap<_, _> = items
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    items
        .iter()
        .map(|node| Node {
            id: node.id,
            title: node.title.clone(),
            blocked: node.blocked,
            status: node.status,
            prerequisites: node
                .prerequisites
                .iter()
                .filter_map(|id| indices.get(id).copied())
                .collect(),
            dependents: node
                .dependents
                .iter()
                .filter_map(|id| indices.get(id).copied())
                .collect(),
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Submission {
    pub(super) target: Id,
    pub(super) prerequisites: Vec<Id>,
    pub(super) revision: String,
}
