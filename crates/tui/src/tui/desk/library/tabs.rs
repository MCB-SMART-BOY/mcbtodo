//! Per-window document tabs share their scroll positions with unchanged
//! revisions. Bodies are still fetched through the worker on every switch.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Shelves {
    current: Option<Place>,
    other: HashMap<Place, Tabs>,
}

#[derive(Hash, PartialEq, Eq)]
struct Place {
    root: Id,
    epoch: Id,
    account: Id,
    login: Option<Id>,
    scope: Id,
}
impl From<&Desk> for Place {
    fn from(desk: &Desk) -> Self {
        Self {
            root: desk.view.cursor.root,
            epoch: desk.view.cursor.epoch,
            account: desk.user_id(),
            login: desk.session_id(),
            scope: desk.scope,
        }
    }
}
impl Shelves {
    pub(super) fn switch(&mut self, desk: &Desk, tabs: Tabs) -> Tabs {
        let next = Place::from(desk);
        let Some(old) = self.current.take() else {
            return Tabs::default();
        };
        if (old.root, old.epoch, old.account, old.login)
            != (next.root, next.epoch, next.account, next.login)
        {
            self.other.clear();
            return Tabs::default();
        }
        if !tabs.tabs.is_empty() {
            self.other.insert(old, tabs);
        }
        self.restore(desk).unwrap_or_default()
    }
    pub(super) fn restore(&mut self, desk: &Desk) -> Option<Tabs> {
        let key = Place::from(desk);
        let tabs = self.other.remove(&key);
        self.current = Some(key);
        tabs
    }
}

#[derive(Default)]
pub(super) struct Tabs {
    tabs: Vec<Tab>,
    preview: Option<Id>,
}

struct Tab {
    id: Id,
    revision: Id,
    viewport: ReviewViewport,
}

impl Tabs {
    pub(super) fn pin(&mut self, id: Id) {
        if self.preview == Some(id) {
            self.preview = None;
        }
    }
    pub(super) fn preview(&mut self, id: Id) {
        if self.position(id).is_some() {
            return;
        }
        if let Some(old) = self.preview.take() {
            self.close(old);
        }
        self.preview = Some(id);
    }
    pub(super) fn refresh(&mut self, s: &Snapshot) {
        let revisions: HashMap<_, _> = s
            .inventory
            .resources
            .iter()
            .map(|r| (r.id, r.revision))
            .collect();
        self.preview = self.preview.filter(|id| revisions.contains_key(id));
        self.tabs.retain_mut(|tab| {
            let Some(&revision) = revisions.get(&tab.id) else {
                return false;
            };
            if revision != tab.revision {
                tab.revision = revision;
                tab.viewport = Default::default();
            }
            true
        });
        if let Target::Object(id) = s.target
            && let Some(&revision) = revisions.get(&id)
            && self.position(id).is_none()
        {
            self.tabs.push(Tab {
                id,
                revision,
                viewport: Default::default(),
            });
        }
    }
    fn position(&self, id: Id) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }
    pub(super) fn viewport(&self, target: Target) -> Option<&ReviewViewport> {
        let Target::Object(id) = target else {
            return None;
        };
        self.position(id).map(|i| &self.tabs[i].viewport)
    }
    pub(super) fn step(&self, current: Option<Id>, next: bool) -> Option<Id> {
        let len = self.tabs.len();
        if len == 0 {
            return None;
        }
        let index = current.and_then(|id| self.position(id)).map_or_else(
            || if next { 0 } else { len - 1 },
            |i| (i + if next { 1 } else { len - 1 }) % len,
        );
        Some(self.tabs[index].id)
    }
    pub(super) fn close(&mut self, id: Id) {
        self.pin(id);
        self.tabs.retain(|t| t.id != id);
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        s: &Snapshot,
        theme: Theme,
    ) -> Rect {
        if self.tabs.is_empty() || area.height < 5 {
            return area;
        }
        let [bar, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
        let current = s.id().and_then(|id| self.position(id));
        let mut title = Line::from(Span::styled(
            format!(
                " [ ] 文档 {}/{}  ",
                current.map_or(0, |n| n + 1),
                self.tabs.len()
            ),
            theme.muted(),
        ));
        // Draw the active tab first so long titles cannot hide it.
        let start = current.unwrap_or(0);
        for (i, tab) in self
            .tabs
            .iter()
            .enumerate()
            .cycle()
            .skip(start)
            .take(self.tabs.len())
        {
            let name = directory::label(&s.inventory, tab.id);
            let short: String = name.chars().take(12).collect();
            title.push_span(Span::styled(
                if self.preview == Some(tab.id) {
                    format!(" ~{short} ")
                } else {
                    format!(" {short} ")
                },
                if Some(i) == current {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ));
            if title.width() >= usize::from(bar.width) {
                break;
            }
        }
        frame.render_widget(title, bar);
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::board;

    #[test]
    fn account_and_session_changes_discard_all_saved_tabs() {
        let desk = board().desk;
        for cause in 0..4 {
            let mut other = Place::from(&desk);
            match cause {
                0 => other.account = Id::new_v4(),
                1 => other.login = Some(Id::new_v4()),
                2 => other.epoch = Id::new_v4(),
                _ => other.root = Id::new_v4(),
            }
            let tabs = || Tabs {
                tabs: vec![Tab {
                    id: Id::new_v4(),
                    revision: Id::new_v4(),
                    viewport: Default::default(),
                }],
                preview: None,
            };
            let mut shelves = Shelves {
                current: Some(other),
                other: HashMap::from([(Place::from(&desk), tabs())]),
            };
            assert!(shelves.switch(&desk, tabs()).tabs.is_empty());
            assert!(shelves.other.is_empty());
        }
    }
}
