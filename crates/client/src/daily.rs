use crate::{
    ClientError, CommitId, Cursor, Date, DateTime, ItemId, Pending, RequestId, Session,
    SubmitOutcome, TimeZone, Utc,
};
use mcbtodo_domain::{
    Id,
    workspace::{
        Action, Request, TimeBlock,
        service::{self, Command, Reply},
    },
};
use mcbtodo_protocol::workspace::ExchangeError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DailyAction {
    Complete(ItemId),
    Reopen(ItemId),
    Due {
        item: ItemId,
        date: Option<Date>,
    },
    Schedule {
        item: ItemId,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
    ClearSchedule(ItemId),
    Undo(CommitId),
}

/// An immutable intent, including the original baseline and business times.
/// Reusing a clone retains the same request ID.
#[derive(Clone)]
pub struct PreparedDaily {
    base: Cursor,
    zone: TimeZone,
    request: Request,
}
impl PreparedDaily {
    pub fn id(&self) -> RequestId {
        RequestId(self.request.request_id)
    }
    pub fn base(&self) -> &Cursor {
        &self.base
    }
    pub fn timezone(&self) -> TimeZone {
        self.zone
    }
    pub fn pending(&self) -> Pending {
        Pending {
            context: self.base.context,
            id: self.id(),
        }
    }
    fn command(&self, preview: bool, confirm: Option<String>) -> Command {
        Command::Daily {
            request: self.request.clone(),
            timezone: self.zone.name().to_owned(),
            preview,
            confirm,
        }
    }
    fn review(&self, review: service::DailyReview) -> Result<DailyReview, ClientError> {
        if review.base != self.request.base
            || review.request_id != self.request.request_id
            || service::DailyReview::request_id_from_proof(&review.proof) != Some(review.request_id)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(DailyReview {
            prepared: self.clone(),
            review: Box::new(review),
        })
    }
}

/// The proof stays private. Confirmation reuses the exact reviewed request.
#[derive(Clone)]
pub struct DailyReview {
    prepared: PreparedDaily,
    review: Box<service::DailyReview>,
}
impl DailyReview {
    pub fn id(&self) -> RequestId {
        self.prepared.id()
    }
    pub fn base(&self) -> &Cursor {
        self.prepared.base()
    }
    pub fn changes(&self) -> &[String] {
        &self.review.changes
    }
    pub fn conflicts(&self) -> &[String] {
        &self.review.conflicts
    }
    pub fn pending(&self) -> Pending {
        self.prepared.pending()
    }
}

impl Session {
    /// Prepare locally. The service supports one direct edit or an ordered,
    /// homogeneous completion/reopen batch. Mixed edits require a plan.
    pub fn prepare_daily(
        &self,
        base: &Cursor,
        zone: TimeZone,
        actions: impl IntoIterator<Item = DailyAction>,
    ) -> Result<PreparedDaily, ClientError> {
        self.check(base)?;
        if base.zone.is_some_and(|z| z != zone) {
            return Err(ClientError::ContextMismatch);
        }
        let actions: Vec<_> = actions
            .into_iter()
            .take(mcbtodo_domain::MAX_DONE_TARGETS + 1)
            .collect();
        if actions.len() > mcbtodo_domain::MAX_DONE_TARGETS {
            return Err(ClientError::InvalidRequest);
        }
        use DailyAction::*;
        let action = match actions.as_slice() {
            [Complete(_), ..] | [Reopen(_), ..] => {
                let done = matches!(actions[0], Complete(_));
                let items = actions
                    .iter()
                    .map(|action| match action {
                        Complete(id) if done => Ok(id.0),
                        Reopen(id) if !done => Ok(id.0),
                        _ => Err(ClientError::InvalidRequest),
                    })
                    .collect::<Result<_, _>>()?;
                if done {
                    Action::Done { items }
                } else {
                    Action::Reopen { items }
                }
            }
            [Due { item, date }] => Action::Due {
                id: item.0,
                due: *date,
            },
            [Schedule { item, start, end }] if start < end => Action::Schedule {
                id: item.0,
                block: Some(TimeBlock {
                    start: *start,
                    end: *end,
                }),
            },
            [ClearSchedule(item)] => Action::Schedule {
                id: item.0,
                block: None,
            },
            [Undo(commit)] => Action::Undo { commit: commit.0 },
            _ => return Err(ClientError::InvalidRequest),
        };
        let request = Request {
            request_id: Id::new_v4(),
            base: base.raw.clone(),
            actions: vec![action],
        };
        Ok(PreparedDaily {
            base: base.clone(),
            zone,
            request,
        })
    }

    /// Request the service's preview without committing anything.
    pub fn preview(&self, prepared: &PreparedDaily) -> Result<DailyReview, ClientError> {
        self.check(prepared.base())?;
        let Reply::Review(review) = self.read(prepared.command(true, None))? else {
            return Err(ClientError::InvalidResponse);
        };
        prepared.review(*review)
    }

    /// Send exactly one write. Acknowledgement is final even when a later
    /// board refresh fails. Unknown outcomes require a separate receipt query.
    pub fn submit(&self, prepared: &PreparedDaily) -> SubmitOutcome {
        self.send_daily(prepared, None)
    }

    pub fn confirm(&self, review: &DailyReview) -> SubmitOutcome {
        self.send_daily(&review.prepared, Some(review.review.proof.clone()))
    }
    fn send_daily(&self, prepared: &PreparedDaily, proof: Option<String>) -> SubmitOutcome {
        use SubmitOutcome::*;
        if let Err(e) = self.check(prepared.base()) {
            return NotSent(e);
        }
        let unknown = |reason| OutcomeUnknown {
            pending: prepared.pending(),
            reason,
        };
        match self.exchange(prepared.command(false, proof)) {
            Err(ExchangeError::NotSent(e)) => NotSent(ClientError::protocol(e)),
            Err(ExchangeError::Rejected(failure)) => Rejected(ClientError::code(failure.code)),
            Err(ExchangeError::Unknown(e)) => unknown(ClientError::protocol(e)),
            Ok(Reply::Review(r)) => prepared.review(*r).map_or_else(unknown, Review),
            Ok(Reply::Receipt(r)) => {
                let base = &prepared.request.base;
                if (r.commit.is_none() && r.cursor != *base)
                    || (r.commit.is_some() && base.seq.checked_add(1) != Some(r.cursor.seq))
                {
                    return unknown(ClientError::InvalidResponse);
                }
                self.validate_receipt(prepared.id(), r)
                    .map_or_else(unknown, Acknowledged)
            }
            _ => unknown(ClientError::InvalidResponse),
        }
    }
}
