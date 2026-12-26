//! Poll a shared, read-only workbench without copying inactive conversations
//! and undo histories on every idle timer tick.
use super::*;

impl Desk {
    /// Reconcile pending writes before reading the board. On an ordinary poll
    /// query the resident and device first, copying only when something changed.
    /// A view held by another reader remains bound to the original observation.
    pub fn poll_snapshot(snapshot: &mut Arc<Self>) -> Result<bool> {
        if !matches!(snapshot.write_status(), WriteStatus::Ready) {
            return Arc::make_mut(snapshot).with_feedback(Self::poll_workspace);
        }
        let update = snapshot.board_update()?;
        Self::apply_snapshot(snapshot, update)
    }

    /// Refresh the visible board during a question. Only the worker holding
    /// the conversation lock can read back a write or replace the transcript.
    pub fn poll_question_board(snapshot: &mut Arc<Self>) -> Result<bool> {
        let update = snapshot.board_update()?;
        if !update.reset && update.view.cursor == snapshot.view.cursor {
            return Ok(false);
        }
        Arc::make_mut(snapshot).with_feedback(|desk| {
            desk.refresh_rights()?;
            desk.apply_board(update)
        })
    }

    /// Rejoin a question worker with its own window's latest read. The worker
    /// owns the private reply, draft receipts and write history. The newer
    /// board owns the visible rows, permissions and plan projection.
    #[must_use]
    pub fn merge_question_board(&mut self, shown: &Self) -> bool {
        let incoming = &shown.view.cursor;
        let worker = &self.view.cursor;
        if !Arc::ptr_eq(&self.stream, &shown.stream)
            || self.user_id() != shown.user_id()
            || self.session_id() != shown.session_id()
            || self.scope != shown.scope
            || self.conversation_id() != shown.conversation_id()
            || self.date != shown.date
            || self.zone != shown.zone
            || incoming.root != worker.root
            || incoming.epoch != worker.epoch
            || (incoming.seq == worker.seq && incoming.digest != worker.digest)
        {
            return false;
        }
        if incoming.seq > worker.seq
            || (incoming.seq == worker.seq && shown.view.date > self.view.date)
        {
            self.view = Arc::clone(&shown.view);
            self.scopes.clone_from(&shown.scopes);
            self.rights.clone_from(&shown.rights);
            self.plans.clone_from(&shown.plans);
            self.plan.clone_from(&shown.plan);
            self.cancel();
        }
        if shown.focus.is_none()
            || self
                .view
                .rows
                .iter()
                .any(|r| Some(r.item.id) == shown.focus)
        {
            self.focus = shown.focus;
        }
        true
    }

    fn apply_snapshot(snapshot: &mut Arc<Self>, update: BoardUpdate) -> Result<bool> {
        let rules = snapshot.device_rules();
        let permissions = rules != snapshot.agent_rules;
        if !update.reset
            && update.view.cursor == snapshot.view.cursor
            && !permissions
            && !snapshot.chats_changed()
        {
            return Ok(false);
        }
        Arc::make_mut(snapshot).with_feedback(|desk| {
            let board = desk.refresh_update(update)?;
            desk.agent_rules = rules;
            Ok(desk.refresh_chats() || board || permissions)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::Cursor;

    #[test]
    fn idle_poll_shares_the_observation_and_a_changed_one_leaves_readers_untouched() -> Result<()> {
        let view = View {
            cursor: Cursor {
                root: Id::new_v4(),
                epoch: Id::new_v4(),
                seq: 1,
                digest: "seen".into(),
            },
            date: "2026-12-19".parse()?,
            timezone: "UTC".into(),
            rows: vec![],
        };
        let mut desk = Desk::from_view(
            "socket".into(),
            "root".into(),
            chrono_tz::UTC,
            None,
            view.clone(),
        );
        desk.refresh_agent_access();
        let first = Arc::new(desk);
        let mut next = Arc::clone(&first);
        let mut update = BoardUpdate {
            view,
            reset: false,
            removed: vec![],
            scopes: None,
            plans: None,
        };
        assert!(!Desk::apply_snapshot(&mut next, update.clone())?);
        assert!(Arc::ptr_eq(&next, &first));
        update.view.cursor.seq += 1;
        assert!(Desk::apply_snapshot(&mut next, update)?);
        assert!(!Arc::ptr_eq(&next, &first));
        assert_eq!(first.view.cursor.seq, 1);
        assert_eq!(next.view.cursor.seq, 2);
        Ok(())
    }

    #[test]
    fn a_long_question_accepts_only_a_consistent_board_from_the_same_window() -> Result<()> {
        let view = View {
            cursor: Cursor {
                root: Id::new_v4(),
                epoch: Id::new_v4(),
                seq: 1,
                digest: "seen".into(),
            },
            date: "2026-12-19".parse()?,
            timezone: "UTC".into(),
            rows: vec![],
        };
        let mut question =
            Desk::from_view("socket".into(), "root".into(), chrono_tz::UTC, None, view);
        let mut read = question.clone();
        question.say("private");
        let messages = question.messages.clone();
        Arc::make_mut(&mut read.view).cursor.seq += 1;
        assert!(question.merge_question_board(&read));
        assert_eq!(question.messages, messages);
        assert_eq!(question.view.cursor, read.view.cursor);
        assert!(!question.merge_question_board(&read.independent_view()));
        Arc::make_mut(&mut read.view).cursor.digest = "fork".into();
        assert!(!question.merge_question_board(&read));
        read = question.clone();
        read.scope = Id::new_v4();
        assert!(!question.merge_question_board(&read));
        read = question.clone();
        Arc::make_mut(&mut read.view).cursor.epoch = Id::new_v4();
        assert!(!question.merge_question_board(&read));
        Ok(())
    }
}
