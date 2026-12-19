//! A dialog owns its draft and the revision seen when it opened. Background
//! reads can replace the inspector without silently rebasing the user's intent.
use super::*;
use gpui_kit::{Entity, component::input::InputState};
use mcbtodo_client::daemon_client::{Edit, EditReceipt, RemoteError};
use mcbtodo_client::model::ErrorCode;
use mcbtodo_client::model::{
    DoneReceipt, Unlocked, WorkSummary, WorkUnitStatus,
    time::{DateTimeSpan, Deadline, parse_date},
};

pub(super) struct Notice {
    pub text: String,
    pub unlocked: Vec<Unlocked>,
    pub warning: bool,
}

pub(super) struct Target {
    pub title: String,
    pub id: Id,
    pub due: Option<Deadline>,
    pub(super) revision: String,
}

pub(super) enum Form {
    Add(Option<(Id, String)>),
    Capture,
    File(Target),
    Due(Target),
    Rename(Target),
    Reopen(Target),
    Undo(Target),
    Dependency(Target, bool),
    Unschedule(Target, DateTimeSpan),
    Pick {
        target: Target,
        spans: Vec<DateTimeSpan>,
        remove: bool,
        selected: usize,
        scroll: UniformListScrollHandle,
    },
    Schedule(Target, Option<DateTimeSpan>),
    Done(Target),
}

pub(super) struct Editor {
    pub form: Form,
    pub fields: Vec<(&'static str, Entity<InputState>)>,
    pub preview: Option<EditReceipt>,
    pub prerequisite: Option<WorkSummary>,
    pub undo: Option<mcbtodo_client::model::UndoChange>,
    pub busy: bool,
    pub error: Option<String>,
    pub locked: bool,
}

enum Request {
    Resolve(String),
    CheckUndo(Id, String),
    Edit(Edit),
    Done(Id, String),
}

enum Receipt {
    Resolved(WorkSummary),
    UndoPreview(mcbtodo_client::model::UndoChange),
    Edited(EditReceipt),
    Done(DoneReceipt),
}

impl Editor {
    fn request(&self, cx: &App) -> anyhow::Result<Request> {
        let value = |i: usize| self.fields[i].1.read(cx).value().trim().to_owned();
        let edit = match &self.form {
            Form::Add(prerequisite) => {
                let title = value(0);
                anyhow::ensure!(!title.is_empty(), "请填写工作项标题");
                let after = if let Some((id, _)) = prerequisite {
                    vec![id.to_string()]
                } else {
                    let text = value(1);
                    text.split(['，', ','])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                };
                let to = value(self.fields.len() - 1);
                Edit::Add {
                    title,
                    after,
                    to: (!to.is_empty()).then_some(to),
                }
            }
            Form::Capture => {
                let title = value(0);
                anyhow::ensure!(!title.is_empty(), "先写下要收集的内容");
                Edit::Capture { title }
            }
            Form::File(t) => Edit::File {
                target: t.id.to_string(),
                revision: Some(t.revision.clone()),
            },
            Form::Due(t) => {
                let text = value(0);
                let date = if text.is_empty() {
                    anyhow::ensure!(t.due.is_some(), "请填写截止日期");
                    None
                } else {
                    Some(
                        parse_date(&text)
                            .map_err(|_| anyhow::anyhow!("请输入有效日期，格式为 YYYY-MM-DD"))?,
                    )
                };
                Edit::Due {
                    target: t.id.to_string(),
                    revision: Some(t.revision.clone()),
                    date,
                }
            }
            Form::Rename(t) => {
                let title = value(0);
                anyhow::ensure!(!title.is_empty(), "请填写工作项标题");
                Edit::Rename {
                    target: t.id.to_string(),
                    revision: Some(t.revision.clone()),
                    title,
                }
            }
            Form::Reopen(t) => Edit::Reopen {
                target: t.id.to_string(),
                revision: Some(t.revision.clone()),
            },
            Form::Undo(t) => {
                let Some(change) = &self.undo else {
                    return Ok(Request::CheckUndo(t.id, t.revision.clone()));
                };
                Edit::Undo {
                    target: t.id.to_string(),
                    revision: Some(t.revision.clone()),
                    proof: Some(change.proof.clone()),
                }
            }
            Form::Dependency(t, add) => {
                let Some(item) = &self.prerequisite else {
                    let selector = value(0);
                    anyhow::ensure!(!selector.is_empty(), "请填写前置工作项的标题或 UUID");
                    return Ok(Request::Resolve(selector));
                };
                Edit::Dependency {
                    target: t.id.to_string(),
                    revision: Some(t.revision.clone()),
                    prerequisite: item.id.to_string(),
                    add: *add,
                }
            }
            Form::Unschedule(t, remove) => Edit::Unschedule {
                target: t.id.to_string(),
                revision: Some(t.revision.clone()),
                remove: *remove,
            },
            Form::Schedule(t, replace) => {
                if let Some(preview) = &self.preview {
                    // Confirm the exact instants from the server preview, including
                    // the offset in a daylight-saving overlap.
                    let when = preview
                        .after
                        .ok_or_else(|| anyhow::anyhow!("预览未返回新时段，请重新预览"))?;
                    anyhow::ensure!(
                        t.id == preview.id && *replace == preview.before,
                        "预览与选择不一致，请刷新"
                    );
                    Edit::Schedule {
                        target: t.id.to_string(),
                        revision: Some(preview.revision.clone()),
                        start: when.start().to_rfc3339(),
                        end: when.end().to_rfc3339(),
                        replace: *replace,
                        preview: false,
                    }
                } else {
                    Edit::Schedule {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        start: value(0),
                        end: value(1),
                        replace: *replace,
                        preview: true,
                    }
                }
            }
            Form::Done(t) => return Ok(Request::Done(t.id, t.revision.clone())),
            Form::Pick { .. } => anyhow::bail!("请先选择原时间块"),
        };
        Ok(Request::Edit(edit))
    }
}

impl WorkspaceApp {
    pub(super) fn read_inbox(&mut self, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        self.inbox_error = None;
        self.inbox_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::inbox(&paths) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.inbox_task = None;
                match result {
                    Ok(rows) => {
                        app.inbox = rows
                            .into_iter()
                            .filter(|r| r.project_id.is_none())
                            .collect();
                        if let Location::Inbox(id) = app.location {
                            app.location = Location::Inbox(
                                id.filter(|&id| app.inbox.iter().any(|r| r.id == id))
                                    .or_else(|| app.inbox.first().map(|r| r.id)),
                            );
                            app.reveal();
                        }
                    }
                    Err(err) => app.inbox_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn jump(&mut self, day: NaiveDate, next: Location, cx: &mut Context<Self>) {
        if (self.day, self.location) != (day, next) {
            self.history.push((self.day, self.location));
            self.restore(day, next, cx);
        }
    }

    pub(super) fn restore(&mut self, day: NaiveDate, next: Location, cx: &mut Context<Self>) {
        let old = self.grid_start();
        if self.day != day {
            self.review.clear();
            self.review_task = None;
            self.live_day = None;
        }
        self.day = day;
        if old != self.grid_start() && !matches!(next, Location::Inbox(_)) {
            self.location = next;
            self.details = None;
            self.detail_task = None;
            self.reload(cx);
        } else {
            self.locate(next, cx);
        }
    }

    pub(super) fn note(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            text: text.into(),
            warning: true,
            unlocked: vec![],
        });
        cx.notify();
    }

    pub(super) fn target(&self) -> Option<Target> {
        if let Some(item) = self.board_summary() {
            return Some(Target {
                title: item.title.clone(),
                id: item.id,
                due: item.deadline,
                revision: self.board.data.as_ref()?.revisions.get(&item.id)?.clone(),
            });
        }
        let d = self.details.as_ref()?;
        Some(Target {
            title: d.item.title.clone(),
            id: d.item.id,
            due: d.item.deadline,
            revision: d.revision.clone(),
        })
    }

    pub(super) fn open_unlocked(&mut self, id: Id, cx: &mut Context<Self>) {
        self.jump(self.day, Location::Work(Some(id)), cx);
        self.notice = None;
        cx.notify();
    }

    pub(super) fn file_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.location, Location::Inbox(_))
            && let Some(i) = self.index()
        {
            let row = &self.inbox[i];
            self.open_form(
                Form::File(Target {
                    title: row.title.clone(),
                    id: row.id,
                    due: None,
                    revision: row.revision.clone(),
                }),
                window,
                cx,
            );
        }
    }

    pub(super) fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.board_summary() {
            if item.blocked {
                self.note("还有前置未完成，按 Enter 查看关系图", cx);
            } else if let Some(t) = self.target() {
                self.open_form(Form::Done(t), window, cx)
            }
            return;
        }
        if let Some(d) = &self.details {
            if d.item.blocked && d.blockers() > 0 {
                self.note(
                    format!(
                        "还有 {} 项前置未完成，按 gd 查看「{}」",
                        d.blockers(),
                        d.prerequisites[0].title
                    ),
                    cx,
                );
            } else if matches!(
                d.item.status,
                WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
            ) {
                self.note("此工作项已完成或取消", cx);
            } else if let Some(t) = self.target() {
                self.open_form(Form::Done(t), window, cx);
            }
        }
    }

    pub(super) fn selected_span(&self) -> Option<DateTimeSpan> {
        if let Location::Day(Some(slot)) | Location::Board(_, Some(slot)) = self.location
            && let Some(when) = slot.when()
        {
            return Some(when);
        }
        let blocks = &self.details.as_ref()?.blocks;
        (blocks.len() == 1).then(|| blocks[0].when)
    }

    pub(super) fn review_row(&self) -> Option<&mcbtodo_client::model::ReviewItem> {
        if let Location::Board(0, _) = self.location {
            return self.board.data.as_ref()?.pending.get(self.index()?);
        }
        if !matches!(self.location, Location::Review(_)) {
            return None;
        }
        self.review.get(self.index()?)
    }

    pub(super) fn edit_span(
        &mut self,
        when: Option<DateTimeSpan>,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_summary().is_some() {
            if let Some(span) = when.or_else(|| self.review_row().and_then(|r| r.previous))
                && let Some(t) = self.target()
            {
                self.open_block(t, span, remove, window, cx)
            } else {
                self.note("请在时间轴选择原时段，或按 S 新增时段。", cx);
            }
            return;
        }
        let Some(d) = self.details.as_ref() else {
            return;
        };
        if matches!(
            d.item.status,
            WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
        ) {
            self.note("已完成或取消的工作项不能修改时间块", cx);
            return;
        }
        let Some(when) = when else {
            if d.blocks.is_empty() {
                self.note("还没有时间块，按 S 安排", cx);
            } else if let Some(target) = self.target() {
                let mut spans = d.blocks.iter().map(|b| b.when).collect::<Vec<_>>();
                spans.sort_by_key(|s| s.start());
                self.open_form(
                    Form::Pick {
                        target,
                        spans,
                        remove,
                        selected: 0,
                        scroll: UniformListScrollHandle::new(),
                    },
                    window,
                    cx,
                );
            }
            return;
        };
        if !d.blocks.iter().any(|b| b.when == when) {
            self.note("原时段已变动，按 R 刷新后重新选择", cx);
        } else if let Some(t) = self.target() {
            self.open_block(t, when, remove, window, cx);
        }
    }

    fn open_block(
        &mut self,
        t: Target,
        when: DateTimeSpan,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if remove {
            self.open_form(Form::Unschedule(t, when), window, cx);
        } else {
            self.open_form(Form::Schedule(t, Some(when)), window, cx);
        }
    }

    pub(super) fn navigate_blocks(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(Editor {
            form:
                Form::Pick {
                    selected,
                    spans,
                    scroll,
                    ..
                },
            ..
        }) = &mut self.editor
        {
            *selected = selected.saturating_add_signed(step).min(spans.len() - 1);
            scroll.scroll_to_item(*selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub(super) fn choose_block(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Editor {
            form: Form::Pick { .. },
            ..
        }) = &self.editor
            && let Some(Editor {
                form:
                    Form::Pick {
                        target,
                        spans,
                        remove,
                        selected,
                        ..
                    },
                ..
            }) = self.editor.take()
        {
            let span = spans[index.unwrap_or(selected)];
            self.open_block(target, span, remove, window, cx);
        }
    }

    pub(super) fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        if matches!(form, Form::Schedule(..) | Form::Dependency(..))
            && self.details.as_ref().is_some_and(|d| {
                matches!(
                    d.item.status,
                    WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
                )
            })
        {
            self.note("请先按 O 重新打开工作项，再编辑时段或前置", cx);
            return;
        }
        let mut fields = Vec::new();
        let mut field = |label, hint: &'static str, initial: String| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(initial)
            });
            fields.push((label, input));
        };
        match &form {
            Form::Add(prev) => {
                field("标题", "接下来要做什么？", String::new());
                if prev.is_none() {
                    field(
                        "前置工作项  ·  可选",
                        "标题或 UUID，多项用逗号分隔",
                        String::new(),
                    );
                }
                field(
                    "所属任务  ·  可选",
                    "留空使用默认任务，首次创建「个人 / 日常」",
                    String::new(),
                );
            }
            Form::Capture => field("内容", "记下想法，稍后再整理", String::new()),
            Form::Rename(t) => field("新标题", "工作项标题", t.title.clone()),
            Form::Dependency(_, add) => {
                let mut initial = String::new();
                if !*add && let Some(d) = &self.details {
                    let picked = match self.location {
                        Location::Graph { edge: Some(id), .. } => {
                            d.prerequisites.iter().find(|item| item.id == id)
                        }
                        _ if d.prerequisites.len() == 1 => d.prerequisites.first(),
                        _ => None,
                    };
                    if let Some(item) = picked {
                        initial = item.id.to_string();
                    }
                }
                field("前置工作项", "输入唯一标题或 UUID", initial);
            }
            Form::Due(t) => field(
                "截止日期",
                "YYYY-MM-DD",
                t.due
                    .and_then(|d| d.local_date(self.workspace_zone))
                    .unwrap_or(self.day)
                    .to_string(),
            ),
            Form::Schedule(_, old) => {
                let (start, end) = old.map_or_else(
                    || (format!("{} 09:00", self.day), "10:00".into()),
                    |span| {
                        if self.review_row().and_then(|r| r.previous) == Some(span) {
                            return carry_inputs(span, self.day, self.workspace_zone);
                        }
                        span_inputs(span, self.workspace_zone)
                    },
                );
                field("开始", "YYYY-MM-DD HH:MM", start);
                field("结束  ·  跨天请填写日期", "HH:MM", end);
            }
            _ => {}
        }
        if let Some((_, input)) = fields.first() {
            input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
        } else {
            window.focus(&self.focus_handle, cx);
        }
        if self.notice.as_ref().is_some_and(|n| n.unlocked.is_empty()) {
            self.notice = None;
        }
        let preview_undo = matches!(form, Form::Undo(_));
        self.editor = Some(Editor {
            form,
            undo: None,
            fields,
            preview: None,
            prerequisite: None,
            busy: false,
            error: None,
            locked: false,
        });
        if preview_undo {
            self.confirm(window, cx);
        }
        cx.notify();
    }

    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(|e| e.busy) {
            return;
        }
        self.editor = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn revise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut()
            && !editor.busy
            && !editor.locked
            && (editor.preview.take().is_some() || editor.prerequisite.take().is_some())
        {
            editor.error = None;
            editor.fields[0].1.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        }
    }

    pub(super) fn clear_date(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor
            && !editor.busy
            && !editor.locked
            && matches!(editor.form, Form::Due(Target { due: Some(_), .. }))
        {
            editor.fields[0].1.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn shift(&mut self, minutes: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.busy
            || editor.locked
            || editor.preview.is_some()
            || !matches!(editor.form, Form::Schedule(..))
        {
            return;
        }
        let field = |i: usize| editor.fields[i].1.read(cx).value();
        match shifted(&field(0), &field(1), self.workspace_zone, minutes) {
            Ok((start, end)) => {
                editor.error = None;
                for ((_, input), value) in editor.fields.iter().zip([start, end]) {
                    input.update(cx, |s, cx| s.set_value(value, window, cx));
                }
            }
            Err(error) => editor.error = Some(format!("请先检查起止时间 · {error}")),
        }
        cx.notify();
    }

    pub(super) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if editor.busy || editor.locked {
            return;
        }
        if matches!(editor.form, Form::Pick { .. }) {
            return self.choose_block(None, window, cx);
        }
        let request = match editor.request(cx) {
            Ok(r) => r,
            Err(err) => {
                editor.error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        let checking_undo = matches!(request, Request::CheckUndo(..));
        let preview = checking_undo
            || matches!(
                request,
                Request::Resolve(_) | Request::Edit(Edit::Schedule { preview: true, .. })
            );
        editor.error = None;
        editor.busy = true;
        window.focus(&self.focus_handle, cx);
        cx.notify();
        let paths = self.paths.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    match request {
                        Request::CheckUndo(id, revision) => {
                            daemon_client::preview_undo(&paths, id, revision)
                                .map(Receipt::UndoPreview)
                        }
                        Request::Resolve(target) => {
                            daemon_client::resolve_work(&paths, &target).map(Receipt::Resolved)
                        }
                        Request::Edit(edit) => {
                            daemon_client::edit(&paths, edit).map(Receipt::Edited)
                        }
                        Request::Done(id, revision) => {
                            daemon_client::complete(&paths, id, revision).map(Receipt::Done)
                        }
                    }
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let Some(editor) = &mut app.editor else {
                    return;
                };
                editor.busy = false;
                match result {
                    Ok(Receipt::UndoPreview(change)) => editor.undo = Some(change),
                    Ok(Receipt::Resolved(item)) => {
                        editor.prerequisite = Some(item);
                    }
                    Ok(Receipt::Edited(receipt)) if receipt.preview => {
                        editor.preview = Some(receipt)
                    }
                    Ok(result) => {
                        let editor = app.editor.take().unwrap();
                        app.saved(editor.form, result, cx);
                    }
                    Err(err) => {
                        if matches!(editor.form, Form::Undo(_)) {
                            editor.locked = true;
                        }
                        let remote = err.downcast_ref::<RemoteError>();
                        editor.error = Some(
                            if !preview && remote.is_none_or(RemoteError::outcome_unknown) {
                                editor.locked = true;
                                format!("提交结果未知，关闭后请先刷新核对，避免重复提交。{err}")
                            } else if remote.is_some_and(|err| err.code == ErrorCode::StaleRevision)
                            {
                                editor.locked = true;
                                if matches!(editor.form, Form::Undo(_)) {
                                    "工作内容或撤回记录已变更。此次未撤回，请刷新后重新核对。"
                                        .into()
                                } else {
                                    "编辑期间内容发生变化，未覆盖新版本。请关闭后刷新并重新选择。"
                                        .into()
                                }
                            } else {
                                if let Some((_, input)) = editor.fields.first().filter(|_| {
                                    editor.preview.is_none() && editor.prerequisite.is_none()
                                }) {
                                    input.update(cx, |s, cx| s.focus(window, cx));
                                }
                                format!("{err:#}")
                            },
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn saved(&mut self, form: Form, receipt: Receipt, cx: &mut Context<Self>) {
        // Use the receipt's UUID or occurrence only after reloading, even when
        // the item has just been created and isn't present in the old cache.
        let previous = (self.day, self.location);
        let mut unlocked = vec![];
        let mut conflicts = 0;
        let (mut text, updated) = match receipt {
            Receipt::Resolved(_) | Receipt::UndoPreview(_) => unreachable!(),
            Receipt::Done(done) => {
                if matches!(self.location, Location::Review(_)) {
                    self.location = Location::Work(Some(done.id));
                }
                unlocked = done.unlocked;
                let action = if done.completed {
                    "已完成"
                } else {
                    "此前已完成"
                };
                (
                    format!(
                        "{action}「{}」 · 本次解锁 {} 项",
                        done.title,
                        unlocked.len()
                    ),
                    done.projection_updated,
                )
            }
            Receipt::Edited(r) => {
                let action = match form {
                    Form::Add(_) | Form::File(_) => {
                        self.location = Location::Work(Some(r.id));
                        "已创建工作项".to_string()
                    }
                    Form::Capture => {
                        self.location = Location::Inbox(Some(r.id));
                        "已收入收件箱".into()
                    }
                    Form::Due(..) => {
                        if matches!(self.location,Location::Day(Some(slot)) if slot.when().is_none())
                            || matches!(self.location, Location::Review(_))
                        {
                            self.location = Location::Work(Some(r.id));
                        }
                        r.date
                            .map_or_else(|| "已清除截止日期".into(), |d| format!("截止日期  {d}"))
                    }
                    Form::Schedule(..) => {
                        conflicts = r.conflicts.len();
                        if let Some(when) = r.after {
                            let slot = Some(Slot::block(r.id, when));
                            if matches!(self.location, Location::Board(..)) {
                                self.day = when
                                    .start()
                                    .with_timezone(&self.workspace_zone)
                                    .date_naive();
                                self.location = Location::Board(2, slot);
                            } else {
                                self.day = when.start().with_timezone(&self.timezone).date_naive();
                                self.location = Location::Day(slot);
                            }
                        }
                        if r.before.is_some() {
                            "已移动时间块".into()
                        } else {
                            "已安排时间块".into()
                        }
                    }
                    Form::Rename(_) => "已更新标题".into(),
                    Form::Dependency(_, add) => {
                        if add {
                            "已添加前置".into()
                        } else {
                            "已移除前置".into()
                        }
                    }
                    Form::Reopen(_) => "已重新打开".into(),
                    Form::Unschedule(..) | Form::Undo(_) => {
                        // A disappearing row must never redirect the next edit
                        // to another work item, e.g. immediately pressing Undo.
                        if matches!(
                            self.location,
                            Location::Day(_) | Location::Review(_) | Location::Board(..)
                        ) {
                            self.location = Location::Work(Some(r.id));
                        }
                        if matches!(form, Form::Undo(_)) {
                            "已撤回最近的修改".into()
                        } else {
                            "已取消时间块".into()
                        }
                    }
                    Form::Done(_) | Form::Pick { .. } => unreachable!(),
                };
                let action = if r.changed {
                    action.as_str()
                } else {
                    "未发生变化"
                };
                (format!("{action} · {}", r.title), r.projection_updated)
            }
        };
        if conflicts > 0 {
            text.push_str(&format!(" · 有 {conflicts} 处时间冲突"));
        }
        if !updated {
            text.push_str(" · 已保存，视图待刷新");
        }
        self.notice = Some(Notice {
            text,
            unlocked,
            warning: !updated || conflicts > 0,
        });
        if previous.0 != self.day {
            self.live_day = None;
        }
        if previous != (self.day, self.location) {
            self.history.push(previous);
        }
        self.detail_task = None;
        self.details = None;
        self.reload(cx);
    }
}

// Preserve the start's local clock and the elapsed duration. Never silently
// choose an offset for a missing or repeated hour on the new date.
fn carry_inputs(span: DateTimeSpan, day: NaiveDate, zone: Tz) -> (String, String) {
    use chrono::TimeZone;
    let clock = span.start().with_timezone(&zone).time();
    let Some(start) = zone.from_local_datetime(&day.and_time(clock)).single() else {
        return (format!("{day} {}", clock.format("%H:%M")), String::new());
    };
    let start = start.fixed_offset();
    let end = start + (span.end() - span.start());
    match DateTimeSpan::new(start, end.with_timezone(&zone).fixed_offset(), zone) {
        Ok(next) => span_inputs(next, zone),
        Err(_) => (start.to_rfc3339(), String::new()),
    }
}

pub(super) fn shifted(
    start: &str,
    end: &str,
    zone: Tz,
    minutes: i64,
) -> Result<(String, String), String> {
    let span = mcbtodo_client::model::edit::parse_block(start.trim(), end.trim(), zone)?;
    let shift = |instant: chrono::DateTime<chrono::FixedOffset>| {
        instant
            .checked_add_signed(chrono::Duration::minutes(minutes))
            .map(|t| t.with_timezone(&zone).fixed_offset())
            .ok_or("日期越界")
    };
    let next = DateTimeSpan::new(shift(span.start())?, shift(span.end())?, zone)
        .map_err(|e| e.to_string())?;
    Ok(span_inputs(next, zone))
}

pub(super) fn span_inputs(span: DateTimeSpan, zone: Tz) -> (String, String) {
    let start = span.start().with_timezone(&zone);
    let end = span.end().with_timezone(&zone);
    let fmt = if start.date_naive() == end.date_naive() {
        "%H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    let fields = (
        start.format("%Y-%m-%d %H:%M").to_string(),
        end.format(fmt).to_string(),
    );
    if mcbtodo_client::model::edit::parse_block(&fields.0, &fields.1, zone)
        .is_ok_and(|v| v.start() == span.start() && v.end() == span.end())
    {
        fields
    } else {
        (start.to_rfc3339(), end.to_rfc3339())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::edit::parse_block;

    #[test]
    fn rollover_distinguishes_today_pinned_date_and_browsing() {
        let old = parse_date("2026-12-31").unwrap();
        let day = parse_date("2027-01-01").unwrap();
        assert!(should_roll(Some(old), old, day));
        assert!(!should_roll(None, old, day));
        assert!(!should_roll(Some(old), day, day));
        assert!(!should_roll(Some(old), old, old));
    }

    #[test]
    fn carryover_keeps_wall_start_and_elapsed_duration_across_dst() {
        let zone = chrono_tz::America::New_York;
        let day = parse_date("2026-03-08").unwrap();
        let before = parse_block("2026-03-07 01:30", "03:30", zone).unwrap();
        let (start, end) = carry_inputs(before, day, zone);
        assert_eq!(start, "2026-03-08 01:30");
        assert_eq!(end, "04:30");
        for (day, initial) in [
            ("2026-03-08", "2026-03-07 02:15"),
            ("2026-11-01", "2026-10-31 01:15"),
        ] {
            let block = parse_block(initial, "03:30", zone).unwrap();
            let (start, end) = carry_inputs(block, parse_date(day).unwrap(), zone);
            assert!(parse_block(&start, &end, zone).is_err());
        }
    }

    #[test]
    fn shifting_both_endpoints_keeps_overnight_dates_explicit() {
        let zone = chrono_tz::Asia::Shanghai;
        let fields = shifted("2026-12-18 23:00", "23:45", zone, 30).unwrap();
        assert_eq!(
            fields,
            ("2026-12-18 23:30".into(), "2026-12-19 00:15".into())
        );
        assert_eq!(
            shifted(&fields.0, &fields.1, zone, -30).unwrap(),
            ("2026-12-18 23:00".into(), "23:45".into())
        );
        assert!(shifted("2026-12-18 23:00", "21:00", zone, 30).is_err());
    }

    #[test]
    fn fall_back_hour_and_subminute_inputs_round_trip() {
        let zone = chrono_tz::America::New_York;
        let before = "2026-11-01T01:30:00-04:00";
        let after = "2026-11-01T01:30:00-05:00";
        let fields = shifted(before, after, zone, 30).unwrap();
        let block = parse_block(&fields.0, &fields.1, zone).unwrap();
        assert_eq!(block.start().to_rfc3339(), "2026-11-01T01:00:00-05:00");
        assert_eq!((block.end() - block.start()).num_seconds(), 3600);

        let exact = parse_block(
            "2026-11-08T01:00:10-05:00",
            "2026-11-08T01:30:19-05:00",
            zone,
        )
        .unwrap();
        let (start, end) = span_inputs(exact, zone);
        assert_eq!(parse_block(&start, &end, zone).unwrap(), exact);
    }
}
