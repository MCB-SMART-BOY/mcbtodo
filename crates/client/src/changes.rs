//! Authorized historical invalidation, independent of the board projection.
//! Never export raw journal entries (they can include session verifiers).
use crate::{Capability, ClientError, Cursor, ItemId, Session};
use mcbtodo_domain::workspace::{
    Change,
    service::{Command, Reply},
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

impl Session {
    /// Full history is available only in the local owner's root session.
    pub fn changes(&self, base: &Cursor, limit: usize) -> Result<ChangePage, ClientError> {
        self.check(base)?;
        if !self.client.capabilities().supports(Capability::Changes) {
            return Err(ClientError::Incompatible);
        }
        if self.context.session.is_some() || self.context.scope.0 != self.context.root.0 {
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
        let head = self.cursor(page.head, None)?;
        if page.base != base.raw || page.batches.len() > limit {
            return Err(ClientError::InvalidResponse);
        }
        let mut batches = Vec::new();
        let mut previous = base;
        for batch in page.batches {
            let cursor = self.cursor(batch.cursor, None)?;
            if previous.sequence().checked_add(1) != Some(cursor.sequence()) {
                return Err(ClientError::InvalidResponse);
            }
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
            previous = batches.last().expect("pushed batch").cursor();
        }
        let more = previous.sequence() < head.sequence();
        if (more && batches.is_empty()) || (!more && previous.raw != head.raw) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(ChangePage {
            base: base.clone(),
            batches,
            more,
        })
    }
}
