//! A period is a reading lens, never another copy of the work or the calendar.
use super::*;
use chrono::{DateTime, NaiveDate, Utc};
use directory::{label, markdown};
use mcbtodo_client::model::{
    WorkItemStatus,
    workspace::{Activity, RecentKind, WorkItem},
};

const PAGES: [Sheet; 3] = [Sheet::Note, Sheet::Plan, Sheet::Review];
const SCALES: [Scale; 4] = [Scale::Day, Scale::Week, Scale::Month, Scale::Year];

#[derive(PartialEq, Eq, Clone)]
struct Address {
    scope: Id,
    cursor: Cursor,
    period: Period,
}
struct Leaf {
    page: Sheet,
    revision: Option<Id>,
    text: Result<String, String>,
}
struct Reading {
    pages: Vec<Leaf>,
    activity: Result<Activity, String>,
    related: Vec<(Period, Sheet, Id)>,
    scheduled: Vec<Id>,
}
pub(super) struct Book {
    scale: Scale,
    anchor: Option<NaiveDate>,
    page: Sheet,
    address: Option<Address>,
    reading: Option<Reading>,
    expanded: bool,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            scale: Scale::Day,
            anchor: None,
            page: Sheet::Note,
            address: None,
            reading: None,
            expanded: false,
        }
    }
}
impl Book {
    pub(super) fn position(&self) -> (Scale, Option<NaiveDate>, Sheet) {
        (self.scale, self.anchor, self.page)
    }
    pub(super) fn restore(&mut self, pos: (Scale, Option<NaiveDate>, Sheet)) {
        (self.scale, self.anchor, self.page) = pos;
    }
    pub(super) fn page(&self) -> Sheet {
        self.page
    }
    fn period(&self, today: NaiveDate) -> Option<Period> {
        Period::new(self.scale, self.anchor.unwrap_or(today)).ok()
    }
    fn turn(&mut self, period: Period, page: Sheet) {
        self.anchor = Some(period.start);
        self.scale = period.scale;
        self.page = page;
        self.expanded = false;
    }
    fn leaf(&self, page: Sheet) -> Option<&Leaf> {
        self.reading.as_ref()?.pages.iter().find(|l| l.page == page)
    }
}

pub(super) fn work_title(markdown: &str) -> String {
    markdown
        .lines()
        .map(|s| {
            let line = s.trim().trim_start_matches('#').trim_start();
            for prefix in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
                if let Some(text) = line.strip_prefix(prefix) {
                    return text.trim();
                }
            }
            line
        })
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect()
}

impl Workbench {
    pub(in crate::desk) fn follow_today(&mut self) {
        self.room.journal.anchor = None;
    }

    fn journal_board(&mut self, period: Period, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.room.editing() {
            return;
        }
        if period.scale != Scale::Day || self.form.is_some() {
            // Don't guess a date for a longer period or retarget a saved form.
            self.navigate(Page::Board, w, cx);
        } else if period.start == self.shown.view.date {
            self.set_mode(Mode::Day, w, cx);
        } else {
            self.submit(
                format!("/day {}", period.start),
                Source::Switch(Page::Board),
                w,
                cx,
            );
        }
    }

    pub(super) fn load_journal(&mut self, cx: &mut Context<Self>) {
        if self.room.tab != Tab::Journal || self.room.editing() {
            return;
        }
        let Some(env) = &self.room.inventory else {
            return;
        };
        let Some(period) = self.room.journal.period(env.date) else {
            return;
        };
        let scope = self.shown.scope;
        let key = Address {
            scope,
            cursor: env.cursor.clone(),
            period,
        };
        let book = &mut self.room.journal;
        if book.address.as_ref() == Some(&key) {
            return;
        }
        book.address = Some(key.clone());
        book.reading = None;
        book.expanded = false;
        let desk = self.shown.clone();
        let scheduled = period
            .items(env, scope, desk.zone)
            .iter()
            .map(|i| i.id)
            .collect();
        let related = period.related(env, scope);
        let docs = PAGES.map(|page| (page, period.revision(env, scope, page)));
        cx.spawn(async move |this, cx| {
            let reading = cx
                .background_spawn(async move {
                    let pages = docs
                        .into_iter()
                        .map(|(page, rev)| {
                            let revision = rev.as_ref().ok().copied().flatten();
                            let text = rev
                                .and_then(|rev| match rev {
                                    None => Ok(String::new()),
                                    Some(rev) => desk.read_resource(period.id(scope, page), rev),
                                })
                                .map_err(|e| format!("{e:#}"));
                            Leaf {
                                page,
                                revision,
                                text,
                            }
                        })
                        .collect();
                    let activity = desk.activity(period).map_err(|e| format!("{e:#}"));
                    Reading {
                        pages,
                        activity,
                        scheduled,
                        related,
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let book = &mut app.room.journal;
                if book.address.as_ref() == Some(&key) {
                    book.reading = Some(reading);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn sheet_text(&self, period: Period, page: Sheet) -> Option<&str> {
        let env = self.room.inventory.as_ref()?;
        let book = &self.room.journal;
        let key = book.address.as_ref()?;
        if key.cursor != env.cursor || key.period != period || key.scope != self.shown.scope {
            return None;
        }
        book.leaf(page)?.text.as_deref().ok()
    }

    pub(super) fn source_text(&self, id: Id, revision: Id) -> Option<&str> {
        if let Some((item, rev, body)) = &self.room.opened
            && (*item, *rev) == (id, revision)
        {
            return Some(body);
        }
        let book = &self.room.journal;
        let period = book.address.as_ref()?.period;
        let page = book.page;
        if period.id(self.shown.scope, page) == id && book.leaf(page)?.revision == Some(revision) {
            self.sheet_text(period, page)
        } else {
            None
        }
    }

    pub(super) fn edit_sheet(&mut self, page: Sheet, w: &mut Window, cx: &mut Context<Self>) {
        if self.room.editing() || self.sending {
            return;
        }
        self.room.select(Tab::Journal);
        self.room.journal.page = page;
        self.load_journal(cx);
        if let Some(period) = self.room.journal.period(self.shown.view.date) {
            if self.room.journal.reading.is_none() {
                self.error = Some("正在读取原文，请稍后再试。".into());
            } else {
                self.edit_object(Operation::Write(period, page), w, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn journal_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(key, "b" | "d" | "4" | "5" | "6" | "7" | "[" | "]" | "t") {
            self.remember();
        }
        let book = &mut self.room.journal;
        match key {
            "b" => self.room.select(Tab::Journal),
            "d" => self.room.select(Tab::Directory),
            _ if self.room.tab != Tab::Journal => return false,
            "i" => self.edit_sheet(Sheet::Note, w, cx),
            "p" => self.edit_sheet(Sheet::Plan, w, cx),
            "r" => self.edit_sheet(Sheet::Review, w, cx),
            "w" => {
                if let Some(key) = &book.address
                    && let Some(rev) = book.leaf(book.page).and_then(|l| l.revision)
                {
                    let id = key.period.id(key.scope, book.page);
                    self.edit_object(Operation::Extract(id, rev), w, cx);
                }
            }
            "4" | "5" | "6" | "7" => book.scale = SCALES[(key.as_bytes()[0] - b'4') as usize],
            "t" => self.submit("/day today".into(), Source::Button, w, cx),
            "[" | "]" => {
                if let Some(period) = book
                    .period(self.shown.view.date)
                    .and_then(|p| p.step(if key == "[" { -1 } else { 1 }))
                {
                    book.turn(period, book.page);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn journal_action(
        &self,
        key: &'static str,
        button: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button.on_click(cx.listener(move |app, _, w, cx| app.scope_key(key, w, cx)))
    }

    fn work_line(
        &self,
        item: &WorkItem,
        detail: String,
        id: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let work = item.id;
        control(id)
            .w_full()
            .justify_start()
            .child(div().flex_1().truncate().child(item.title.clone()))
            .child(caption(detail))
            .child(icon(Icon::Right, colors().muted))
            .on_click(cx.listener(move |a, _, w, cx| a.open_item(work, false, w, cx)))
    }

    pub(super) fn related_work(
        &self,
        env: &Environment,
        resource: Id,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group = column().flex_none();
        for link in env
            .relations
            .iter()
            .filter(|l| l.kind == RelationKind::Describes && l.target == resource)
        {
            if let Some(item) = env.items.iter().find(|i| i.id == link.source) {
                let state = if item.status == WorkItemStatus::Completed {
                    "已完成"
                } else if item.block.is_none() && item.due.is_none() {
                    "待安排"
                } else {
                    "已安排"
                };
                group = group.child(self.work_line(
                    item,
                    format!("关联工作 · {state}"),
                    format!("linked-{}", link.id),
                    cx,
                ));
            }
        }
        group
    }

    pub(super) fn journal_view(
        &self,
        env: &Environment,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let book = &self.room.journal;
        let Some(period) = book.period(env.date) else {
            return caption("日期超出范围。");
        };
        let scope = self.shown.scope;
        let mut top = row()
            .flex_none()
            .flex_wrap()
            .child(title(scope_caption(&self.shown, scope)).flex_1());
        for (scale, key) in SCALES.into_iter().zip(["4", "5", "6", "7"]) {
            top = top.child(self.journal_action(
                key,
                tab(key, scale.label(), scale == period.scale),
                cx,
            ));
        }
        let mut date = row()
            .flex_wrap()
            .flex_none()
            .child(self.journal_action(
                "[",
                control("previous-period").child(icon(Icon::Left, colors().muted)),
                cx,
            ))
            .child(title(period.title()).text_size(px(16.)))
            .child(self.journal_action(
                "]",
                control("next-period").child(icon(Icon::Right, colors().muted)),
                cx,
            ));
        let current = period.contains(Utc::now().with_timezone(&self.shown.zone).date_naive());
        if !current || self.shown.pinned_date().is_some() || book.anchor.is_some() {
            date = date.child(self.journal_action(
                "t",
                control("current-period").child("回到今天"),
                cx,
            ));
        }
        let mut pane = column()
            .flex_1()
            .gap_2()
            .px(px(if stacked { 12. } else { 26. }))
            .py_3()
            .child(top)
            .child(date);
        let Some(reading) = &book.reading else {
            return pane.child(caption("正在读取手账…"));
        };
        let page = book.page;
        let mut pages = row().flex_wrap().flex_none();
        for sheet in PAGES {
            pages = pages.child(tab(sheet.label(), sheet.label(), page == sheet).on_click(
                cx.listener(move |a, _, _, cx| {
                    a.remember();
                    a.room.journal.page = sheet;
                    cx.notify();
                }),
            ));
        }
        let Some(leaf) = book.leaf(page) else {
            return pane;
        };
        let resource = period.id(scope, page);
        let can_edit = env.editable && leaf.text.is_ok();
        if can_edit {
            let edit = match (leaf.revision, page) {
                (Some(_), _) => "编辑",
                (_, Sheet::Note) => "写下想法",
                (_, Sheet::Plan) => "写计划",
                (_, Sheet::Review) => "写复盘",
            };
            pages = pages.child(div().flex_1()).child(
                outline("write-sheet")
                    .child(icon(Icon::Edit, colors().blue))
                    .child(edit)
                    .on_click(cx.listener(move |a, _, w, cx| a.edit_sheet(page, w, cx))),
            );
            if leaf.revision.is_some() {
                pages = pages.child(self.journal_action(
                    "w",
                    control("extract-work").child("转为工作…"),
                    cx,
                ));
            }
        }
        pane = pane.child(pages);
        let mut body = column()
            .flex_1()
            .id(format!("sheet-{resource}"))
            .overflow_y_scroll()
            .gap_2();
        let empty = match page {
            Sheet::Note => "想记住什么？可以先写几句 Markdown，以后再决定要不要做。",
            Sheet::Plan => "写下打算，不会自动改动日程。选「转为工作」后再安排时间。",
            Sheet::Review => "做成了什么？哪里和计划不同？下次想怎样做？",
        };
        body = body
            .child(match &leaf.text {
                Ok(text) if !text.is_empty() => markdown(text, true),
                Ok(_) if can_edit => caption(empty).py_3(),
                Ok(_) => caption("暂无可读内容。").py_3(),
                Err(e) => caption(e).text_color(rgb(colors().amber)),
            })
            .child(self.related_work(env, resource, cx));
        if page != Sheet::Plan
            && let Some(plan) = book.leaf(Sheet::Plan)
            && let Ok(text) = &plan.text
            && !text.is_empty()
        {
            body = body
                .child(
                    row()
                        .flex_none()
                        .child(title("手写计划").text_size(px(16.)))
                        .child(control("see-plan").child("查看").on_click(cx.listener(
                            |a, _, _, cx| {
                                a.remember();
                                a.room.journal.page = Sheet::Plan;
                                cx.notify();
                            },
                        ))),
                )
                .child(markdown(text, true));
        }
        let mut header = row()
            .flex_none()
            .flex_wrap()
            .child(title("本期安排").text_size(px(16.)))
            .child(caption(format!("{} 项", reading.scheduled.len())));
        if self.shown.can_write_work() {
            header = header.child(
                self.journal_action(
                    "a",
                    control("journal-add-work")
                        .child(icon(Icon::Plus, colors().blue))
                        .child("工作"),
                    cx,
                ),
            );
        }
        header = header.child(
            control("journal-board")
                .child("打开工作台")
                .on_click(cx.listener(move |a, _, w, cx| a.journal_board(period, w, cx))),
        );
        body = body.child(header);
        let limit = if book.expanded { usize::MAX } else { 5 };
        for id in reading.scheduled.iter().take(limit) {
            if let Some(item) = env.items.iter().find(|i| i.id == *id) {
                let time = item
                    .block
                    .filter(|b| {
                        period.contains(b.start.with_timezone(&self.shown.zone).date_naive())
                            || !item.due.is_some_and(|d| period.contains(d))
                    })
                    .map(|b| {
                        b.start
                            .with_timezone(&self.shown.zone)
                            .format("%m/%d %H:%M")
                            .to_string()
                    })
                    .or_else(|| item.due.map(|d| format!("{} 截止", d.format("%m/%d"))))
                    .unwrap_or_default();
                let state = if item.status == WorkItemStatus::Completed {
                    "已完成 · "
                } else {
                    ""
                };
                body = body.child(self.work_line(
                    item,
                    format!("{state}{time}"),
                    format!("schedule-{id}"),
                    cx,
                ));
            }
        }
        if reading.scheduled.is_empty() {
            body = body.child(caption("这段时间没有已排期或到期的工作。"));
        }
        body = body.child(self.journal_activity(env, &reading.activity, limit, cx));
        if !reading.related.is_empty() {
            body = body.child(title("回看手账").text_size(px(16.)).flex_none());
            for &(when, sheet, rev) in reading.related.iter().take(limit) {
                let id = when.id(scope, sheet);
                body = body.child(
                    control(format!("related-{rev}"))
                        .justify_start()
                        .child(caption(format!("{} · {}", when.title(), sheet.label())))
                        .child(div().truncate().child(label(env, id)))
                        .on_click(cx.listener(move |a, _, _, cx| {
                            a.remember();
                            a.room.journal.turn(when, sheet);
                            cx.notify();
                        })),
                );
            }
        }
        if let Ok(activity) = &reading.activity
            && current
        {
            let mut edits = activity
                .recent
                .iter()
                .filter(|e| {
                    !PAGES.iter().any(|page| period.id(scope, *page) == e.id)
                        && !reading.scheduled.contains(&e.id)
                        && !reading
                            .related
                            .iter()
                            .any(|(p, k, _)| p.id(scope, *k) == e.id)
                })
                .peekable();
            if edits.peek().is_some() {
                body = body.child(title("范围内最近修改").text_size(px(16.)).flex_none());
                for edit in edits {
                    let id = edit.id;
                    let kind = match edit.kind {
                        RecentKind::WorkCreated => "新工作",
                        RecentKind::WorkUpdated => "工作更新",
                        RecentKind::Markdown => "Markdown",
                        RecentKind::Resource => "资源",
                        RecentKind::Scope => "子范围",
                    };
                    body = body.child(
                        control(format!("recent-{id}"))
                            .justify_start()
                            .child(div().flex_1().truncate().child(label(env, id)))
                            .child(caption(kind))
                            .child(icon(Icon::Right, colors().muted))
                            .on_click(cx.listener(move |a, _, w, cx| a.read_object(id, w, cx))),
                    );
                }
            }
        }
        let mut resources = env
            .resources
            .iter()
            .filter(|doc| {
                doc.home == scope
                    && !reading
                        .activity
                        .as_ref()
                        .is_ok_and(|a| current && a.recent.iter().any(|e| e.id == doc.id))
                    && !PAGES.iter().any(|p| period.id(scope, *p) == doc.id)
                    && !reading
                        .related
                        .iter()
                        .any(|(_, _, rev)| *rev == doc.revision)
            })
            .peekable();
        if resources.peek().is_some() {
            body = body.child(title("文档与资源").text_size(px(16.)).flex_none());
        }
        for doc in resources.by_ref().take(limit) {
            let id = doc.id;
            body = body.child(
                control(format!("journal-doc-{id}"))
                    .justify_start()
                    .child(div().flex_1().truncate().child(label(env, id)))
                    .child(icon(Icon::Right, colors().muted))
                    .on_click(cx.listener(move |a, _, w, cx| a.read_object(id, w, cx))),
            );
        }
        let more = reading.scheduled.len() > 5
            || reading.related.len() > 5
            || reading.activity.as_ref().is_ok_and(|a| a.events.len() > 5)
            || resources.next().is_some();
        let mut actions = row().flex_none().flex_wrap().child(self.journal_action(
            "d",
            control("all-docs").child("目录与资源"),
            cx,
        ));
        if book.expanded || more {
            actions = actions.child(
                control("more-pages")
                    .child(if book.expanded {
                        "收起"
                    } else {
                        "展开更多"
                    })
                    .on_click(cx.listener(|a, _, _, cx| {
                        a.room.journal.expanded = !a.room.journal.expanded;
                        cx.notify();
                    })),
            );
        }
        pane.child(body.child(actions))
    }

    fn journal_activity(
        &self,
        env: &Environment,
        activity: &Result<Activity, String>,
        limit: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group = column().flex_none().gap_1();
        let header = row()
            .flex_none()
            .flex_wrap()
            .child(title("本期动态").text_size(px(16.)));
        let activity = match activity {
            Ok(a) => a,
            Err(e) => {
                return group
                    .child(header)
                    .child(caption(e).text_color(rgb(colors().amber)));
            }
        };
        group = group.child(header.child(caption(format!(
            "本范围完成 {} 次 · 重开 {} 次",
            activity.completed, activity.reopened
        ))));
        for (i, event) in activity.events.iter().take(limit).enumerate() {
            let Some(when) = DateTime::from_timestamp_micros(event.at_micros) else {
                continue;
            };
            let time = when
                .with_timezone(&self.shown.zone)
                .format("%m/%d %H:%M")
                .to_string();
            let verb = if event.status == WorkItemStatus::Completed {
                "完成"
            } else {
                "重开"
            };
            if let Some(item) = env.items.iter().find(|item| item.id == event.item) {
                group = group.child(self.work_line(
                    item,
                    format!("{time} · {verb}"),
                    format!("activity-{i}"),
                    cx,
                ));
            } else {
                group = group.child(caption(format!("{time} · {verb} · 当前不可见的工作")));
            }
        }
        if activity.omitted > 0 && self.room.journal.expanded {
            group = group.child(caption(format!(
                "仅列出最近 {} 条，另有 {} 条已计入。",
                activity.events.len(),
                activity.omitted
            )));
        }
        group
    }
}

fn tab(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    let button = control(id).child(label);
    if active {
        button
            .bg(rgb(colors().select))
            .text_color(rgb(colors().blue))
    } else {
        button
    }
}
