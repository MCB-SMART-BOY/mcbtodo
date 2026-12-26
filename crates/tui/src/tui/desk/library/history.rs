//! Store document identities, not text. Every return through history must go
//! back through the ordinary revision-checked reader and its access checks.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) center: Id,
    pub(super) selected: Id,
    pub(super) work: Option<Id>,
    pub(super) list: bool,
    pub(super) page: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Visit {
    pub(super) target: Target,
    pub(super) chosen: Option<Id>,
    pub(super) map: Option<Position>,
}

impl Visit {
    pub(super) fn from(s: &Snapshot) -> Self {
        Self {
            target: s.target,
            chosen: s.id(),
            map: None,
        }
    }
}
#[derive(Default)]
pub(super) struct Trail {
    sides: [Vec<Visit>; 2],
}

impl Trail {
    pub(super) fn remember(&mut self, from: Visit, to: Visit, direction: Option<bool>) {
        if let Some(forward) = direction {
            self.sides[usize::from(forward)].pop();
        } else {
            if from == to {
                return;
            }
            self.sides[1].clear();
        }
        let stack = &mut self.sides[usize::from(direction == Some(false))];
        if stack.last() != Some(&from) {
            if stack.len() == 100 {
                stack.remove(0);
            }
            stack.push(from);
        }
    }
    pub(super) fn next(&self, forward: bool) -> Option<Visit> {
        self.sides[usize::from(forward)].last().copied()
    }
}
