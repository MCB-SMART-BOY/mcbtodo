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
}
