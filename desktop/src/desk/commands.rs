//! Route user intent and reconcile the result with the current location.
use super::*;

impl ComposerInput {
    pub(super) fn entered(&self) -> &str {
        match self {
            Self::Text(line) => line,
            Self::Question { entered, .. } => entered,
        }
    }

    pub(super) fn asks(&self) -> bool {
        match self {
            Self::Text(line) => line.split_whitespace().next() == Some("/ask"),
            Self::Question { .. } => true,
        }
    }

    pub(super) fn shares_focus(&self) -> bool {
        match self {
            Self::Text(line) => Desk::shares_focus(line),
            Self::Question { focus, .. } => *focus,
        }
    }

    pub(super) fn question(&self) -> Option<DeskAction> {
        match self {
            Self::Text(_) => None,
            Self::Question { entered, focus } => Some(DeskAction::Ask {
                prompt: entered.trim().to_owned(),
                focus: *focus,
            }),
        }
    }

    // The live reply and recovery preview use the same display label as
    // the SDK transcript. It never goes back into the command parser.
    pub(super) fn prompt_label(&self) -> Option<String> {
        if !self.asks() {
            return None;
        }
        Some(
            self.question()
                .map_or_else(|| self.entered().to_owned(), |q| q.label()),
        )
    }
}

impl Source {
    fn navigate(&self) -> bool {
        match self {
            Self::Switch(..) | Self::Slots(..) | Self::Shift(..) | Self::OpenPlan(_) => true,
            Self::Button(
                DeskAction::Switch(_)
                | DeskAction::NewChat(_)
                | DeskAction::Day(_)
                | DeskAction::Plan(_)
                | DeskAction::Scope(_)
                | DeskAction::Focus(_),
            ) => true,
            Self::Chat(ComposerInput::Text(text)) => {
                matches!(
                    text.split_whitespace().next(),
                    Some("/switch" | "/chat-new")
                ) || ["/day ", "/plan ", "/scope ", "/focus "]
                    .iter()
                    .any(|prefix| text.starts_with(prefix))
            }
            _ => false,
        }
    }

    pub(super) fn chat(&self) -> Option<&ComposerInput> {
        if let Self::Chat(input) = self {
            Some(input)
        } else {
            None
        }
    }

    pub(super) fn is_edit(&self) -> bool {
        match self {
            Self::Complete(_) => true,
            Self::Button(action) | Self::Form(action) => matches!(
                action,
                DeskAction::Rename(_)
                    | DeskAction::Due(_)
                    | DeskAction::Schedule { .. }
                    | DeskAction::Unschedule
                    | DeskAction::Add(_)
                    | DeskAction::Undo
                    | DeskAction::Redo
                    | DeskAction::Confirm
            ),
            _ => false,
        }
    }
}

impl Submission {
    fn new(source: Source, page: Page) -> Self {
        let transcript = match &source {
            Source::Chat(_) => true,
            Source::Button(
                DeskAction::Agent(_) | DeskAction::Undo | DeskAction::Redo | DeskAction::Day(_),
            ) => false,
            Source::Button(_) => page == Page::Chat,
            _ => false,
        };
        Self { source, transcript }
    }

    pub(super) fn completion(desk: &Desk) -> Option<Self> {
        Some(Self {
            source: Source::Complete(Completion::capture(desk)?),
            transcript: false,
        })
    }

    pub(super) fn apply(&self, desk: &mut Desk) -> anyhow::Result<bool> {
        match &self.source {
            Source::Complete(action) => action.apply(desk)?,
            Source::DismissReceipt(pending) => desk.dismiss_completion(*pending)?,
            Source::Home => {
                let mut home = desk.clone();
                home.enter_scope(home.view.cursor.root)?;
                home.set_day(None)?;
                *desk = home;
            }
            Source::Slots(ids, first) => desk.propose_slot_block(ids, *first)?,
            Source::Shift(ids, days) => desk.propose_shift(ids, *days)?,
            Source::Travel(_, to) => return to.load(desk),
            Source::OpenPlan(id) => desk.select_plan(*id)?,
            // Calendar navigation is silent, including a jump from a journal page.
            Source::Button(DeskAction::Day(day)) | Source::Switch(_, DeskAction::Day(day)) => {
                desk.set_day(*day)?
            }
            Source::Chat(input) => match input.question() {
                Some(action) => desk.execute_recorded(action)?,
                None => desk.send(input.entered())?,
            },
            Source::Button(action) if self.transcript => desk.execute_recorded(action.clone())?,
            Source::Button(action) | Source::Switch(_, action) | Source::Form(action) => {
                desk.execute(action.clone())?
            }
        }
        Ok(true)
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
            Submission::new(Source::DismissReceipt(pending), self.page),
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
            self.submit(Source::OpenPlan(id), w, cx);
        }
    }

    pub(super) fn submit_chat(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending
            || text.trim().is_empty()
            || self.page != Page::Chat
            || self.settings.is_some()
            || self.offline.is_some()
        {
            return;
        }
        let input = match self.chat_submission(&text) {
            Ok(input) => input,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.stale(&self.shown, &input))
        {
            if input.shares_focus()
                && self.draft.as_ref().is_some_and(|d| {
                    d.focus != self.shown.focus || d.agent != self.shown.agent_name()
                })
            {
                self.error = Some("将分享的工作或 Agent 已变化，请清空后重新输入。".into());
            } else {
                self.draft = Some(DraftContext::new(&self.shown));
                self.error = Some(
                    if input.asks() {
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
        self.submit(Source::Chat(input), window, cx);
    }

    pub(super) fn submit(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Review
            && matches!(
                source,
                Source::Button(
                    DeskAction::Add(_)
                        | DeskAction::Day(_)
                        | DeskAction::Rename(_)
                        | DeskAction::Due(_)
                        | DeskAction::Schedule { .. }
                        | DeskAction::Unschedule
                )
            )
        {
            self.notice = Some("关闭审阅后可以修改工作。".into());
            cx.notify();
            return;
        }
        if self.form.is_some() && matches!(source, Source::Button(_)) {
            self.error = Some("请先保存当前编辑，或按 Esc 取消。".into());
            cx.notify();
            return;
        }
        if self.sending {
            return;
        }
        if source.navigate() {
            self.remember();
        }
        self.dispatch(Submission::new(source, self.page), window, cx);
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
        let action = match &sent.source {
            Source::Button(DeskAction::Agent(_)) => {
                self.notice = None;
                return None;
            }
            Source::Home => {
                self.room.show_home();
                self.panels.journal_work = None;
                return Some(Page::Scopes);
            }
            Source::Slots(..) | Source::Shift(..) => {
                self.nav.clear_marks();
                self.notice = Some("请核对顺序与时间，可逐项调整或取消选择。".into());
                return Some(Page::Review);
            }
            Source::OpenPlan(_) => return Some(Page::Review),
            Source::Switch(page, _) => return Some(*page),
            Source::Button(action) | Source::Form(action) => action,
            _ => return None,
        };
        self.notice = desk
            .messages
            .last()
            .filter(|m| !m.user)
            .map(|m| m.text.clone());
        if !matches!(self.page, Page::Board | Page::Review | Page::Scopes)
            && !matches!(action, DeskAction::Undo | DeskAction::Redo)
        {
            return None;
        }
        use DeskAction::*;
        match action {
            Add(_) => {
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
            Confirm => {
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
            Review if desk.confirm => {
                self.notice = None;
                return Some(Page::Review);
            }
            Day(_) => self.notice = None,
            Undo if desk.confirm
                && desk
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                self.notice = Some("请核对整批撤回后的安排。".into());
                return Some(Page::Review);
            }
            Undo | Redo if !desk.confirm => {
                let is_redo = *action == Redo;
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
            NewPlan if self.page == Page::Review => {
                self.notice = None;
                return Some(Page::Chat);
            }
            Plan(_) | Toggle(_) if self.page == Page::Review => self.notice = None,
            Redo if desk.confirm => {
                self.notice = Some("请核对重做后的安排。".into());
                return Some(Page::Review);
            }
            Rename(_) | Due(_) | Schedule { .. } | Unschedule | Undo if desk.confirm => {
                self.notice = desk
                    .plan
                    .as_ref()
                    .is_none_or(|p| p.conflicts.is_empty())
                    .then(|| "请核对撤销后的变化。".into());
                return Some(Page::Review);
            }
            Rename(_) | Due(_) | Schedule { .. } | Unschedule
                if desk.plan.as_ref().is_some_and(|p| {
                    p.status == PlanStatus::Draft
                        && self.shown.plan.as_ref().map(|x| x.id) != Some(p.id)
                }) =>
            {
                return Some(Page::Review);
            }
            Rename(_) | Due(_) | Schedule { .. } | Unschedule
                if desk.view.cursor == self.shown.view.cursor =>
            {
                self.notice = Some("内容没有变化".into());
            }
            Schedule { .. } => {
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
            Rename(_) | Due(_) | Unschedule => {
                self.notice = Some(
                    match action {
                        Rename(_) => "已更新标题",
                        Due(Some(_)) => "已设置截止日期",
                        Due(None) => "已清除截止日期",
                        Unschedule => "已取消排期",
                        _ => "已保存",
                    }
                    .into(),
                );
            }
            Set { .. } | SetSchedule { .. } | SetDue { .. } => {
                self.notice = Some("草案已保存。确认提交后工作台才会更新。".into());
                return Some(Page::Review);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_transcripts_depend_on_the_action_and_page_never_the_display_label() {
        let recorded = |page, action| Submission::new(Source::Button(action), page).transcript;
        assert!(recorded(Page::Chat, DeskAction::Today));
        assert!(recorded(
            Page::Chat,
            DeskAction::ChatTitle("/agent local".into())
        ));
        assert!(!recorded(Page::Board, DeskAction::Review));
        assert!(!recorded(Page::Chat, DeskAction::Undo));
        assert!(!recorded(Page::Chat, DeskAction::Day(None)));
        assert!(!recorded(
            Page::Chat,
            DeskAction::Agent(AgentSelection::Select("local".into()))
        ));
        assert!(
            !Submission::new(
                Source::Form(DeskAction::Rename("/ask why".into())),
                Page::Chat
            )
            .transcript
        );
    }
}
