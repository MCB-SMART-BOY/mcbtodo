//! Authorized historical invalidation, independent of the board projection.
//! Never export raw journal entries (they can include session verifiers).
use crate::{Capability, ClientError, Cursor, ItemId, Session};
use mcbtodo_domain::workspace::{
    Change, Cursor as Position,
    service::{Command, Page, Reply},
};

pub struct ChangeBatch {
    cursor: Cursor,
    items: Vec<ItemId>,
    count: usize,
}
impl ChangeBatch {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    /// Direct work-item edits only. Other changes can also affect readiness.
    pub fn edited_items(&self) -> &[ItemId] {
        &self.items
    }
    pub fn change_count(&self) -> usize {
        self.count
    }
}

pub struct ChangePage {
    base: Cursor,
    batches: Vec<ChangeBatch>,
    more: bool,
}
impl ChangePage {
    pub fn base(&self) -> &Cursor {
        &self.base
    }
    pub fn batches(&self) -> &[ChangeBatch] {
        &self.batches
    }
    pub fn has_more(&self) -> bool {
        self.more
    }
    /// After consuming the complete page, resume at the last included batch.
    /// For partial consumption retain the last successfully processed cursor.
    pub fn next_cursor(&self) -> &Cursor {
        self.batches
            .last()
            .map(ChangeBatch::cursor)
            .unwrap_or(&self.base)
    }
}

// Both the compact invalidation feed and the CLI/MCP history projection
// must reject a missing batch before a consumer advances its cursor.
pub(crate) fn validate_page(
    base: &Position,
    limit: usize,
    page: &Page,
) -> Result<bool, ClientError> {
    let same_history = |c: &Position| c.root == base.root && c.epoch == base.epoch;
    if page.base != *base || page.batches.len() > limit || !same_history(&page.head) {
        return Err(ClientError::InvalidResponse);
    }
    let mut previous = base;
    for batch in &page.batches {
        if !same_history(&batch.cursor) || previous.seq.checked_add(1) != Some(batch.cursor.seq) {
            return Err(ClientError::InvalidResponse);
        }
        previous = &batch.cursor;
    }
    let more = previous.seq < page.head.seq;
    if (more && page.batches.is_empty()) || (!more && previous != &page.head) {
        return Err(ClientError::InvalidResponse);
    }
    Ok(more)
}

impl Session {
    /// Full history is available only in the manager's root session.
    pub fn changes(&self, base: &Cursor, limit: usize) -> Result<ChangePage, ClientError> {
        self.check(base)?;
        if !self.client.capabilities().supports(Capability::Changes) {
            return Err(ClientError::Incompatible);
        }
        if !self.client.capabilities().identity().is_owner()
            || self.context.scope.0 != self.context.root.0
        {
            return Err(ClientError::PermissionDenied);
        }
        if !(1..=128).contains(&limit) {
            return Err(ClientError::InvalidRequest);
        }
        let Reply::Changes(page) = self
            .client
            .request(&Command::Changes {
                base: base.raw.clone(),
                limit,
            })
            .map_err(ClientError::exchange)?
        else {
            return Err(ClientError::InvalidResponse);
        };
        let more = validate_page(&base.raw, limit, &page)?;
        let mut batches = Vec::with_capacity(page.batches.len());
        for batch in page.batches {
            let cursor = self.cursor(batch.cursor, None)?;
            let items = batch
                .changes
                .iter()
                .filter_map(|change| match change {
                    Change::Item(w) | Change::RemovedItem(w) => Some(ItemId(w.id)),
                    _ => None,
                })
                .collect();
            batches.push(ChangeBatch {
                cursor,
                items,
                count: batch.changes.len(),
            });
        }
        Ok(ChangePage {
            base: base.clone(),
            batches,
            more,
        })
    }
}

#[test]
fn both_history_projections_reject_gaps_and_swapped_epochs() {
    use mcbtodo_domain::{Id, workspace::service::Batch};
    let base = Position {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 7,
        digest: "a".into(),
    };
    let head = Position {
        seq: 9,
        digest: "c".into(),
        ..base.clone()
    };
    let next = Position {
        seq: 8,
        digest: "b".into(),
        ..base.clone()
    };
    let mut page = Page {
        base: base.clone(),
        head: head.clone(),
        batches: vec![Batch {
            cursor: next,
            changes: vec![],
        }],
    };
    assert!(validate_page(&base, 1, &page).unwrap());
    page.batches[0].cursor = head;
    assert!(validate_page(&base, 1, &page).is_err());
    page.batches[0].cursor.seq = 8;
    page.batches[0].cursor.epoch = Id::new_v4();
    assert!(validate_page(&base, 1, &page).is_err());
}
