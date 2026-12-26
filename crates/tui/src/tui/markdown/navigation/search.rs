//! Preserve the search snapshot while the menu is open. Opening an entry
//! must validate its identity and exact span against a single fresh view.
use super::*;
use anyhow::ensure;
use chrono::Timelike;
use chrono_tz::Tz;
use mcbtodo_domain::time::DateTimeSpan;

pub(super) struct Search {
    rows: Rc<[graph::Node]>,
    query: String,
    row: usize,
    zone: Tz,
    slots: Vec<DateTimeSpan>,
    slot: usize,
    notice: String,
}

impl Search {
    pub(super) fn new(rows: Rc<[graph::Node]>, zone: Tz) -> Self {
        Self {
            rows,
            query: String::new(),
            row: 0,
            zone,
            slots: vec![],
            slot: 0,
            notice: String::new(),
        }
    }

    fn matches(&self) -> impl Iterator<Item = &graph::Node> {
        let q = self.query.trim().to_lowercase();
        self.rows.iter().filter(move |row| {
            if let Some(id) = q.strip_prefix('#') {
                return row.id.to_string().starts_with(id);
            }
            row.title.to_lowercase().contains(&q) || row.id.to_string().contains(&q)
        })
    }

    fn selection(&self) -> Option<(Id, Option<DateTimeSpan>)> {
        let id = self.matches().nth(self.row)?.id;
        Some((id, self.slots.get(self.slot).copied()))
    }

    pub(super) fn paste(&mut self, text: &str) {
        if self.slots.is_empty()
            && self.query.len() + text.len() <= 2048
            && !text.chars().any(char::is_control)
        {
            self.query.push_str(text);
            self.row = 0;
            self.notice.clear();
        }
    }

    pub(super) fn panel(&self) -> Panel<'_> {
        let (heading, query, lines, selected) = if self.slots.is_empty() {
            (
                "查找工作 · 标题或 #UUID".to_owned(),
                Some(self.query.as_str()),
                self.matches()
                    .map(|r| format!("{}  #{}", escaped(&r.title), r.id))
                    .collect(),
                self.row,
            )
        } else {
            let title = self
                .matches()
                .nth(self.row)
                .map_or(String::new(), |r| escaped(&r.title));
            (
                format!("选择时间块 · {title} · {}", self.zone),
                None,
                self.slots
                    .iter()
                    .map(|&when| daily::span_label(when, self.zone))
                    .collect(),
                self.slot,
            )
        };
        Panel {
            heading,
            tip: "↑↓ 选择 · Enter 定位 · Esc 返回",
            notice: self.notice.clone(),
            body: Body::List {
                query,
                lines,
                selected,
            },
        }
    }

    pub(super) fn key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            Esc if self.slots.is_empty() => return None,
            Esc => {
                self.slots.clear();
                self.notice.clear();
            }
            Enter if key.kind == KeyEventKind::Press => {
                if let Some((id, slot)) = self.selection() {
                    return Some(Action::Markdown(Step::Find(id, slot)));
                }
            }
            code if !self.slots.is_empty() => {
                workbench::move_cursor(&mut self.slot, self.slots.len(), code)
            }
            Backspace => {
                self.query.pop();
                self.row = 0;
                self.notice.clear();
            }
            Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => self.paste(&c.to_string()),
            code => {
                let n = self.matches().count();
                workbench::move_cursor(&mut self.row, n, code);
            }
        }
        Some(Action::Continue)
    }
}

enum Choice {
    Pick(Vec<DateTimeSpan>),
    Target(FocusIdentity),
}

fn choose(id: Id, selected: Option<DateTimeSpan>, mut slots: Vec<DateTimeSpan>) -> Result<Choice> {
    if let Some(span) = selected {
        ensure!(slots.contains(&span), "排期已变化，请重新选择");
    } else if slots.len() > 1 {
        slots.sort_by_key(|span| span.start());
        return Ok(Choice::Pick(slots));
    }
    let focus = match selected.or_else(|| slots.first().copied()) {
        None => FocusIdentity::Document(id),
        Some(span) => FocusIdentity::Calendar {
            id,
            kind: CalendarKind::TimeBlock,
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
        },
    };
    Ok(Choice::Target(focus))
}

impl State {
    pub(in crate::tui::markdown) fn find_markdown(
        &mut self,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        id: Id,
        selected: Option<DateTimeSpan>,
    ) {
        if self
            .markdown
            .navigation
            .search
            .as_ref()
            .and_then(Search::selection)
            != Some((id, selected))
        {
            return;
        }
        if let Err(error) = self.open_result(vault, paths, id, selected)
            && let Some(search) = self.markdown.navigation.search.as_mut()
        {
            search.slots.clear();
            search.notice = format!("定位失败 · {}", escaped(&error.to_string()));
        }
    }

    fn open_result(
        &mut self,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        id: Id,
        selected: Option<DateTimeSpan>,
    ) -> Result<()> {
        let details = daemon_client::dependency_details(paths, id)?;
        ensure!(details.item.id == id, "工作已移出，请重新查找");
        let focus = match choose(
            id,
            selected,
            details.blocks.iter().map(|b| b.when).collect(),
        )? {
            Choice::Pick(slots) => {
                let search = self
                    .markdown
                    .navigation
                    .search
                    .as_mut()
                    .context("查找已关闭")?;
                search.slots = slots;
                search.slot = 0;
                search.notice.clear();
                return Ok(());
            }
            Choice::Target(focus) => focus,
        };
        let zone = vault.timezone();
        let date = focus_date(focus, zone).unwrap_or(self.day);
        ensure!((1..=9999).contains(&date.year()), "时段日期超出显示范围");
        let window = self.calendar_window_at(View::Day, date);
        let mut cache = daemon_client::ViewCache::default();
        daemon_client::views(paths, window, zone, &mut cache)?;
        ensure!(
            cache.graph().iter().any(|row| row.id == id),
            "工作已移出，请重新查找"
        );
        let old = self.snapshot(vault);
        let mut target = Visit {
            at: Place::Page(View::Graph),
            focus: Some(focus),
            ..old
        };
        if let FocusIdentity::Calendar {
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
            ..
        } = focus
        {
            ensure!(
                cache
                    .calendar()
                    .iter()
                    .any(|row| calendar_focus(row) == focus),
                "排期已变化，请重新选择"
            );
            target.at = Place::Page(View::Day);
            target.hour = span.start().with_timezone(&zone).hour() as usize;
            target.date = date;
            target.follow = false;
        }
        let Workspace::Daemon { views, .. } = vault else {
            anyhow::bail!("需要连接 Markdown 工作区")
        };
        views.install_search(window, zone, cache);
        self.markdown.navigation.search = None;
        if old != target {
            self.remember_markdown(old);
        }
        self.markdown_locate(target, vault, paths);
        self.sync_calendar_demand(vault);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_uses_id_and_exact_span_and_can_return_to_the_original_query() -> Result<()> {
        let a = Id::new_v4();
        let b = Id::new_v4();
        let zone = chrono_tz::Asia::Shanghai;
        let rows = [a, b].map(|id| graph::Node {
            id,
            title: "同名".into(),
            blocked: false,
            status: Default::default(),
            prerequisites: vec![],
            dependents: vec![],
        });
        let early = DateTimeSpan::new(
            "2026-12-23T23:40:00+08:00".parse()?,
            "2026-12-24T00:25:00+08:00".parse()?,
            zone,
        )?;
        let late = DateTimeSpan::new(
            "2027-01-02T10:10:00+08:00".parse()?,
            "2027-01-02T11:10:00+08:00".parse()?,
            zone,
        )?;
        let mut search = Search::new(Rc::from(rows), zone);
        search.paste("同名");
        search.key(Down.into());
        assert_eq!(
            search.key(Enter.into()),
            Some(Action::Markdown(Step::Find(b, None)))
        );
        let Choice::Pick(slots) = choose(b, None, vec![late, early])? else {
            panic!()
        };
        assert_eq!(slots, [early, late]);
        search.slots = slots;
        search.paste("改动");
        search.key(Down.into());
        assert_eq!(
            search.key(Enter.into()),
            Some(Action::Markdown(Step::Find(b, Some(late))))
        );
        assert!(choose(b, Some(late), vec![early]).is_err());
        search.key(Esc.into());
        assert_eq!(search.query, "同名");
        assert_eq!(search.selection(), Some((b, None)));
        assert_eq!(search.key(Esc.into()), None);
        Ok(())
    }
}
