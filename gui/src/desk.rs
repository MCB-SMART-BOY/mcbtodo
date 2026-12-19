//! One in-flight request per window. Keep the last rendered observation while
//! the session is away on the background executor, including across reconnects.
mod ui;

use crate::Opening;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyBinding, ScrollHandle, ScrollStrategy,
    UniformListScrollHandle, Window, actions,
    component::input::{InputEvent, InputState},
};
use mcbtodo_client::desk::Desk;
use mcbtodo_domain::Id;
use std::{collections::HashMap, time::Duration};

const CONTEXT: &str = "DailyDesk";
const BOARD: &str = "DailyBoard";
actions!(
    daily_desk,
    [
        Exit,
        Compose,
        Back,
        Plans,
        Scopes,
        ScopePrev,
        ScopeNext,
        ScopeEnter,
        HistoryUp,
        HistoryDown
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-q", Exit, Some(CONTEXT)),
        KeyBinding::new("cmd-q", Exit, Some(CONTEXT)),
        KeyBinding::new("ctrl-l", Compose, Some(CONTEXT)),
        KeyBinding::new("c", Compose, Some(BOARD)),
        KeyBinding::new("s", Scopes, Some(BOARD)),
        KeyBinding::new("ctrl-s", Scopes, Some(CONTEXT)),
        KeyBinding::new("up", ScopePrev, Some("DailyScopes")),
        KeyBinding::new("down", ScopeNext, Some("DailyScopes")),
        KeyBinding::new("enter", ScopeEnter, Some("DailyScopes")),
        KeyBinding::new("escape", Back, Some(CONTEXT)),
        KeyBinding::new("ctrl-b", Back, Some(CONTEXT)),
        KeyBinding::new("ctrl-p", Plans, Some(CONTEXT)),
        KeyBinding::new("pageup", HistoryUp, Some(CONTEXT)),
        KeyBinding::new("pagedown", HistoryDown, Some(CONTEXT)),
    ]);
}

struct Submission {
    text: String,
    source: Source,
}

#[derive(PartialEq, Eq)]
enum Source {
    Switch(Page),
    Chat,
    Form,
    Button,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Board,
    Plan,
    Chat,
    Scopes,
}

struct Form {
    caption: String,
    command: String,
    context: DraftContext,
}

#[derive(Default)]
struct Unsent {
    input: String,
    draft: Option<DraftContext>,
    form: Option<Form>,
    field: String,
}

/// A line of text can address the selected work implicitly or a plan by
/// position. Never let a refresh retarget an unfinished line silently.
#[derive(Debug, PartialEq, Eq)]
struct DraftContext {
    scope: Id,
    focus: Option<Id>,
    date: chrono::NaiveDate,
    seq: u64,
    agent: String,
    plan: Option<(Id, String)>,
}

impl DraftContext {
    fn new(desk: &Desk) -> Self {
        Self {
            scope: desk.scope,
            focus: desk.focus,
            date: desk.view.date,
            seq: desk.view.cursor.seq,
            agent: desk.agent_name().into(),
            plan: desk.plan.as_ref().map(|p| (p.id, p.proof.clone())),
        }
    }

    fn stale(&self, desk: &Desk, text: &str) -> bool {
        text.trim_start().starts_with('/') && self != &Self::new(desk)
    }
}

pub struct Workbench {
    session: Option<Desk>,
    shown: Desk,
    groups: [Vec<usize>; 3],
    lane: usize,
    page: Page,
    window_title: String,
    unsent: HashMap<Id, Unsent>,
    selected_scope: Id,
    scope_scroll: UniformListScrollHandle,
    focus: FocusHandle,
    form: Option<Form>,
    field: Entity<InputState>,
    notice: Option<String>,
    draft: Option<DraftContext>,
    input: Entity<InputState>,
    history: ScrollHandle,
    sending: bool,
    queued: Option<Submission>,
    error: Option<String>,
    offline: Option<String>,
}

impl Workbench {
    pub fn new(
        mut desk: Desk,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let groups = desk.group_indices();
        let lane = if opening.agenda {
            2
        } else if opening.review {
            0
        } else {
            1
        };
        if (opening.review || opening.agenda)
            && let Some(&i) = groups[lane].first()
        {
            desk.focus = Some(desk.view.rows[i].item.id);
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("本地记录或 /help 查看命令"));
        let focus = cx.focus_handle();
        let field = cx.new(|cx| InputState::new(window, cx));
        if opening.chat {
            input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&focus, cx);
        }
        cx.subscribe_in(
            &field,
            window,
            |app: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    app.save_form(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &input,
            window,
            |app: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    app.submit(input.read(cx).value().to_string(), Source::Chat, window, cx)
                }
                InputEvent::Change => {
                    if input.read(cx).value().is_empty() {
                        app.draft = None;
                    } else if app.draft.is_none() {
                        app.draft = Some(DraftContext::new(&app.shown));
                    }
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update_in(cx, |app, window, cx| app.request(None, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            unsent: HashMap::new(),
            selected_scope: desk.scope,
            scope_scroll: Default::default(),
            session: Some(desk.clone()),
            shown: desk,
            groups,
            lane,
            window_title: String::new(),
            page: if opening.chat {
                Page::Chat
            } else {
                Page::Board
            },
            field,
            focus,
            form: None,
            notice: None,
            draft: None,
            input,
            history: ScrollHandle::new(),
            queued: None,
            sending: false,
            error: None,
            offline: None,
        }
    }

    fn select(&mut self, id: Id, cx: &mut Context<Self>) {
        if !self.sending {
            self.shown.focus = Some(id);
            cx.notify();
        }
    }

    fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        if page == Page::Chat {
            self.input.update(cx, |s, cx| s.focus(window, cx));
            self.history.scroll_to_bottom();
        } else if page == Page::Scopes {
            window.focus(&self.focus, cx);
            self.selected_scope = self.shown.scope;
            self.move_scope(0, cx);
        } else if self.form.is_some() {
            self.field.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn move_scope(&mut self, by: isize, cx: &mut Context<Self>) {
        let scopes = &self.shown.scopes;
        if scopes.is_empty() {
            return;
        }
        let index = scopes
            .iter()
            .position(|s| s.id == self.selected_scope)
            .unwrap_or(0)
            .saturating_add_signed(by)
            .min(scopes.len() - 1);
        self.selected_scope = scopes[index].id;
        self.scope_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose_scope(&mut self, id: Id, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.shown.scope {
            self.navigate(page, window, cx);
        } else {
            self.submit(format!("/scope {id}"), Source::Switch(page), window, cx);
        }
    }

    fn swap_drafts(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx).value().to_string();
        if !input.is_empty() || self.form.is_some() {
            self.unsent.insert(
                self.shown.scope,
                Unsent {
                    input,
                    draft: self.draft.take(),
                    form: self.form.take(),
                    field: self.field.read(cx).value().to_string(),
                },
            );
        }
        let saved = self.unsent.remove(&id).unwrap_or_default();
        self.draft = saved.draft;
        self.form = saved.form;
        self.input
            .update(cx, |s, cx| s.set_value(saved.input, window, cx));
        self.field
            .update(cx, |s, cx| s.set_value(saved.field, window, cx));
        self.notice = None;
        self.error = None;
    }

    fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sending {
            self.form = None;
            self.error = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn edit(
        &mut self,
        caption: &str,
        command: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending {
            return;
        }
        self.error = None;
        self.notice = None;
        self.form = Some(Form {
            caption: caption.into(),
            command: command.into(),
            context: DraftContext::new(&self.shown),
        });
        self.field.update(cx, |s, cx| {
            s.set_value(value.to_owned(), window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        if form.context != DraftContext::new(&self.shown) {
            self.error = Some("目标已变化，请取消并重新选择工作或计划。".into());
            cx.notify();
            return;
        }
        let text = format!("{} {}", form.command, self.field.read(cx).value());
        self.submit(text, Source::Form, window, cx);
    }

    fn submit(
        &mut self,
        text: String,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending || text.trim().is_empty() {
            return;
        }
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
                self.error =
                    Some("输入期间工作区或选择已变化。请核对当前工作与计划，再次发送。".into());
            }
            cx.notify();
            return;
        }
        self.sending = true;
        self.error = None;
        self.notice = None;
        self.request(Some(Submission { text, source }), window, cx);
        cx.notify();
    }

    fn request(
        &mut self,
        submission: Option<Submission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut desk) = self.session.take() else {
            // Never let an idle poll swallow Enter. A changed observation
            // invalidates this queued intent before it can be interpreted.
            if submission.is_some() {
                self.queued = submission;
            }
            return;
        };
        let focus = self.shown.focus;
        desk.focus = focus;
        cx.spawn_in(window, async move |this, cx| {
            let (mut desk, submission, result) = cx
                .background_spawn(async move {
                    let result = match &submission {
                        None => desk.refresh(),
                        Some(cmd) => desk.send(&cmd.text).map(|_| true),
                    };
                    (desk, submission, result)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let changed = matches!(result, Ok(true));
                let mut destination = None;
                if let Some(sent) = submission {
                    app.sending = false;
                    app.error = result.err().map(|e| format!("{e:#}"));
                    if sent.source == Source::Chat
                        && changed
                        && app.input.read(cx).value().as_str() == sent.text
                    {
                        app.input.update(cx, |s, cx| s.set_value("", window, cx));
                        app.draft = None;
                    }
                    if sent.source == Source::Form && changed {
                        app.form = None;
                        if app.page != Page::Chat {
                            window.focus(&app.focus, cx);
                        }
                    }
                    if sent.source != Source::Chat && changed {
                        app.notice = desk
                            .messages
                            .last()
                            .filter(|m| !m.user)
                            .map(|m| m.text.clone());
                    }
                    if let Source::Switch(page) = sent.source
                        && changed
                    {
                        destination = Some(page);
                    }
                    app.history.scroll_to_bottom();
                } else {
                    let offline = result.err().map(|e| format!("{e:#}"));
                    if !changed && offline == app.offline && app.queued.is_none() {
                        app.session = Some(desk);
                        return;
                    }
                    app.offline = offline;
                    if let Some(queued) = app.queued.take() {
                        if !changed && app.offline.is_none() {
                            app.session = Some(desk);
                            app.request(Some(queued), window, cx);
                            return;
                        }
                        app.sending = false;
                        app.error = Some("工作区已变化或离线，请核对后重新发送。".into());
                    }
                    if app.shown.focus != focus
                        && let Some(id) = app.shown.focus
                        && desk.view.rows.iter().any(|r| r.item.id == id)
                    {
                        desk.focus = Some(id);
                    }
                }
                if app.shown.scope != desk.scope
                    || app.shown.view.cursor != desk.view.cursor
                    || app.shown.view.date != desk.view.date
                {
                    app.groups = desk.group_indices();
                }
                if app.shown.messages.last().map(|m| &m.text)
                    != desk.messages.last().map(|m| &m.text)
                {
                    app.history.scroll_to_bottom();
                }
                if app.shown.confirm && !desk.confirm && app.error.is_none() {
                    app.notice = desk
                        .messages
                        .last()
                        .filter(|m| !m.user)
                        .map(|m| m.text.clone());
                }
                if app.shown.scope != desk.scope {
                    app.swap_drafts(desk.scope, window, cx);
                }
                app.shown = desk.clone();
                app.session = Some(desk);
                if let Some(page) = destination {
                    app.navigate(page, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::{
        planning::{DayPlan, PlanStatus},
        workspace::{Cursor, Scope, service::View},
    };

    fn desk() -> Desk {
        let view = View {
            cursor: Cursor {
                root: Id::from_u128(1),
                epoch: Id::from_u128(2),
                seq: 3,
                digest: String::new(),
            },
            date: "2026-12-19".parse().unwrap(),
            timezone: "UTC".into(),
            rows: vec![],
        };
        Desk::from_view("socket".into(), "vault".into(), chrono_tz::UTC, None, view)
    }

    #[test]
    fn scope_numbers_only_disambiguate_siblings_even_with_subtrees_in_between() {
        let mut desk = desk();
        let scope = |id, home: Option<u128>, name: &str| Scope {
            id: Id::from_u128(id),
            home: home.map(Id::from_u128),
            name: name.into(),
            rev: 1,
            project: false,
        };
        desk.scopes = vec![
            scope(1, None, "工作室"),
            scope(2, Some(1), "设计"),
            scope(3, Some(2), "设计"),
            scope(4, Some(1), "设计"),
        ];
        let label = |i| ui::scope_caption(&desk, Id::from_u128(i));
        assert_eq!(label(1), "工作室");
        assert_eq!(label(2), "工作室 / 设计  ·  #2");
        assert_eq!(label(3), "工作室 / 设计 / 设计");
        assert_eq!(label(4), "工作室 / 设计  ·  #4");
    }

    #[test]
    fn in_progress_commands_stay_bound_to_the_observed_selection_and_plan() {
        let mut desk = desk();
        desk.focus = Some(Id::from_u128(4));
        desk.plan = Some(DayPlan {
            id: Id::from_u128(5),
            status: PlanStatus::Draft,
            source: "test".into(),
            proof: "first".into(),
            rows: vec![],
            conflicts: vec![],
            issues: vec![],
        });
        let draft = DraftContext::new(&desk);
        assert!(!draft.stale(&desk, "/done"));
        let mut changed = desk.clone();
        changed.focus = Some(Id::from_u128(6));
        assert!(draft.stale(&changed, "  /done"));
        assert!(!draft.stale(&changed, "记录今天的进度"));
        changed = desk.clone();
        changed.plan.as_mut().unwrap().proof = "new revision".into();
        assert!(draft.stale(&changed, "/toggle 1"));
        changed = desk.clone();
        std::sync::Arc::make_mut(&mut changed.view).date = desk.view.date.succ_opt().unwrap();
        assert!(draft.stale(&changed, "/time 2026-12-19T15:00 16:00"));
    }
}
