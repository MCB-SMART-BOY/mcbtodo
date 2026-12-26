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

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DailyAction {
    /// Creates an item in the session's selected scope.
    Add {
        title: String,
    },
    Rename {
        item: ItemId,
        title: String,
    },
    Inbox {
        item: ItemId,
        present: bool,
    },
    Require {
        item: ItemId,
        prerequisite: ItemId,
        present: bool,
    },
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
    /// Replace all intervals on one item atomically. Empty clears the schedule.
    Segments {
        item: ItemId,
        blocks: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    },
    ClearSchedule(ItemId),
    Undo(CommitId),
}

/// An immutable intent, including the original baseline and business times.
/// Reusing a clone retains the same request ID.
#[derive(Clone)]
pub struct PreparedDaily {
    input: &'static str,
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
            input: self.input,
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
        if (needs_description(&self.request) && review.changes.is_empty())
            || review.base != self.request.base
            || review.request_id != self.request.request_id
            || service::DailyReview::request_id_from_proof(&review.proof) != Some(review.request_id)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(DailyReview {
            prepared: self.clone(),
            raw: Box::new(review),
        })
    }
}

/// The proof stays private. Confirmation reuses the exact reviewed request.
#[derive(Clone)]
pub struct DailyReview {
    prepared: PreparedDaily,
    pub(crate) raw: Box<service::DailyReview>,
}
impl DailyReview {
    pub fn id(&self) -> RequestId {
        self.prepared.id()
    }
    pub fn base(&self) -> &Cursor {
        self.prepared.base()
    }
    pub fn changes(&self) -> &[String] {
        &self.raw.changes
    }
    /// Advisory overlaps from an explicit preview. Parallel schedules are allowed.
    pub fn conflicts(&self) -> &[String] {
        &self.raw.conflicts
    }
    pub fn pending(&self) -> Pending {
        self.prepared.pending()
    }
}

// A new item must be visible in the preview. A prerequisite decision
// must explicitly describe even an unchanged edge before confirmation.
pub(crate) fn needs_description(request: &Request) -> bool {
    matches!(
        &request.actions[..],
        [Action::Add { .. } | Action::Require { .. }]
            | [
                Action::Inbox { present: false, .. },
                Action::Schedule { .. }
            ]
    )
}

pub(crate) fn validate_title(title: &str) -> Result<(), ClientError> {
    if title.trim().is_empty() || title.len() > 4096 || title.contains('\0') {
        return Err(ClientError::InvalidRequest);
    }
    Ok(())
}

impl Session {
    /// Prepare locally. The service supports one direct edit, filing and
    /// scheduling one inbox item, or a homogeneous completion/reopen batch.
    pub fn prepare_daily(
        &self,
        base: &Cursor,
        zone: TimeZone,
        actions: impl IntoIterator<Item = DailyAction>,
    ) -> Result<PreparedDaily, ClientError> {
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
            [Add { title }] => Action::Add {
                id: Id::new_v4(),
                home: self.scope().0,
                title: title.clone(),
                requires: Vec::new(),
            },
            [Rename { item, title }] => Action::Edit {
                id: item.0,
                title: title.clone(),
            },
            [Inbox { item, present }] => Action::Inbox {
                id: item.0,
                present: *present,
            },
            [
                Inbox {
                    item,
                    present: false,
                },
                Schedule {
                    item: other,
                    start,
                    end,
                },
            ] if item == other && start < end => {
                let mut prepared = self.prepare_action(
                    base,
                    zone,
                    Action::Inbox {
                        id: item.0,
                        present: false,
                    },
                )?;
                prepared.request.actions.push(Action::Schedule {
                    id: item.0,
                    block: Some(TimeBlock {
                        start: *start,
                        end: *end,
                    }),
                });
                return Ok(prepared);
            }
            [
                Require {
                    item,
                    prerequisite,
                    present,
                },
            ] => Action::Require {
                id: item.0,
                prerequisite: prerequisite.0,
                present: *present,
            },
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
            [Segments { item, blocks }]
                if blocks.len() <= 32 && blocks.iter().all(|(start, end)| start < end) =>
            {
                Action::Segments {
                    id: item.0,
                    blocks: blocks
                        .iter()
                        .map(|&(start, end)| TimeBlock { start, end })
                        .collect(),
                }
            }
            [ClearSchedule(item)] => Action::Schedule {
                id: item.0,
                block: None,
            },
            [Undo(commit)] => Action::Undo { commit: commit.0 },
            _ => return Err(ClientError::InvalidRequest),
        };
        self.prepare_action(base, zone, action)
    }

    pub(crate) fn prepare_action(
        &self,
        base: &Cursor,
        zone: TimeZone,
        action: Action,
    ) -> Result<PreparedDaily, ClientError> {
        self.check(base)?;
        if base.zone.is_some_and(|z| z != zone) {
            return Err(ClientError::ContextMismatch);
        }
        if let Action::Add { title, .. } | Action::Edit { title, .. } = &action {
            validate_title(title)?;
        }
        let request = Request {
            request_id: Id::new_v4(),
            base: base.raw.clone(),
            actions: vec![action],
        };
        Ok(PreparedDaily {
            input: Pending::source(self.client.input())?,
            base: base.clone(),
            zone,
            request,
        })
    }

    /// Request the service's preview without committing anything.
    pub fn preview(&self, prepared: &PreparedDaily) -> Result<DailyReview, ClientError> {
        self.check(prepared.base())?;
        if prepared.input != self.client.input() {
            return Err(ClientError::ContextMismatch);
        }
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
        self.send_daily(&review.prepared, Some(review.raw.proof.clone()))
    }
    fn send_daily(&self, prepared: &PreparedDaily, proof: Option<String>) -> SubmitOutcome {
        use SubmitOutcome::*;
        if let Err(e) = self.check(prepared.base()) {
            return NotSent(e);
        }
        self.send_write(
            &prepared.request.base,
            prepared.pending(),
            prepared.command(false, proof),
            Some(prepared),
        )
    }

    /// All write exchanges validate the request binding before I/O. A response
    /// that cannot be tied to the original decision must be reconciled.
    pub(crate) fn send_write(
        &self,
        base: &mcbtodo_domain::workspace::Cursor,
        pending: Pending,
        command: Command,
        review: Option<&PreparedDaily>,
    ) -> SubmitOutcome {
        use SubmitOutcome::*;
        if pending.context != self.context
            || pending.input != self.client.input()
            || base.root != self.context.root.0
            || base.epoch != self.context.epoch.0
        {
            return NotSent(ClientError::ContextMismatch);
        }
        let unknown = |reason| OutcomeUnknown { pending, reason };
        match self.exchange(command) {
            Err(ExchangeError::NotSent(e)) => NotSent(ClientError::protocol(e)),
            Err(ExchangeError::Rejected(failure)) => Rejected(ClientError::code(failure.code)),
            Err(ExchangeError::Unknown(e)) => unknown(ClientError::protocol(e)),
            Ok(Reply::Review(r)) => review
                .ok_or(ClientError::InvalidResponse)
                .and_then(|p| p.review(*r))
                .map_or_else(unknown, Review),
            Ok(Reply::Receipt(r)) => {
                if !crate::outcome::matches_decision(base, &r) {
                    return unknown(ClientError::InvalidResponse);
                }
                self.validate_receipt(pending.id(), r)
                    .map_or_else(unknown, Acknowledged)
            }
            _ => unknown(ClientError::InvalidResponse),
        }
    }
}
