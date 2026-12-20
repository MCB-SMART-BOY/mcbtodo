//! Window-local SDK requests. A background callback owns only one turn in the
//! window that issued it, even when two windows show the exact same snapshot.
use mcbtodo_client::{
    ClientError,
    desk::Desk,
    model::{Id, workspace::Cursor},
};

// Keep private content hidden after a denied read, including through a later
// network error. Only a successful read in this session restores visibility.
pub(crate) fn hide_after_read(hidden: bool, result: &anyhow::Result<bool>) -> bool {
    match result {
        Ok(_) => false,
        Err(error) => {
            hidden
                || matches!(
                    error.downcast_ref::<ClientError>(),
                    Some(
                        ClientError::PermissionDenied
                            | ClientError::Authentication
                            | ClientError::ContextMismatch
                            | ClientError::RootChanged
                    )
                )
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Observation {
    user: Id,
    session: Option<Id>,
    scope: Id,
    cursor: Cursor,
    day: chrono::NaiveDate,
}

impl Observation {
    pub(crate) fn capture(desk: &Desk) -> Self {
        Self {
            user: desk.user_id(),
            session: desk.session_id(),
            scope: desk.scope,
            cursor: desk.view.cursor.clone(),
            day: desk.view.date,
        }
    }

    pub(crate) fn same_identity(&self, desk: &Desk) -> bool {
        self.user == desk.user_id()
            && self.session == desk.session_id()
            && self.cursor.root == desk.view.cursor.root
            && self.cursor.epoch == desk.view.cursor.epoch
    }

    pub(crate) fn same_scope(&self, desk: &Desk) -> bool {
        self.same_identity(desk) && self.scope == desk.scope
    }
}

#[derive(PartialEq)]
pub(crate) struct Completion {
    item: Id,
    seen: Observation,
}

impl Completion {
    pub(crate) fn capture(desk: &Desk) -> Option<Self> {
        Some(Self {
            item: desk.focus?,
            seen: Observation::capture(desk),
        })
    }

    fn current(&self, desk: &Desk) -> bool {
        Some(self.item) == desk.focus && self.seen == Observation::capture(desk)
    }

    pub(crate) fn apply(&self, desk: &mut Desk) -> anyhow::Result<()> {
        anyhow::ensure!(self.current(desk), "工作已变化，请重新选择。");
        desk.complete(self.item, &self.seen.cursor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompletionState {
    Ready,
    Pending,
    Saved,
}

impl CompletionState {
    pub(crate) fn read(desk: &Desk) -> Self {
        Self::from_flags(
            desk.pending_completion().is_some(),
            desk.completion_needs_refresh(),
        )
    }

    fn from_flags(pending: bool, needs_refresh: bool) -> Self {
        if pending {
            Self::Pending
        } else if needs_refresh {
            Self::Saved
        } else {
            Self::Ready
        }
    }

    pub(crate) fn can_submit(self, sending: bool) -> bool {
        !sending && self == Self::Ready
    }
}

pub(crate) struct Ticket {
    id: Id,
    seen: Observation,
}

impl Ticket {
    pub(crate) fn valid(&self, shown: &Desk, next: &Desk) -> bool {
        // A navigation command may change scope or day but never identity.
        self.seen == Observation::capture(shown)
            && self.seen.same_identity(next)
            && next.view.cursor.seq >= self.seen.cursor.seq
    }
}

pub(crate) struct WindowSession {
    idle: Option<Desk>,
    active: Option<Id>,
}

impl WindowSession {
    pub(crate) fn new(desk: Desk) -> Self {
        Self {
            idle: Some(desk),
            active: None,
        }
    }

    pub(crate) fn as_mut(&mut self) -> Option<&mut Desk> {
        self.idle.as_mut()
    }

    pub(crate) fn begin(&mut self) -> Option<(Desk, Ticket)> {
        let desk = self.idle.take()?;
        let ticket = Ticket {
            id: Id::new_v4(),
            seen: Observation::capture(&desk),
        };
        self.active = Some(ticket.id);
        Some((desk, ticket))
    }

    pub(crate) fn expects(&self, ticket: &Ticket) -> bool {
        self.active == Some(ticket.id)
    }

    pub(crate) fn restore(&mut self, desk: Desk) {
        *self = Self::new(desk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::workspace::View;

    fn example() -> Desk {
        let view = View {
            cursor: Cursor {
                root: Id::from_u128(1),
                epoch: Id::from_u128(2),
                seq: 3,
                digest: "seen".into(),
            },
            date: "2026-12-19".parse().unwrap(),
            timezone: "UTC".into(),
            rows: vec![],
        };
        let mut desk = Desk::from_view("socket".into(), "vault".into(), chrono_tz::UTC, None, view);
        desk.focus = Some(Id::from_u128(4));
        desk
    }

    #[test]
    fn completion_is_bound_to_the_observed_item_scope_identity_and_full_cursor() {
        let mut desk = example();
        let action = Completion::capture(&desk).unwrap();
        assert!(action.current(&desk));
        assert_eq!(action.item, Id::from_u128(4));
        desk.focus = Some(Id::from_u128(5));
        assert!(!action.current(&desk));
        desk = example();
        desk.scope = Id::from_u128(6);
        assert!(!action.current(&desk));
        desk = example();
        std::sync::Arc::make_mut(&mut desk.view).cursor.digest = "another".into();
        assert!(!action.current(&desk));
        desk = example();
        let mut other_user = action;
        other_user.seen.user = Id::from_u128(7);
        assert!(!other_user.current(&desk));
        let mut other_session = Completion::capture(&desk).unwrap();
        other_session.seen.session = Some(Id::from_u128(10));
        assert!(!other_session.current(&desk));
        desk.focus = None;
        assert!(Completion::capture(&desk).is_none());
    }

    #[test]
    fn a_transient_disconnect_cannot_restore_a_revoked_view() {
        let denied = Err(anyhow::Error::new(ClientError::PermissionDenied).context("read"));
        let offline = Err(anyhow::Error::new(ClientError::Unavailable));
        assert!(!hide_after_read(false, &offline));
        assert!(hide_after_read(false, &denied));
        assert!(hide_after_read(true, &offline));
        assert!(!hide_after_read(true, &Ok(false)));
    }

    #[test]
    fn two_windows_reject_each_others_results_and_delayed_callbacks() {
        let first = example();
        let second = first.independent_view();
        let mut a = WindowSession::new(first.clone());
        let mut b = WindowSession::new(second.clone());
        let (desk_a, ticket_a) = a.begin().unwrap();
        assert!(a.begin().is_none());
        let (desk_b, ticket_b) = b.begin().unwrap();
        assert!(!a.expects(&ticket_b));
        assert!(!b.expects(&ticket_a));
        assert!(ticket_a.valid(&first, &desk_a));
        b.restore(desk_b);
        assert!(!b.expects(&ticket_b));
        let (_, newer) = b.begin().unwrap();
        assert!(b.expects(&newer));
        assert!(!b.expects(&ticket_b));
        assert!(a.expects(&ticket_a));
        let mut stale = first.clone();
        std::sync::Arc::make_mut(&mut stale.view).cursor.seq += 1;
        assert!(!ticket_a.valid(&stale, &desk_a));
        assert!(ticket_a.valid(&first, &stale));
        std::sync::Arc::make_mut(&mut stale.view).cursor.epoch = Id::from_u128(8);
        assert!(!ticket_a.valid(&first, &stale));
        let mut foreign = ticket_a;
        foreign.seen.user = Id::from_u128(9);
        assert!(!foreign.valid(&first, &desk_a));
    }

    #[test]
    fn lost_reply_and_failed_refresh_are_distinct_and_neither_resubmits() {
        assert_eq!(
            CompletionState::from_flags(false, false),
            CompletionState::Ready
        );
        assert_eq!(
            CompletionState::from_flags(true, false),
            CompletionState::Pending
        );
        assert_eq!(
            CompletionState::from_flags(false, true),
            CompletionState::Saved
        );
        assert!(CompletionState::Ready.can_submit(false));
        assert!(!CompletionState::Ready.can_submit(true));
        assert!(!CompletionState::Pending.can_submit(false));
        assert!(!CompletionState::Saved.can_submit(false));
    }
}
