//! Own the window's in-flight read, submit, cancellation and reconnect lifecycle.
use super::*;
impl Workbench {
    pub(super) fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.offline.is_some() && !self.sending {
            self.reconnect = true;
            self.request(None, window, cx);
        }
    }

    pub(super) fn stop_reply(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            // The background worker may still be checking the selected identity.
            // Retry cancellation in the poller until the turn actually starts.
            live.stopping = true;
            self.shown.cancel_agent();
            cx.notify();
        }
    }

    pub(super) fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.room.unsaved(cx) || (self.room.editing() && self.sending) {
            self.error = Some("有未保存的修改。请先按 Ctrl ↵ 保存，或按 Esc 取消编辑。".into());
            cx.notify();
            return false;
        }
        if let Some(live) = &mut self.live {
            live.quit_when_done = true;
            self.stop_reply(cx);
            return false;
        }
        if self.sending {
            self.error = Some("操作尚未结束，请稍后关闭窗口。".into());
            cx.notify();
            return false;
        }
        true
    }

    // Only a routed /ask owns a live stream. Dropping the reply stops
    // sampling immediately, even if another invocation starts on the next frame.
    pub(super) fn follow_reply(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.follow_latest = true;
        self.live = Some(LiveReply {
            prompt,
            message: None,
            approval: None,
            stopping: false,
            quit_when_done: false,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    if this
                        .update(cx, |app, cx| {
                            let Some(live) = &mut app.live else { return };
                            if live.stopping {
                                app.shown.cancel_agent();
                            }
                            // A permission request can arrive without a text delta.
                            let approval = app.shown.agent_approval().map(|request| request.id);
                            if live.approval != approval {
                                live.approval = approval;
                                cx.notify();
                            }
                            if let Some(part) = app.shown.streaming()
                                && live.message.as_ref() != Some(&part)
                            {
                                live.message = Some(part);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        });
    }

    pub(super) fn request(
        &mut self,
        submission: Option<Submission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((mut desk, ticket)) = self.session.begin() else {
            // Never let an idle poll swallow Enter. A changed observation
            // invalidates this queued intent before it can be interpreted.
            if submission.is_some() && self.queued.is_none() {
                self.queued = submission;
            }
            return;
        };
        let focus = self.shown.focus;
        desk.focus = focus;
        if let Some(sent) = &submission
            && sent.transcript
            && sent.text.split_whitespace().next() == Some("/ask")
        {
            // The input is replaced by progress and approval controls. Keep
            // Escape, paging and quit bound to the visible conversation.
            window.focus(&self.focus, cx);
            self.follow_reply(sent.text.clone(), cx);
        }
        let follow_move = self.page == Page::Board
            && self.nav.mode == Mode::Day
            && submission
                .as_ref()
                .is_some_and(|s| s.source == Source::Form && s.text.starts_with("/quick time "));
        let reconnect = submission.is_none() && std::mem::take(&mut self.reconnect);
        cx.spawn_in(window, async move |this, cx| {
            let (mut desk, submission, result, transcript, move_error) = cx
                .background_spawn(async move {
                    // Keep desktop feedback out of the Scope conversation, including
                    // on failure and when its 100-message transcript is already full.
                    let transcript = submission
                        .as_ref()
                        .filter(|s| {
                            !s.transcript
                                && matches!(
                                    s.source,
                                    Source::Button
                                        | Source::Complete(_)
                                        | Source::Form
                                        | Source::Slots(_)
                                        | Source::Shift(..)
                                )
                        })
                        .map(|_| std::mem::take(&mut desk.messages));
                    let result = match &submission {
                        None if reconnect => desk.reconnect(),
                        None => desk.poll_workspace(),
                        Some(Submission {
                            source: Source::Complete(action),
                            ..
                        }) => action.apply(&mut desk).map(|_| true),
                        Some(Submission {
                            source: Source::DismissReceipt(pending),
                            ..
                        }) => desk.dismiss_completion(*pending).map(|_| true),
                        Some(Submission {
                            source: Source::Home,
                            ..
                        }) => {
                            let mut home = desk.clone();
                            home.enter_scope(home.view.cursor.root)
                                .and_then(|()| home.set_day(None))
                                .map(|()| {
                                    desk = home;
                                    true
                                })
                        }
                        Some(Submission {
                            source: Source::Slots(ids),
                            text,
                            ..
                        }) => desk.propose_slots(ids, text).map(|_| true),
                        Some(Submission {
                            source: Source::Shift(ids, days),
                            ..
                        }) => desk.propose_shift(ids, *days).map(|_| true),
                        Some(Submission {
                            source: Source::Travel(_, to),
                            ..
                        }) => to.load(&mut desk),
                        Some(Submission {
                            source: Source::OpenPlan(id),
                            ..
                        }) => desk.select_plan(*id).map(|_| true),
                        Some(Submission {
                            source: Source::Button | Source::Switch(Page::Board),
                            text,
                            ..
                        }) if text.starts_with("/day ") => {
                            let d = text.trim_start_matches("/day ");
                            if d == "today" {
                                desk.set_day(None).map(|_| true)
                            } else {
                                d.parse()
                                    .map_err(anyhow::Error::from)
                                    .and_then(|d| desk.set_day(Some(d)))
                                    .map(|_| true)
                            }
                        }
                        Some(cmd) if !cmd.transcript => {
                            desk.send_ephemeral(&cmd.text).map(|_| true)
                        }
                        Some(cmd) => desk.send(&cmd.text).map(|_| true),
                    };
                    // Follow the date of the acknowledged block only. A failed
                    // read must never turn a successful save into a retry.
                    let mut move_error = None;
                    if follow_move
                        && matches!(result, Ok(true))
                        && !desk.confirm
                        && let Some(block) = desk
                            .view
                            .rows
                            .iter()
                            .find(|r| Some(r.item.id) == focus)
                            .and_then(|r| r.item.block)
                    {
                        let date = block.start.with_timezone(&desk.zone).date_naive();
                        if date != desk.view.date
                            && let Err(error) = desk.set_day(Some(date))
                        {
                            move_error = Some(format!("已保存到 {date}，打开该日期失败。{error}"));
                        }
                    }
                    (desk, submission, result, transcript, move_error)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                if !app.session.expects(&ticket) {
                    return;
                }
                if !ticket.valid(&app.shown, &desk) {
                    app.session.restore(app.shown.clone());
                    app.sending = false;
                    app.queued = None;
                    app.live = None;
                    app.read_denied = true;
                    window.focus(&app.focus, cx);
                    app.offline = Some("工作区或身份已变化，请重新打开并核对操作结果。".into());
                    cx.notify();
                    return;
                }
                let changed = matches!(result, Ok(true));
                let live = app.live.take();
                if live.as_ref().is_some_and(|reply| reply.quit_when_done) {
                    window.remove_window();
                    return;
                }
                let mut destination = None;
                let refresh = submission.is_none();
                let was_offline = app.offline.is_some();
                let mut travel = None;
                if let Some(sent) = submission {
                    app.sending = false;
                    app.error = result.err().map(|e| format!("{e:#}")).or(move_error);
                    if sent.source == Source::Button && sent.text.starts_with("/agent ") {
                        app.finish_model_setup(window, cx);
                    }
                    let interrupted = live.is_some()
                        && desk.retry_prompt().as_deref() == Some(sent.text.trim())
                        && desk.messages != app.shown.messages;
                    if interrupted {
                        // The persisted reply already shows the failure and the
                        // composer offers recovery. Avoid a second error banner.
                        app.error = None;
                    }
                    if let Some(entered) = &sent.entered
                        && (changed || interrupted)
                        && app.input.read(cx).value().as_str() == entered
                    {
                        app.input.update(cx, |s, cx| s.set_value("", window, cx));
                        app.draft = None;
                    }
                    if sent.source == Source::Chat || (changed && sent.text.starts_with("/agent "))
                    {
                        app.chat_share = None;
                    }
                    if sent.source == Source::Button
                        && changed
                        && sent.text.starts_with("/agent ")
                        && !Desk::shares_focus(&app.input.read(cx).value())
                        && let Some(draft) = &mut app.draft
                    {
                        // The selection is explicit. Retain the other facts observed
                        // when composing, so a stale work attachment still fails.
                        draft.agent = desk.agent_name().to_owned();
                        draft.endpoint = desk.active_endpoint().map(str::to_owned);
                        draft.service = desk.active_service_id();
                        draft.model = desk
                            .active_model()
                            .map(|(id, personal)| (id.into(), personal));
                    }
                    if live.is_some() && app.page == Page::Chat {
                        app.input.update(cx, |s, cx| s.focus(window, cx));
                    }
                    if matches!(sent.source, Source::Form | Source::Slots(_)) && changed {
                        app.form = None;
                        if app.page != Page::Chat {
                            window.focus(&app.focus, cx);
                        }
                    }
                    if !changed {
                        app.trail.origin = None;
                    }
                    if sent.source != Source::Chat && changed {
                        if sent.text.starts_with("/add ") && app.page == Page::Board {
                            app.nav.compact_details =
                                window.viewport_size().width < gpui_kit::px(layout::SPLIT);
                        }
                        if let Source::Travel(back, to) = sent.source {
                            travel = Some((back, app.location(), *to));
                        } else {
                            let before = app.location();
                            destination = app.after_submit(&sent, &desk);
                            app.recent_edit = app
                                .notice
                                .clone()
                                .filter(|_| {
                                    desk.view.cursor != app.shown.view.cursor
                                        && (matches!(sent.source, Source::Complete(_))
                                            || matches!(
                                                sent.text.split_whitespace().next(),
                                                Some(
                                                    "/quick"
                                                        | "/add"
                                                        | "/undo"
                                                        | "/redo"
                                                        | "/confirm"
                                                )
                                            ))
                                })
                                .map(|text| {
                                    (text, desk.view.cursor.seq, std::time::Instant::now())
                                });
                            // Keep the previous journal page intact until the
                            // selected date has been accepted by the resident.
                            if app.page == Page::Scopes && app.room.is_journal() {
                                if sent.source == Source::Button && sent.text == "/day today" {
                                    app.follow_today();
                                } else if sent.source == Source::Switch(Page::Board)
                                    && sent.text.starts_with("/day ")
                                {
                                    app.nav.weekly_load = false;
                                    app.notice = app.nav.switch_view(Mode::Day, &mut desk);
                                }
                            }
                            let followed = follow_move
                                && destination.is_none()
                                && desk.view.date != app.shown.view.date;
                            if followed {
                                app.nav.retain_selection = true;
                                app.nav.day_scroll = ScrollHandle::new();
                            }
                            if followed || destination.is_some_and(|p| p != app.page) {
                                app.trail.origin.get_or_insert(before);
                            }
                        }
                    } else if changed && live.is_none() {
                        app.follow_latest = true;
                    }
                } else {
                    let hide = crate::workspace_client::hide_after_read(app.read_denied, &result);
                    if hide && !app.read_denied {
                        app.notice = None;
                        app.recent_edit = None;
                        app.checking = None;
                        window.focus(&app.focus, cx);
                    }
                    app.read_denied = hide;
                    let offline = result.err().map(|e| format!("{e:#}"));
                    let reconciled = app.shown.pending_completion() != desk.pending_completion()
                        || app.shown.completion_needs_refresh() != desk.completion_needs_refresh();
                    if !reconnect
                        && !changed
                        && !reconciled
                        && offline == app.offline
                        && app.queued.is_none()
                    {
                        app.session.restore(desk);
                        return;
                    }
                    app.offline = offline;
                    if reconciled {
                        app.checking = None;
                        app.notice = desk.completion_notice().map(str::to_owned);
                        app.recent_edit = app
                            .notice
                            .clone()
                            .filter(|_| CompletionState::read(&desk) == CompletionState::Ready)
                            .map(|text| (text, desk.view.cursor.seq, std::time::Instant::now()));
                    }
                    if let Some(queued) = app.queued.take() {
                        if !changed && !reconciled && app.offline.is_none() {
                            app.session.restore(desk);
                            app.request(Some(queued), window, cx);
                            return;
                        }
                        app.sending = false;
                        app.trail.origin = None;
                        app.error = Some("工作区已变化或离线，请核对后重新发送。".into());
                        if queued.source == Source::Button && queued.text.starts_with("/agent ") {
                            app.finish_model_setup(window, cx);
                        }
                    }
                    if app.shown.focus != focus
                        && let Some(id) = app.shown.focus
                        && desk.view.rows.iter().any(|r| r.item.id == id)
                    {
                        desk.focus = Some(id);
                    }
                }
                if let Some(history) = transcript {
                    desk.messages = history;
                }
                if app.palette.is_some()
                    && (app.shown.view.cursor != desk.view.cursor
                        || app.shown.view.date != desk.view.date
                        || app.offline.is_some())
                {
                    app.dismiss_palette(window, cx);
                    app.error = Some("工作区已变化，请核对后重新选择操作。".into());
                }
                if app.nav.shift.is_some()
                    && (app.shown.view.cursor != desk.view.cursor
                        || app.shown.view.date != desk.view.date
                        || app.offline.is_some())
                {
                    app.nav.clear_marks();
                    app.error = Some("工作区或日期已变化，请重新选择改期事项。".into());
                }
                app.reconcile_navigation(&mut desk, travel.is_some(), refresh);
                if !app.sending
                    && app.page == Page::Board
                    && destination.is_none()
                    && desk.plan.as_ref().is_some_and(|p| {
                        p.status == PlanStatus::Draft
                            && app.shown.plan.as_ref().map(|old| old.id) != Some(p.id)
                    })
                {
                    app.notice = Some("收到共享计划，打开「审阅」核对差异。".into());
                }
                if refresh
                    && app.shown.confirm
                    && !desk.confirm
                    && app.error.is_none()
                    && destination.is_none()
                {
                    app.notice = desk
                        .messages
                        .last()
                        .filter(|m| !m.user)
                        .map(|m| m.text.clone());
                }
                if app.shown.user_id() != desk.user_id()
                    || app.shown.view.cursor.root != desk.view.cursor.root
                    || app.shown.view.cursor.epoch != desk.view.cursor.epoch
                {
                    app.settings = None;
                    app.model_picker = None;
                }
                if app.shown.scope != desk.scope
                    || app.shown.conversation_id() != desk.conversation_id()
                {
                    app.swap_drafts(&desk, window, cx);
                }
                if app.shown.agent_name() != desk.agent_name() {
                    let hint = if desk.agent_name() == "local" {
                        "写下想法…"
                    } else {
                        "输入问题…"
                    };
                    app.input
                        .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
                }
                if app.nav.multi
                    && app.shown.scope == desk.scope
                    && destination == Some(Page::Board)
                    && let Some(&id) = app.nav.marked.last()
                {
                    desk.focus = Some(id);
                }
                if app.shown.scopes != desk.scopes {
                    app.preference_layers.reload();
                }
                app.shown = desk.clone();
                app.session.restore(desk);
                if was_offline && app.offline.is_none() {
                    app.load_connections_if_needed(window, cx);
                }
                let load = app.room.load;
                if let Some((back, old, to)) = travel {
                    app.arrive(back, old, to, window, cx);
                } else if let Some(page) = destination {
                    app.activate(page, window, cx);
                    if page == Page::Board && app.page == page {
                        app.finish_room_jump(window, cx);
                    }
                }
                if (changed || reconnect)
                    && load == app.room.load
                    && (app.page == Page::Scopes
                        || (matches!(app.page, Page::Board | Page::Review)
                            && app.nav.mode == Mode::Canvas))
                {
                    app.refresh_room(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
