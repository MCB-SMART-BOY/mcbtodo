use crate::{
    ClientError, CommitId, Cursor, DailyReview, ItemId, RequestId, Session, session::Context,
};
use mcbtodo_domain::workspace::{
    self,
    service::{Command, Reply},
};
use std::{fmt, str::FromStr};

/// Minimal reconciliation metadata. The private local host may persist the
/// Display form before submitting. It contains no ticket, proof or action body.
/// Parsing it grants no authority and cannot reconstruct a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub(crate) input: &'static str,
    pub(crate) context: Context,
    pub(crate) id: RequestId,
}
impl Pending {
    // Only direct work and management submissions have request receipts.
    // Agent plan decisions use plan proofs and never become pending writes.
    pub(crate) fn source(input: &str) -> Result<&'static str, ClientError> {
        ["sdk", "shell", "cli", "mcp"]
            .into_iter()
            .find(|&s| s == input)
            .ok_or(ClientError::InvalidRequest)
    }
    pub fn id(&self) -> RequestId {
        self.id
    }
}
impl fmt::Display for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = &self.context;
        write!(
            f,
            "write/{}/{}/{}/{}/{}/{}/{}",
            self.input,
            c.root,
            c.epoch,
            c.user,
            c.session.map_or_else(|| "-".into(), |s| s.to_string()),
            c.scope,
            self.id
        )
    }
}
impl FromStr for Pending {
    type Err = ClientError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut fields = value.split('/');
        let mut next = || fields.next().ok_or(ClientError::InvalidRequest);
        if next()? != "write" {
            return Err(ClientError::InvalidRequest);
        }
        let input = Self::source(next()?)?;
        let context = Context {
            root: next()?.parse()?,
            epoch: next()?.parse()?,
            user: next()?.parse()?,
            session: match next()? {
                "-" => None,
                text => Some(text.parse()?),
            },
            scope: next()?.parse()?,
        };
        let id = next()?.parse()?;
        if fields.next().is_some() {
            return Err(ClientError::InvalidRequest);
        }
        Ok(Self { context, id, input })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    cursor: Cursor,
    id: RequestId,
    commit: Option<CommitId>,
    created: Vec<ItemId>,
    completed: Vec<ItemId>,
    reopened: Vec<ItemId>,
    unlocked: Vec<ItemId>,
    // The interactive history needs the exact decision and event revisions.
    #[cfg(all(any(unix, windows), feature = "interactive"))]
    pub(crate) raw: Box<workspace::Receipt>,
}
impl Receipt {
    pub fn id(&self) -> RequestId {
        self.id
    }
    /// None is a valid recorded decision with no net change.
    pub fn commit(&self) -> Option<CommitId> {
        self.commit
    }
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    /// IDs allocated by an acknowledged creation, including a recovered one.
    pub fn created(&self) -> &[ItemId] {
        &self.created
    }
    pub fn completed(&self) -> &[ItemId] {
        &self.completed
    }
    pub fn reopened(&self) -> &[ItemId] {
        &self.reopened
    }
    pub fn unlocked(&self) -> &[ItemId] {
        &self.unlocked
    }
}

#[must_use = "a possible lost reply must be reconciled using the original request"]
#[non_exhaustive]
pub enum SubmitOutcome {
    NotSent(ClientError),
    Rejected(ClientError),
    Review(DailyReview),
    Acknowledged(Receipt),
    OutcomeUnknown {
        pending: Pending,
        reason: ClientError,
    },
}

/// Verify the decision relative to the submitted base, not today's head.
/// A durable retry can be older than the client's current observation.
pub(crate) fn matches_decision(base: &workspace::Cursor, receipt: &workspace::Receipt) -> bool {
    let cursor = &receipt.cursor;
    if receipt.commit.is_none() {
        return cursor == base;
    }
    cursor.root == base.root
        && cursor.epoch == base.epoch
        && base.seq.checked_add(1) == Some(cursor.seq)
}

impl Context {
    /// A historical lookup may cross frontends. A submission must also
    /// match the original input, including on durable replays.
    pub(crate) fn check_receipt(
        &self,
        id: RequestId,
        receipt: &workspace::Receipt,
        input: Option<&str>,
    ) -> Result<(), ClientError> {
        if receipt.cursor.root != self.root.0 || receipt.cursor.epoch != self.epoch.0 {
            return Err(ClientError::RootChanged);
        }
        let actor = receipt.actor.as_ref().ok_or(ClientError::InvalidResponse)?;
        if receipt.request_id != id.0
            || actor.user != self.user.0
            || actor.session != self.session.map(|s| s.0)
            || actor.scope != self.scope.0
            || input.is_some_and(|expected| actor.input != expected)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn validate_receipt(
        &self,
        id: RequestId,
        receipt: workspace::Receipt,
    ) -> Result<Receipt, ClientError> {
        self.context
            .check_receipt(id, &receipt, Some(self.client.input()))?;
        let cursor = Cursor {
            raw: receipt.cursor.clone(),
            context: self.context,
            zone: None,
        };
        Ok(Receipt {
            id,
            cursor,
            commit: receipt.commit.map(CommitId),
            created: receipt.created.iter().copied().map(ItemId).collect(),
            completed: receipt.completed.iter().copied().map(ItemId).collect(),
            reopened: receipt.reopened.iter().copied().map(ItemId).collect(),
            unlocked: receipt.unlocked.iter().copied().map(ItemId).collect(),
            #[cfg(all(any(unix, windows), feature = "interactive"))]
            raw: Box::new(receipt),
        })
    }
    /// Query a visible SDK receipt. ReceiptUnavailable does not imply that
    /// the request failed. In particular a write can still be in flight.
    pub fn receipt(&self, id: RequestId) -> Result<Receipt, ClientError> {
        let Reply::Receipt(receipt) = self.read(Command::Receipt { request_id: id.0 })? else {
            return Err(ClientError::InvalidResponse);
        };
        self.validate_receipt(id, receipt)
    }
    /// Safe across process restarts. Check the original binding before I/O.
    pub fn reconcile(&self, pending: &Pending) -> Result<Receipt, ClientError> {
        if pending.context != self.context || pending.input != self.client.input() {
            return Err(ClientError::ContextMismatch);
        }
        self.receipt(pending.id)
    }
}
