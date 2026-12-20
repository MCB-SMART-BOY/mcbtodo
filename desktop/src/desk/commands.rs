//! Route user intent and reconcile the result with the current location.
use super::*;

impl Submission {
    fn action(source: Source) -> Self {
        Self {
            source,
            text: String::new(),
            entered: None,
            transcript: false,
        }
    }

    pub(super) fn completion(desk: &Desk) -> Option<Self> {
        Some(Self::action(Source::Complete(Completion::capture(desk)?)))
    }
}

impl Workbench {
    pub(super) fn check_receipt(
        &mut self,
        pending: Pending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending
            || self.offline.is_some()
            || self.shown.pending_completion() != Some(pending)
        {
            return;
        }
        if self.checking != Some(pending) {
            self.checking = Some(pending);
            cx.notify();
            return;
        }
        self.dispatch(
            Submission::action(Source::DismissReceipt(pending)),
            window,
            cx,
        );
    }

    pub(super) fn complete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Review {
            self.notice = Some("关闭审阅后可以修改工作。".into());
            cx.notify();
            return;
        }
        if self.form.is_some()
            || self.shown.confirm
            || self.offline.is_some()
            || !CompletionState::read(&self.shown).can_submit(self.sending)
        {
            return;
        }
        if let Some(intent) = Submission::completion(&self.shown) {
            self.dispatch(intent, window, cx);
        }
    }

    pub(super) fn open_plan(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_none() && !self.sending && !self.shown.confirm {
            self.submit("浏览计划".into(), Source::OpenPlan(id), w, cx);
        }
    }

    pub(super) fn submit(
        &mut self,
        text: String,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Review
            && source == Source::Button
            && matches!(
                text.split_whitespace().next(),
                Some("/quick" | "/day" | "/add")
            )
        {
            self.notice = Some("关闭审阅后可以修改工作。".into());
            cx.notify();
            return;
        }
        if self.form.is_some() && source == Source::Button {
            self.error = Some("请先保存当前编辑，或按 Esc 取消。".into());
            cx.notify();
            return;
        }
        if self.sending || text.trim().is_empty() {
            return;
        }
        let (text, entered) = if source == Source::Chat {
            if self.page != Page::Chat || self.settings.is_some() || self.offline.is_some() {
                return;
            }
            let routed = match self.chat_submission(&text) {
                Ok(line) => line,
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            };
            (routed, Some(text))
        } else {
            (text, None)
        };
        if source == Source::Chat
            && self
                .draft
                .as_ref()
                .is_some_and(|d| d.stale(&self.shown, &text))
        {
            if Desk::shares_focus(&text)
                && self.draft.as_ref().is_some_and(|d| {
                    d.focus != self.shown.focus || d.agent != self.shown.agent_name()
                })
            {
                self.error = Some("将分享的工作或 Agent 已变化，请清空后重新输入。".into());
            } else {
                self.draft = Some(DraftContext::new(&self.shown));
                self.error = Some(
                    if text.split_whitespace().next() == Some("/ask") {
                        "草稿尚未发出。请核对当前 Agent 和附件，再次发送。"
                    } else {
                        "输入期间工作区或选择已变化。请核对当前工作与计划，再次发送。"
                    }
                    .into(),
                );
            }
            cx.notify();
            return;
        }
        if matches!(
            source,
            Source::Slots(_) | Source::Shift(..) | Source::Switch(_) | Source::OpenPlan(_)
        ) || matches!(
            text.split_whitespace().next(),
            Some("/switch" | "/chat-new")
        ) || text.starts_with("/day ")
            || text.starts_with("/plan ")
            || text.starts_with("/scope ")
            || text.starts_with("/focus ")
        {
            self.remember();
        }
        let transcript = source == Source::Chat
            || (self.page == Page::Chat
                && source == Source::Button
                && !text.starts_with("/agent ")
                && !matches!(text.as_str(), "/undo" | "/redo"));
        self.dispatch(
            Submission {
                text,
                entered,
                source,
                transcript,
            },
            window,
            cx,
        );
    }

    fn dispatch(&mut self, submission: Submission, window: &mut Window, cx: &mut Context<Self>) {
        self.sending = true;
        self.checking = None;
        self.error = None;
        self.notice = None;
        self.request(Some(submission), window, cx);
        cx.notify();
    }

    pub(super) fn after_submit(&mut self, sent: &Submission, desk: &Desk) -> Option<Page> {
        if matches!(sent.source, Source::DismissReceipt(_) | Source::Complete(_)) {
            self.notice = desk.completion_notice().map(str::to_owned);
            if matches!(sent.source, Source::Complete(_))
                && let Some(title) = self.shown.focus_title()
                && let Some(message) = self.notice.as_deref()
            {
                self.notice = Some(format!("{title}  ·  {message}"));
            }
            return None;
        }
        if sent.text.starts_with("/agent ") {
            self.notice = None;
            return None;
        }
        if sent.source == Source::Home {
            self.room.show_home();
            self.panels.journal_work = None;
            return Some(Page::Scopes);
        }
        if matches!(sent.source, Source::Slots(_) | Source::Shift(..)) {
            self.nav.clear_marks();
            self.notice = Some("请核对顺序与时间，可逐项调整或取消选择。".into());
            return Some(Page::Review);
        }
        if matches!(sent.source, Source::OpenPlan(_)) {
            return Some(Page::Review);
        }
        if let Source::Switch(page) = sent.source {
            return Some(page);
        }
        self.notice = desk
            .messages
            .last()
            .filter(|m| !m.user)
            .map(|m| m.text.clone());
        if !matches!(self.page, Page::Board | Page::Review | Page::Scopes)
            && !matches!(sent.text.as_str(), "/undo" | "/redo")
        {
            return None;
        }
        match sent.text.split_whitespace().next()? {
            "/add" => {
                self.nav.calendar_details = navigation::CalendarDetails::Work;
                self.nav.clear_marks();
                self.nav.filter = Filter::All;
                self.nav.query.clear();
                self.nav.hide_details = false;
                self.notice = Some(
                    if self.page == Page::Scopes {
                        self.panels.journal_work = desk.focus;
                        "已创建，可以在详情里安排时间。"
                    } else {
                        "已创建，可以拖到时间轴或点「安排时间」。"
                    }
                    .into(),
                );
            }
            "/confirm" => {
                // Recover the accepted rows in plan order. Never select skipped,
                // vanished or off-screen items just because their row numbers match.
                self.nav.clear_marks();
                if let Some(plan) = &desk.plan
                    && (plan.status == PlanStatus::Undone
                        || self.shown.pending_redo() == Some(false))
                    && matches!(self.nav.mode, Mode::Day | Mode::Items)
                    && desk.can_write_work()
                {
                    let rows = &desk.view.rows;
                    let visible: std::collections::HashSet<_> = self
                        .nav
                        .indices(desk)
                        .into_iter()
                        .filter_map(|i| rows[i].item.status.is_active().then_some(rows[i].item.id))
                        .collect();
                    for row in &plan.rows {
                        if row.selected
                            && visible.contains(&row.id)
                            && !self.nav.marked.contains(&row.id)
                        {
                            self.nav.marked.push(row.id);
                        }
                    }
                    self.nav.multi = self.nav.marked.len() > 1;
                    if !self.nav.multi {
                        self.nav.marked.clear();
                    }
                }
                let undone = desk
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Undone);
                self.notice = Some(if let Some(redo) = self.shown.pending_redo() {
                    if redo {
                        "已重做。".into()
                    } else {
                        "已撤销。".into()
                    }
                } else if undone {
                    "已撤回，工作台已更新。".into()
                } else {
                    "已提交。按 U 预览整批撤回。".into()
                });
                return Some(Page::Board);
            }
            "/review" if desk.confirm => {
                self.notice = None;
                return Some(Page::Review);
            }
            "/day" => self.notice = None,
            "/undo"
                if desk.confirm
                    && desk
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                self.notice = Some("请核对整批撤回后的安排。".into());
                return Some(Page::Review);
            }
            "/undo" | "/redo" if !desk.confirm => {
                let is_redo = sent.text == "/redo";
                let name = if is_redo {
                    self.shown.redo_label()
                } else {
                    self.shown.undo_label()
                };
                if let Some(name) = name {
                    self.notice = Some(format!(
                        "{} · {name}",
                        if is_redo { "已重做" } else { "已撤销" }
                    ));
                }
            }
            "/new" if self.page == Page::Review => {
                self.notice = None;
                return Some(Page::Chat);
            }
            "/plan" | "/toggle" if self.page == Page::Review => self.notice = None,
            "/redo" if desk.confirm => {
                self.notice = Some("请核对重做后的安排。".into());
                return Some(Page::Review);
            }
            "/quick" | "/undo" if desk.confirm => {
                self.notice = desk
                    .plan
                    .as_ref()
                    .is_none_or(|p| p.conflicts.is_empty())
                    .then(|| "请核对撤销后的变化。".into());
                return Some(Page::Review);
            }
            "/quick"
                if desk.plan.as_ref().is_some_and(|p| {
                    p.status == PlanStatus::Draft
                        && self.shown.plan.as_ref().map(|x| x.id) != Some(p.id)
                }) =>
            {
                return Some(Page::Review);
            }
            "/quick" if desk.view.cursor == self.shown.view.cursor => {
                self.notice = Some("内容没有变化".into());
            }
            "/quick" if sent.text.starts_with("/quick time ") => {
                if let Some(block) = desk
                    .view
                    .rows
                    .iter()
                    .find(|r| Some(r.item.id) == self.shown.focus)
                    .and_then(|r| r.item.block)
                {
                    let start = block.start.with_timezone(&desk.zone);
                    self.notice = Some(format!("已安排在 {}", start.format("%m 月 %d 日 %H:%M")));
                }
            }
            "/quick" => {
                self.notice = Some(
                    match sent.text.split_whitespace().nth(1) {
                        Some("edit") => "已更新标题",
                        Some("due") => "已设置截止日期",
                        Some("clear") => "已清除截止日期",
                        Some("unschedule") => "已取消排期",
                        _ => "已保存",
                    }
                    .into(),
                );
            }
            "/set" => {
                self.notice = Some("草案已保存。确认提交后工作台才会更新。".into());
                return Some(Page::Review);
            }
            _ => {}
        }
        None
    }
}
