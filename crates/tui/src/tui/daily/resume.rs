//! Review keeps one coherent query result. Revisions and yesterday's exact
//! block are carried into the editor without another lookup by title.
use super::*;
use mcbtodo_domain::ReviewItem;

pub(in crate::tui) struct Resume {
    pub(in crate::tui) day: NaiveDate,
    pub(in crate::tui) items: Vec<ReviewItem>,
    pub(in crate::tui) changed: bool,
    zone: Tz,
    selected: usize,
}

impl Resume {
    pub(super) fn load(state: &State, paths: &WorkspacePaths) -> Result<Self> {
        let day = state.day;
        let zone = state
            .workspace_zone
            .context("Workspace timezone unavailable")?;
        let items = daemon_client::review(paths, day)?;
        let selected = match &state.overlay {
            Overlay::Resume(old) => old
                .current()
                .and_then(|row| items.iter().position(|new| new.item.id == row.item.id))
                .unwrap_or_else(|| old.selected.min(items.len().saturating_sub(1))),
            _ => 0,
        };
        Ok(Self {
            day,
            items,
            zone,
            selected,
            changed: false,
        })
    }

    pub(in crate::tui) fn position(&self) -> usize {
        self.selected + usize::from(!self.items.is_empty())
    }

    pub(in crate::tui) fn id(&self) -> Option<Id> {
        self.current().map(|r| r.item.id)
    }
    pub(in crate::tui) fn position_id(&mut self, id: Option<Id>) {
        if let Some(i) = self.items.iter().position(|r| Some(r.item.id) == id) {
            self.selected = i;
        }
    }
    pub(in crate::tui) fn current(&self) -> Option<&ReviewItem> {
        self.items.get(self.selected)
    }

    pub(super) fn target(&self, kind: Kind) -> Result<Target> {
        let row = self.current().context("No work selected")?;
        if kind == Kind::Done {
            ensure!(!row.item.blocked, "Blocked · Enter opens Graph");
        }
        let replace = match kind {
            Kind::Move | Kind::Unschedule => {
                Some(row.previous.context("No prior block. Use s to schedule")?)
            }
            _ => None,
        };
        Ok(Target {
            id: row.item.id,
            title: row.item.title.clone(),
            due: row.item.deadline,
            revision: row.revision.clone(),
            replace,
        })
    }

    pub(in crate::tui) fn handle(&mut self, key: KeyEvent) -> Option<Action> {
        let last = self.items.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => return None,
            KeyCode::Char('r') => return Some(Action::Daily(Step::Review)),
            KeyCode::Char('j') | KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = last,
            code if key.kind == KeyEventKind::Press && !self.items.is_empty() => {
                let kind = match code {
                    KeyCode::Enter => return Some(Action::Daily(Step::Show)),
                    KeyCode::Char('s') => Kind::Schedule,
                    KeyCode::Char('m') => Kind::Move,
                    KeyCode::Char('d') => Kind::Due,
                    KeyCode::Char('e') => Kind::Rename,
                    KeyCode::Char('x') => Kind::Done,
                    KeyCode::Char('n') => Kind::Unschedule,
                    KeyCode::Char('f') => Kind::After,
                    _ => return Some(Action::Continue),
                };
                return Some(Action::Daily(Step::Open(kind, String::new())));
            }
            _ => {}
        }
        Some(Action::Continue)
    }

    pub(in crate::tui) fn subtitle(&self) -> String {
        if self.changed {
            return "Vault changed · r refresh".into();
        }
        let Some(row) = self.current() else {
            return self.zone.to_string();
        };
        format!(
            "{} · {} / {} · {}",
            self.zone,
            escaped(&row.item.project),
            escaped(&row.item.task),
            row.item.id
        )
    }

    pub(in crate::tui) fn project(&self) -> ResumeScreen<'_> {
        ResumeScreen {
            selected: self.selected,
            panel: self,
        }
    }
}

pub(in crate::tui) struct ResumeScreen<'a> {
    pub(in crate::tui) selected: usize,
    panel: &'a Resume,
}

impl ResumeScreen<'_> {
    pub(in crate::tui) fn visible(
        &self,
        height: u16,
    ) -> (usize, impl Iterator<Item = String> + '_) {
        let n = usize::from(height.max(1));
        let first = self.selected.saturating_sub(n.saturating_sub(1));
        let zone = self.panel.zone;
        let rows = self
            .panel
            .items
            .iter()
            .skip(first)
            .take(2 * n)
            .map(move |row| {
                let mut text = escaped(&row.item.title);
                if row.item.blocked {
                    text.push_str(" · blocked");
                }
                if row.overdue {
                    text.push_str(" · overdue");
                    if let Some(day) = row.item.deadline.and_then(|d| d.local_date(zone)) {
                        text.push_str(&format!(" {day}"));
                    }
                }
                if row.yesterday {
                    text.push_str(" · yesterday");
                    if let Some(span) = row.previous {
                        text.push_str(&format!(
                            " {}",
                            span.start().with_timezone(&zone).format("%H:%M")
                        ));
                    }
                }
                if row.unscheduled {
                    text.push_str(" · unscheduled");
                }
                text
            });
        (first, rows)
    }

    pub(in crate::tui) fn hint(&self, width: u16) -> &'static str {
        let Some(row) = self.panel.current() else {
            return "r refresh  Esc";
        };
        let hints = if row.previous.is_some() {
            [
                "↑↓ select  m move  s schedule  d due  e edit  x done  Enter graph  r refresh  Esc",
                "m move  s schedule  Enter graph  r refresh  Esc",
                "m move  s add  r  Esc",
            ]
        } else {
            [
                "↑↓ select  s schedule  d due  e edit  x done  Enter graph  r refresh  Esc",
                "s schedule  Enter graph  r refresh  Esc",
                "s schedule  r  Esc",
            ]
        };
        hints
            .into_iter()
            .find(|s| ratatui::text::Line::raw(*s).width() < width.into())
            .unwrap_or("Esc")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{calendar_tests::screen, tests::fixture};
    use mcbtodo_domain::WorkSummary;

    #[test]
    fn review_selection_pins_block_and_revision_and_uses_the_new_day() -> Result<()> {
        let zone = chrono_tz::Asia::Shanghai;
        let old = parse_block("2026-12-18 09:00", "10:00", zone).unwrap();
        let mut state = State::new("2026-12-19".parse()?);
        state.workspace_zone = Some(zone);
        let rows = (0..45)
            .map(|index| ReviewItem {
                item: WorkSummary {
                    id: Id::from_u128(index),
                    title: format!("草稿 {index}"),
                    status: WorkUnitStatus::Todo,
                    project: "项目".into(),
                    task: "任务".into(),
                    blocked: false,
                    deadline: None,
                },
                overdue: true,
                unscheduled: true,
                yesterday: true,
                previous: Some(old),
                revision: format!("rev-{index}"),
            })
            .collect();
        state.overlay = Overlay::Resume(Resume {
            day: state.day,
            zone,
            items: rows,
            selected: 0,
            changed: false,
        });
        let vault = fixture();
        state.handle(KeyCode::End.into(), &vault);
        let tiny = screen(&state, &vault, 24, 5);
        assert!(
            tiny.contains("› 草稿 44") && tiny.contains("m move"),
            "{tiny}"
        );
        let large = screen(&state, &vault, 110, 13);
        assert!(
            large.contains("› 草稿 44 · overdue · yesterday 09:00 · unscheduled"),
            "{large}"
        );
        assert_eq!(
            state.handle(KeyCode::Char('m').into(), &vault),
            Action::Daily(Step::Open(Kind::Move, String::new()))
        );
        let paths = WorkspacePaths::from_home(tempfile::tempdir()?.path().to_owned());
        let mut connected = Workspace::daemon(zone, paths.clone());
        assert!(!state.sync_calendar_demand(&mut connected));
        assert!(!connected.has_pending_read());
        let draft = Draft::open(
            &state,
            &connected,
            &paths,
            Kind::Move,
            "09:00 10:00".into(),
            false,
        )?;
        assert_eq!(draft.block()?.start().date_naive(), state.day);
        let target = draft.target.unwrap();
        assert_eq!(target.replace, Some(old));
        assert_eq!(target.revision, "rev-44");
        assert_eq!(target.id, Id::from_u128(44));
        Ok(())
    }
}
