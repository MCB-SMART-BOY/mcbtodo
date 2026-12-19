//! The client keeps the relative order of surviving rows. For a permutation of
//! UUIDs, the longest increasing subsequence of old indices is exactly the
//! largest set that can stay in place after removals and insertions.
use super::{BTreeMap, Id};

#[derive(Default, Debug)]
pub(super) struct RowPatch {
    pub changed: Vec<usize>,
    pub removed: Vec<(usize, Id)>,
    pub inserted: Vec<usize>,
}

impl RowPatch {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.removed.is_empty()
    }

    /// A single insertion, removal or move shifts a contiguous range by one.
    /// Adjust index values in a linear pass, avoiding a tree lookup per row.
    pub fn shift(&mut self, positions: &mut BTreeMap<Id, usize>, id: Id, dest: Option<usize>) {
        let old = positions.remove(&id);
        if let Some(i) = dest {
            self.changed.push(i);
        }
        if old != dest {
            let end = positions.len();
            let start = old.unwrap_or(end);
            let target = dest.unwrap_or(end);
            if start != target {
                for index in positions.values_mut() {
                    if (start < *index) && (*index <= target) {
                        *index -= 1;
                    } else if (target <= *index) && (*index < start) {
                        *index += 1;
                    }
                }
            }
            if let Some(i) = old {
                self.removed.push((i, id));
            }
            if let Some(i) = dest {
                self.inserted.push(i);
            }
        }
        if let Some(i) = dest {
            positions.insert(id, i);
        }
    }

    pub fn arrange(&mut self, positions: &BTreeMap<Id, usize>, order: &[Id], deleted: &[Id]) {
        self.arrange_range(positions, order, 0, deleted)
    }

    pub fn arrange_range(
        &mut self,
        positions: &BTreeMap<Id, usize>,
        order: &[Id],
        offset: usize,
        deleted: &[Id],
    ) {
        self.removed
            .extend(deleted.iter().map(|&id| (positions[&id], id)));
        let mut survivors = Vec::with_capacity(order.len());
        for (i, id) in order.iter().enumerate() {
            let dest = offset + i;
            if let Some(&old) = positions.get(id) {
                survivors.push((old, dest));
            } else {
                self.inserted.push(dest);
            }
        }
        // Plain insertions and deletions don't need a subsequence search.
        if !survivors.is_sorted() {
            let mut tails: Vec<usize> = Vec::new();
            let mut previous = Vec::with_capacity(survivors.len());
            for (i, &(old, _)) in survivors.iter().enumerate() {
                let length = tails.partition_point(|&j| survivors[j].0 < old);
                previous.push(length.checked_sub(1).map(|n| tails[n]));
                if length == tails.len() {
                    tails.push(i);
                } else {
                    tails[length] = i;
                }
            }
            let mut keep = tails.pop();
            for (i, &(old, dest)) in survivors.iter().enumerate().rev() {
                if keep == Some(i) {
                    keep = previous[i];
                } else {
                    self.removed.push((old, order[dest - offset]));
                    self.inserted.push(dest);
                }
            }
            self.inserted.sort_unstable();
        }
        self.removed.sort_unstable();
        self.changed.extend(&self.inserted);
    }

    pub fn finish(&mut self) {
        self.changed.sort_unstable();
        self.changed.dedup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_permutation_keeps_longest_unchanged_subsequence() {
        let old = [1, 2, 3, 4, 5, 6, 7, 8].map(Id::from_u128);
        let next = [5, 1, 2, 9, 4, 6, 8, 7].map(Id::from_u128);
        let positions = old.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let mut patch = RowPatch::default();
        patch.arrange(&positions, &next, &[old[2]]);
        // Delete and add one, move two. Shifts do not need replacement rows.
        assert_eq!(patch.removed.len(), 3);
        assert_eq!(patch.inserted.len(), 3);
        let mut rows = old.to_vec();
        for &(i, id) in patch.removed.iter().rev() {
            assert_eq!(rows.remove(i), id);
        }
        for &i in &patch.inserted {
            rows.insert(i, next[i]);
        }
        assert_eq!(rows, next);
    }
}
