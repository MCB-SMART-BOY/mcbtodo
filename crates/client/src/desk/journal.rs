//! A journal page is a Markdown resource. Its address depends on the scope,
//! civil interval and purpose, never the displayed title, body or time zone.
use super::{
    Desk, Environment,
    environment::{ResourceEdit, new_id},
};
use anyhow::{Result, ensure};
use chrono::{Datelike, Duration, Months, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id, WorkItemStatus,
    time::{DateSpan, date_window},
    workspace::{
        Cursor, WorkItem,
        service::{Activity, Management},
    },
};
use std::collections::{HashMap, HashSet};

mod entry;
pub use entry::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Day,
    Week,
    Month,
    Year,
}

impl Scale {
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "日",
            Self::Week => "周",
            Self::Month => "月",
            Self::Year => "年",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Note,
    Plan,
    Review,
}

impl Page {
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "记录",
            Self::Plan => "计划",
            Self::Review => "复盘",
        }
    }
}

/// Inclusive civil dates. A week starts on Monday, including across years.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Period {
    pub scale: Scale,
    pub start: NaiveDate,
    pub through: NaiveDate,
}

impl Period {
    pub fn new(scale: Scale, date: NaiveDate) -> Result<Self> {
        ensure!((1..=9999).contains(&date.year()), "日期超出范围");
        let (start, through) = match scale {
            Scale::Day => (date, date),
            Scale::Week => {
                let monday = date - Duration::days(date.weekday().num_days_from_monday().into());
                let sunday = monday + Duration::days(6);
                (
                    monday,
                    sunday.min(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()),
                )
            }
            Scale::Month => {
                let first = date.with_day(1).unwrap();
                (first, (first + Months::new(1)).pred_opt().unwrap())
            }
            Scale::Year => (
                date.with_ordinal(1).unwrap(),
                NaiveDate::from_ymd_opt(date.year(), 12, 31).unwrap(),
            ),
        };
        Ok(Self {
            scale,
            start,
            through,
        })
    }

    pub fn contains(self, date: NaiveDate) -> bool {
        (self.start..=self.through).contains(&date)
    }

    pub fn step(self, count: i32) -> Option<Self> {
        let date = match self.scale {
            Scale::Day | Scale::Week => {
                let days = if self.scale == Scale::Week { 7 } else { 1 };
                self.start
                    .checked_add_signed(Duration::try_days(i64::from(count) * days)?)?
            }
            Scale::Month if count < 0 => self
                .start
                .checked_sub_months(Months::new(count.unsigned_abs()))?,
            Scale::Month => self.start.checked_add_months(Months::new(count as u32))?,
            Scale::Year => self
                .start
                .with_year(self.start.year().checked_add(count)?)?,
        };
        Self::new(self.scale, date).ok()
    }

    pub fn title(self) -> String {
        let start = self.start;
        match self.scale {
            Scale::Day => start.format("%Y 年 %-m 月 %-d 日").to_string(),
            Scale::Week => {
                let end = if start.year() == self.through.year() {
                    "%-m 月 %-d 日"
                } else {
                    "%Y 年 %-m 月 %-d 日"
                };
                format!(
                    "{} – {}",
                    start.format("%Y 年 %-m 月 %-d 日"),
                    self.through.format(end)
                )
            }
            Scale::Month => start.format("%Y 年 %-m 月").to_string(),
            Scale::Year => start.format("%Y 年").to_string(),
        }
    }

    /// Current work assigned to this period by deadline or a time block.
    /// Completion is current status, not evidence of when the item was done.
    /// Like a scoped board, include direct members, never descendants by default.
    pub fn items(self, env: &Environment, scope: Id, zone: Tz) -> Vec<&WorkItem> {
        let window = DateSpan::new(self.start, self.through)
            .ok()
            .and_then(|days| date_window(days, zone));
        let in_period = |item: &WorkItem| {
            let (start, end) = window?;
            item.blocks()
                .filter(|b| b.start < end && b.end > start)
                .map(|b| b.start)
                .min()
        };
        let members: HashSet<_> = env
            .members
            .iter()
            .filter(|m| m.scope == scope)
            .map(|m| m.item)
            .collect();
        let mut items: Vec<_> = env
            .items
            .iter()
            .filter(|item| {
                (item.home == scope || members.contains(&item.id))
                    && !item.inbox
                    && (item.status.is_active() || item.status == WorkItemStatus::Completed)
                    && (item.due.is_some_and(|date| self.contains(date))
                        || in_period(item).is_some())
            })
            .collect();
        items.sort_by_cached_key(|item| {
            let time = in_period(item);
            let block = time.map(|t| t.with_timezone(&zone).date_naive().max(self.start));
            let due = item.due.filter(|date| self.contains(*date));
            (block.into_iter().chain(due).min(), time, item.id)
        });
        items
    }

    pub fn id(self, scope: Id, page: Page) -> Id {
        let key = match page {
            Page::Note => "note",
            Page::Plan => "plan",
            Page::Review => "review",
        };
        let name = format!("mcbtodo/journal/{key}/{}/{}", self.start, self.through);
        Id::new_v5(&scope, name.as_bytes())
    }

    /// Smaller pages in reverse start-date order, with the observed revision
    /// for each. A week belongs to the month and year containing its Monday.
    /// Project once per environment cursor, scope and period, without reading
    /// resource bodies or creating pages for days the user skipped.
    pub fn related(self, env: &Environment, scope: Id) -> Vec<(Period, Page, Id)> {
        let scales: &[Scale] = match self.scale {
            Scale::Day => return vec![],
            Scale::Week => &[Scale::Day],
            Scale::Month => &[Scale::Week, Scale::Day],
            Scale::Year => &[Scale::Month, Scale::Week, Scale::Day],
        };
        let revisions: HashMap<_, _> = env
            .resources
            .iter()
            .filter(|doc| doc.home == scope && doc.media == "text/markdown")
            .map(|doc| (doc.id, doc.revision))
            .collect();
        if revisions.is_empty() || !env.scopes.iter().any(|s| s.id == scope) {
            return vec![];
        }
        let mut pages = Vec::new();
        for &scale in scales {
            let first = Self::new(scale, self.start).ok();
            for period in std::iter::successors(first, |p| p.step(1))
                .take_while(|p| p.start <= self.through)
                .filter(|p| p.start >= self.start)
            {
                for page in [Page::Note, Page::Plan, Page::Review] {
                    if let Some(&revision) = revisions.get(&period.id(scope, page)) {
                        pages.push((period, page, revision));
                    }
                }
            }
        }
        pages.sort_by_key(|(period, _, _)| std::cmp::Reverse(period.start));
        pages
    }

    /// Load the returned revision with Desk::read_resource. Never follow a
    /// moved resource into another scope or reinterpret a different media type.
    pub fn revision(self, env: &Environment, scope: Id, page: Page) -> Result<Option<Id>> {
        ensure!(
            env.scopes.iter().any(|s| s.id == scope),
            "工作范围不可见或已移除"
        );
        let id = self.id(scope, page);
        let Some(doc) = env.resources.iter().find(|r| r.id == id) else {
            return Ok(None);
        };
        ensure!(
            doc.home == scope && doc.media == "text/markdown",
            "手账文档已移至其他范围或更改格式"
        );
        Ok(Some(doc.revision))
    }

    /// Submit via Desk::edit_resource with this environment's original cursor.
    /// No implicit description, work item, front matter or generated checklist.
    pub fn put(
        self,
        env: &Environment,
        scope: Id,
        page: Page,
        text: String,
    ) -> Result<ResourceEdit> {
        ensure!(env.editable, "当前身份不能编辑手账");
        let existing = self.revision(env, scope, page)?;
        ensure!(
            existing.is_some() || !text.trim().is_empty(),
            "请先写下内容"
        );
        Ok(ResourceEdit::Revise {
            expected_revision: existing,
            id: self.id(scope, page),
            home: scope,
            media: "text/markdown".into(),
            text,
        })
    }
}

impl Desk {
    /// Transitions that actually occurred in this period. An active board
    /// and its activity must refer to the same point in workspace history.
    pub fn activity(&self, period: Period) -> Result<Activity> {
        let view = self
            .sdk_session()?
            .activity(self.zone, period.start, period.through)?;
        ensure!(
            view.scope == self.scope && view.cursor == self.view.cursor,
            "工作区已更新，请刷新后重试"
        );
        Ok(view)
    }

    /// Explicitly turn an idea into work. Keep the source intact and create
    /// its link in the same commit as the new work, without choosing a time.
    pub(super) fn work_from_note(
        &mut self,
        base: Cursor,
        resource: Id,
        revision: Id,
        title: String,
    ) -> Result<()> {
        let title = title.trim();
        ensure!(!title.is_empty(), "请填写工作标题");
        ensure!(
            !title.contains(['\r', '\n']),
            "请用一行写下要做的事。原文会保留。"
        );

        self.manage_edit(
            base,
            Management::FromResource {
                resource,
                revision,
                title: title.to_owned(),
                item: new_id(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::{Member, Resource, Scope, TimeBlock};

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn environment(root: Id, child: Id) -> Environment {
        Environment {
            cursor: Cursor {
                root,
                epoch: new_id(),
                seq: 0,
                digest: String::new(),
            },
            date: date("2024-03-10"),
            scopes: [root, child]
                .map(|id| Scope {
                    id,
                    home: (id != root).then_some(root),
                    rev: 1,
                    name: "手账".into(),
                    project: None,
                })
                .into(),
            items: vec![],
            resources: vec![],
            labels: Default::default(),
            members: vec![],
            relations: vec![],
            today: Default::default(),
            editable: true,
        }
    }

    #[test]
    fn entry_writes_require_the_revision_seen_by_the_editor() -> Result<()> {
        let root = new_id();
        let mut env = environment(root, new_id());
        let day = Period::new(Scale::Day, env.date)?;
        let draft = Entry::new(root, day, &env).unwrap();
        assert!(matches!(
            draft.put(&env, root, "create".into())?,
            ResourceEdit::Revise {
                expected_revision: None,
                ..
            }
        ));
        let revision = new_id();
        env.resources.push(Resource {
            id: draft.id,
            home: root,
            rev: 1,
            media: "text/markdown".into(),
            revision,
            hash: String::new(),
            len: 6,
        });
        assert!(draft.put(&env, root, "duplicate".into()).is_err());
        let editor = Entry::visible(&env, root)[0];
        assert!(matches!(
            editor.put(&env, root, "edit".into())?,
            ResourceEdit::Revise { expected_revision: Some(seen), .. } if seen == revision
        ));
        env.resources[0].revision = new_id();
        assert!(editor.put(&env, root, "stale".into()).is_err());
        Ok(())
    }

    #[test]
    fn civil_pages_cross_months_and_years_without_drifting() -> Result<()> {
        let week = Period::new(Scale::Week, date("2025-01-01"))?;
        assert_eq!(
            (week.start, week.through),
            (date("2024-12-30"), date("2025-01-05"))
        );
        assert_eq!(week.title(), "2024 年 12 月 30 日 – 2025 年 1 月 5 日");
        let month = Period::new(Scale::Month, date("2024-01-31"))?
            .step(1)
            .unwrap();
        assert_eq!(
            (month.start, month.through),
            (date("2024-02-01"), date("2024-02-29"))
        );
        assert_eq!(month.step(1).unwrap().start, date("2024-03-01"));
        assert!(month.contains(month.through));
        assert!(!month.contains(date("2024-03-01")));
        for scale in [Scale::Day, Scale::Week, Scale::Month, Scale::Year] {
            let period = Period::new(scale, date("2024-02-29"))?;
            assert_eq!(period.step(-1).unwrap().step(1), Some(period));
            assert!(period.step(i32::MIN).is_none());
            assert!(period.step(i32::MAX).is_none());
            assert!(Period::new(scale, date("0001-01-01"))?.step(-1).is_none());
            assert!(Period::new(scale, date("9999-12-31"))?.step(1).is_none());
        }
        Ok(())
    }

    #[test]
    fn notes_are_plain_resources_separate_by_scope_period_and_purpose() -> Result<()> {
        let (root, child) = (new_id(), new_id());
        let mut env = environment(root, child);
        let period = Period::new(Scale::Month, env.date)?;
        let id = period.id(root, Page::Note);
        assert_eq!(
            id,
            Period::new(Scale::Month, period.through)?.id(root, Page::Note)
        );
        assert_ne!(id, period.id(child, Page::Note));
        assert_ne!(id, period.step(1).unwrap().id(root, Page::Note));
        assert_ne!(id, period.id(root, Page::Plan));
        assert_ne!(id, period.id(root, Page::Review));
        let body = "# 灵感\n\n- [ ] 只记在这里  \n";
        let write = |expected_revision| ResourceEdit::Revise {
            expected_revision,
            id,
            home: root,
            media: "text/markdown".into(),
            text: body.into(),
        };
        assert_eq!(
            period.put(&env, root, Page::Note, body.into())?,
            write(None)
        );
        let revision = new_id();
        env.resources.push(Resource {
            id,
            home: root,
            rev: 1,
            media: "text/markdown".into(),
            revision,
            hash: String::new(),
            len: body.len() as u64,
        });
        assert_eq!(period.revision(&env, root, Page::Note)?, Some(revision));
        assert_eq!(period.revision(&env, child, Page::Note)?, None);
        assert_eq!(
            period.put(&env, root, Page::Note, body.into())?,
            write(Some(revision))
        );
        env.editable = false;
        assert!(period.put(&env, root, Page::Note, body.into()).is_err());
        env.editable = true;
        env.resources[0].media = "text/plain".into();
        assert!(period.put(&env, root, Page::Note, body.into()).is_err());
        env.resources[0].media = "text/markdown".into();
        env.resources[0].home = child;
        assert!(period.revision(&env, root, Page::Note).is_err());
        assert!(period.put(&env, root, Page::Note, body.into()).is_err());
        Ok(())
    }

    #[test]
    fn extracting_work_requires_a_title_and_the_original_cursor_before_contacting_the_service()
    -> Result<()> {
        let env = environment(new_id(), new_id());
        let home = tempfile::tempdir()?;
        let mut desk = Desk::from_view(
            home.path().join("offline.sock"),
            home.path().to_owned(),
            chrono_tz::UTC,
            Some(env.date),
            mcbtodo_domain::workspace::service::View {
                cursor: env.cursor.clone(),
                timezone: "UTC".into(),
                date: env.date,
                rows: vec![],
            },
        );
        let mut stale = env.cursor.clone();
        stale.seq += 1;
        for (cursor, title, expected) in [
            (env.cursor.clone(), "  ", "标题"),
            (env.cursor.clone(), "计划\n细节", "一行"),
            (stale, "写计划", "已更新"),
        ] {
            let error = desk
                .work_from_note(cursor, new_id(), new_id(), title.into())
                .unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
        }
        Ok(())
    }

    #[test]
    fn related_pages_use_monday_ownership_and_only_readable_local_markdown() -> Result<()> {
        let (root, child) = (new_id(), new_id());
        let mut env = environment(root, child);
        let last = date("2024-12-31");
        let day = Period::new(Scale::Day, last)?;
        let week = Period::new(Scale::Week, last)?;
        let month = Period::new(Scale::Month, last)?;
        let year = Period::new(Scale::Year, last)?;
        let (note, plan, review) = (new_id(), new_id(), new_id());
        for (p, page, revision, home, media) in [
            (day, Page::Note, note, root, "text/markdown"),
            (week, Page::Plan, plan, root, "text/markdown"),
            (month, Page::Review, review, root, "text/markdown"),
            (year, Page::Plan, new_id(), root, "text/markdown"),
            (day, Page::Plan, new_id(), root, "text/plain"),
            (day, Page::Review, new_id(), child, "text/markdown"),
        ] {
            env.resources.push(Resource {
                id: p.id(root, page),
                home,
                rev: 1,
                media: media.into(),
                revision,
                hash: String::new(),
                len: 1,
            });
        }
        let pages = [
            (day, Page::Note, note),
            (week, Page::Plan, plan),
            (month, Page::Review, review),
        ];
        assert!(day.related(&env, root).is_empty());
        assert_eq!(week.related(&env, root), pages[..1]);
        assert_eq!(month.related(&env, root), pages[..2]);
        assert_eq!(year.related(&env, root), pages);
        assert!(year.related(&env, child).is_empty());
        assert!(month.step(1).unwrap().related(&env, root).is_empty());
        Ok(())
    }

    #[test]
    fn work_projects_by_membership_civil_deadline_and_half_open_local_time() -> Result<()> {
        let (root, child) = (new_id(), new_id());
        let mut env = environment(root, child);
        let period = Period::new(Scale::Day, env.date)?;
        // Spring-forward Sunday in New York runs from 05:00Z to 04:00Z.
        let zone = chrono_tz::America::New_York;
        let block = |start: &str, end: &str| {
            Some(TimeBlock {
                start: start.parse().unwrap(),
                end: end.parse().unwrap(),
            })
        };
        let due = WorkItem {
            extra_blocks: vec![],
            execution: Default::default(),
            id: new_id(),
            home: root,
            rev: 1,
            title: "截止".into(),
            status: WorkItemStatus::Todo,
            inbox: false,
            due: Some(env.date),
            block: None,
        };
        let collected = WorkItem {
            id: new_id(),
            home: child,
            status: WorkItemStatus::Completed,
            block: block("2024-03-10T04:50:00Z", "2024-03-10T05:10:00Z"),
            ..due.clone()
        };
        let local = WorkItem {
            id: new_id(),
            due: None,
            block: block("2024-03-11T03:50:00Z", "2024-03-11T04:10:00Z"),
            ..due.clone()
        };
        env.members.push(Member {
            scope: root,
            item: collected.id,
        });
        env.items = vec![
            collected.clone(),
            local.clone(),
            due.clone(),
            WorkItem {
                id: new_id(),
                due: None,
                ..due.clone()
            },
            WorkItem {
                id: new_id(),
                home: child,
                ..due.clone()
            },
            WorkItem {
                id: new_id(),
                inbox: true,
                ..due.clone()
            },
            WorkItem {
                id: new_id(),
                status: WorkItemStatus::Archived,
                ..due.clone()
            },
            WorkItem {
                id: new_id(),
                status: WorkItemStatus::Cancelled,
                ..due.clone()
            },
            WorkItem {
                id: new_id(),
                block: block("2024-03-10T04:30:00Z", "2024-03-10T05:00:00Z"),
                ..local.clone()
            },
            WorkItem {
                id: new_id(),
                block: block("2024-03-11T04:00:00Z", "2024-03-11T04:30:00Z"),
                ..local.clone()
            },
        ];
        assert_eq!(
            period.items(&env, root, zone),
            vec![&due, &collected, &local]
        );
        assert_eq!(period.items(&env, child, zone).len(), 2);
        let mut reviewed = collected.clone();
        reviewed.due = None;
        reviewed.block = block("2024-03-09T04:30:00Z", "2024-03-09T05:00:00Z");
        reviewed.extra_blocks = vec![collected.block.unwrap(), local.block.unwrap()];
        env.items = vec![reviewed.clone()];
        assert_eq!(period.items(&env, root, zone), [&reviewed]);
        Ok(())
    }
}
