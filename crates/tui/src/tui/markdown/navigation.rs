use super::*;
mod search;
use search::Search;
#[derive(Default)]
pub(super) struct Navigation {
    search: Option<Search>,
    details: Option<(ReviewViewport, String)>,
    help: bool,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    prefix: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tui) struct Visit {
    at: Place,
    date: NaiveDate,
    focus: Option<FocusIdentity>,
    hour: usize,
    follow: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Board,
    Review,
    Page(View),
    Inspector,
}
impl Navigation {
    pub(super) fn editing(&self) -> bool {
        self.search.is_some() || self.details.is_some()
    }
    pub(super) fn paste(&mut self, text: &str) -> bool {
        if let Some(s) = &mut self.search {
            s.paste(text);
            return true;
        }
        self.details.is_some()
    }
    pub(super) fn project(&self) -> Option<Panel<'_>> {
        if let Some((view, text)) = &self.details {
            return Some(Panel {
                heading: if self.help {
                    "Markdown 独立模式 · 快捷键"
                } else {
                    "工作详情"
                }
                .into(),
                notice: String::new(),
                tip: "F4 / Esc 返回 · ↑↓ 滚动",
                body: Body::Text(view, text.clone()),
            });
        }
        self.search.as_ref().map(Search::panel)
    }
}
impl State {
    pub(super) fn markdown_panel_key(&mut self, key: KeyEvent) -> Action {
        let nav = &mut self.markdown.navigation;
        if let Some((view, _)) = &nav.details {
            if matches!(key.code, Esc | F(4) | F(1)) {
                nav.details = None;
            } else {
                view.scroll(key.code);
            }
            return Action::Continue;
        }
        let Some(s) = &mut nav.search else {
            return Action::Continue;
        };
        if let Some(action) = s.key(key) {
            return action;
        }
        nav.search = None;
        Action::Continue
    }
    pub(in crate::tui) fn markdown_focus(&self, vault: &Workspace) -> Option<FocusIdentity> {
        match &self.overlay {
            Overlay::Workbench(p) => p.focus(),
            Overlay::Resume(p) => p.id().map(FocusIdentity::Document),
            Overlay::Inspect(p) => p.target().map(FocusIdentity::Document),
            _ => self
                .calendar_detail
                .as_ref()
                .map(|detail| detail.focus)
                .or_else(|| {
                    if self.view == View::Month {
                        return self.calendar_focus;
                    }
                    if self.view == View::Week {
                        return self
                            .week(vault)
                            .ok()?
                            .focused_timed(self.day, self.week_hour, vault.timezone())
                            .map(calendar_focus);
                    }
                    self.selected_focus(vault)
                }),
        }
    }
    pub(super) fn snapshot(&self, vault: &Workspace) -> Visit {
        let at = match self.overlay {
            Overlay::Workbench(_) => Place::Board,
            Overlay::Resume(_) => Place::Review,
            Overlay::Inspect(_) => Place::Inspector,
            _ => Place::Page(self.view),
        };
        Visit {
            at,
            date: self.day,
            focus: self.markdown_focus(vault),
            hour: self.week_hour,
            follow: self.follow_today,
        }
    }
    pub(super) fn remember_markdown(&mut self, old: Visit) {
        if self.markdown.navigation.back.len() >= 100 {
            self.markdown.navigation.back.remove(0);
        }
        self.markdown.navigation.back.push(old);
        self.markdown.navigation.forward.clear();
    }
    pub(super) fn visit_view(&mut self, vault: &Workspace, view: View) -> Action {
        self.visit(vault, Place::Page(view), self.markdown_focus(vault))
    }
    fn visit(&mut self, vault: &Workspace, at: Place, focus: Option<FocusIdentity>) -> Action {
        let old = self.snapshot(vault);
        let mut new = Visit { at, focus, ..old };
        if at == Place::Page(View::Week) && old.at != at {
            use chrono::Timelike;
            new.hour = match focus {
                Some(FocusIdentity::Calendar {
                    occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
                    ..
                }) => span.start().with_timezone(&vault.timezone()).hour() as usize,
                _ => 9,
            };
        }
        if old != new {
            self.remember_markdown(old);
        }
        Action::Markdown(Step::Locate(new))
    }
    fn travel(&mut self, vault: &Workspace, forward: bool) -> Action {
        let now = self.snapshot(vault);
        let nav = &mut self.markdown.navigation;
        let (from, to) = if forward {
            (&mut nav.forward, &mut nav.back)
        } else {
            (&mut nav.back, &mut nav.forward)
        };
        let Some(target) = from.pop() else {
            return Action::Continue;
        };
        to.push(now);
        Action::Markdown(Step::Locate(target))
    }
    pub(super) fn markdown_locate(
        &mut self,
        v: Visit,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
    ) {
        self.overlay = Overlay::None;
        self.calendar_detail = None;
        self.anchor = None;
        self.graph_selection = None;
        self.pending_keys = None;
        self.set_day(v.date);
        self.follow_today = v.follow;
        self.week_hour = v.hour;
        let id = v.focus.map(FocusIdentity::document_id);
        match v.at {
            Place::Board => {
                self.workbench(workbench::Step::Open { plans: false }, vault, paths);
                if let Overlay::Workbench(p) = &mut self.overlay {
                    p.position(v.focus);
                }
            }
            Place::Review => {
                self.daily(daily::Step::Review, vault, paths);
                if let Overlay::Resume(p) = &mut self.overlay {
                    p.position_id(id);
                }
            }
            Place::Page(view) => {
                self.switch(view, vault);
                self.set_day(v.date);
                self.restore_focus(vault, v.focus);
            }
            Place::Inspector => {
                if let Some(id) = id {
                    self.overlay = Overlay::Inspect(Box::new(inspector::Inspector::new(id)));
                }
            }
        }
    }
    pub(super) fn markdown_navigation(
        &mut self,
        key: KeyEvent,
        vault: &Workspace,
        free: bool,
    ) -> Option<Action> {
        let code = key.code;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let pressed = key.kind == KeyEventKind::Press;
        if ctrl
            && matches!(code, Enter | Char('s'))
            && pressed
            && let Overlay::Workbench(p) = &mut self.overlay
        {
            return Some(p.confirm_key());
        }
        if let Overlay::Daily(panel) = &mut self.overlay
            && ctrl
            && pressed
        {
            if code == Char('l') && panel.mode() == "RESULT" {
                self.overlay = panel.close();
                return Some(Action::Continue);
            }
            return Some(panel.control(code));
        }
        let inspect = matches!(self.overlay, Overlay::Inspect(_));
        if !free && !inspect || self.pending_keys.is_some() {
            return None;
        }
        if !pressed {
            return None;
        }
        if !ctrl
            && !alt
            && matches!(self.overlay, Overlay::None)
            && self.keymap.bindings.custom_first(
                self.selection_mode(),
                keymap::KeyScope::View(self.view),
                code,
            )
        {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::SHIFT) && matches!(code, F(4 | 5)) {
            return None;
        }
        if alt && matches!(code, Left | Right) || ctrl && matches!(code, Char('o' | 'i')) {
            return Some(self.travel(vault, matches!(code, Right | Char('i'))));
        }
        if ctrl && code == Char('k') {
            match self.graph_nodes(vault) {
                Ok(rows) => {
                    self.markdown.navigation.search = Some(Search::new(rows, vault.timezone()))
                }
                Err(e) => self.message = format!("无法查找工作 · {e}"),
            }
            return Some(Action::Continue);
        }
        if alt {
            return None;
        }
        if ctrl {
            return match code {
                Char('1'..='3') => {
                    let view = match code {
                        Char('1') => View::Day,
                        Char('2') => View::Week,
                        _ => View::Month,
                    };
                    Some(self.visit(vault, Place::Page(view), self.markdown_focus(vault)))
                }
                Char('z') => Some(Action::Daily(daily::Step::Desktop(daily::Kind::Undo))),
                Char('d') => Some(Action::Daily(daily::Step::ClearDue)),
                _ => None,
            };
        }
        if std::mem::take(&mut self.markdown.navigation.prefix) {
            self.message.clear();
            if matches!(code, Char('d' | 'r')) {
                if let Some(focus) = self.markdown_focus(vault)
                    && let Ok(nodes) = self.graph_nodes(vault)
                    && let Some(node) = nodes.iter().find(|n| n.id == focus.document_id())
                {
                    let edges = if code == Char('d') {
                        &node.prerequisites
                    } else {
                        &node.dependents
                    };
                    if let Some(next) = edges.first().and_then(|i| nodes.get(*i)) {
                        return Some(self.visit(
                            vault,
                            Place::Page(View::Graph),
                            Some(FocusIdentity::Document(next.id)),
                        ));
                    }
                }
                self.message = "没有可跟随的关系".into();
            }
            return Some(Action::Continue);
        }
        if matches!(self.overlay, Overlay::Resume(_))
            && matches!(code, Char('h' | 'l' | 't' | 'T') | Left | Right)
        {
            let old = self.snapshot(vault);
            let follow = matches!(code, Char('t' | 'T'));
            let date = if follow {
                chrono::Utc::now()
                    .with_timezone(&self.workspace_zone?)
                    .date_naive()
            } else if matches!(code, Char('l') | Right) {
                self.day.succ_opt()?
            } else {
                self.day.pred_opt()?
            };
            self.remember_markdown(old);
            return Some(Action::Markdown(Step::Locate(Visit {
                date,
                follow,
                ..old
            })));
        }
        if matches!(self.overlay, Overlay::None)
            && self.calendar_detail.is_none()
            && matches!(self.view, View::Week | View::Month)
            && matches!(code, PageUp | PageDown | Left | Right | Char('h' | 'l'))
        {
            self.remember_markdown(self.snapshot(vault));
        }
        let at = match code {
            F(6) | Char('V') => Place::Review,
            F(7) => Place::Page(View::Week),
            F(8) => Place::Page(View::Graph),
            F(9) => Place::Inspector,
            Char('W') => Place::Board,
            Char('I') => Place::Page(View::Inbox),
            Char('P') => return Some(Action::Workbench(workbench::Step::Open { plans: true })),
            Char('g')
                if inspect
                    || matches!(self.overlay, Overlay::Resume(_) | Overlay::Workbench(_))
                    || matches!(
                        self.view,
                        View::Graph | View::Day | View::Week | View::Agenda | View::Outline
                    ) =>
            {
                self.markdown.navigation.prefix = true;
                self.message = "g d 前置 · g r 后继".into();
                return Some(Action::Continue);
            }
            F(1) => {
                self.markdown.navigation.help = true;
                self.markdown.navigation.details = Some((
                    Default::default(),
                    "W 工作台 · I 收件箱 · P 计划 · V / F6 继续 · Z 起草计划
F7 周历 · Ctrl+1/2/3 日周月 · F8 工作项 · F9 关系图
F4 详情 · Ctrl+K 查找 · g d 前置 · g r 后继 · Alt+←/→ 历史
A 新建 · F 后续 · C 收集 · E 改名 · X 完成 · O 重开 · U 解锁
D 截止 · Ctrl+D 清除截止 · b 加前置 · B 去前置 · Ctrl+Z 撤回
S 排期 · M 移动 · N 取消时段 · Ctrl+E 修改预览 · Esc 返回
Ctrl+T 启停专注 · Ctrl+Alt+T 停止 · Ctrl+R 提醒 · Ctrl+Shift+T 外观
Ctrl+S 可代替 Ctrl+Enter · Shift+F4 菜单 · Shift+F5 命令面板
F5 刷新 · Q 退出 · ? 自定义按键与更多命令"
                        .into(),
                ));
                return Some(Action::Continue);
            }
            Char('R') | F(5) => {
                return Some(match self.overlay {
                    Overlay::Workbench(_) => Action::Workbench(workbench::Step::Reload),
                    Overlay::Resume(_) => Action::Daily(daily::Step::Review),
                    _ => Action::Reload,
                });
            }
            Char('Z') if !matches!(self.overlay, Overlay::Workbench(_)) => {
                let Some(id) = self.markdown_focus(vault).map(FocusIdentity::document_id) else {
                    self.message = "请选择工作".into();
                    return Some(Action::Continue);
                };
                return Some(Action::Workbench(workbench::Step::Draft(id)));
            }
            F(4) => return Some(Action::Markdown(Step::Details)),
            Enter if matches!(self.overlay, Overlay::None) && self.view == View::Inbox => {
                return Some(Action::Daily(daily::Step::Desktop(daily::Kind::File)));
            }
            Char('Q') => return Some(Action::Quit),
            _ => {
                use daily::Kind::*;
                let kind = match code {
                    Char('A') => Add,
                    Char('F') => After,
                    Char('D') => Due,
                    Char('S') => Schedule,
                    Char('M') => Move,
                    Char('N') => Unschedule,
                    Char('X') => Done,
                    Char('C') => Capture,
                    Char('E') => Rename,
                    Char('O') => Reopen,
                    Char('b') => Depend,
                    Char('B') => Undepend,
                    _ => return None,
                };
                return Some(Action::Daily(daily::Step::Desktop(kind)));
            }
        };
        let focus = self.markdown_focus(vault);
        if at == Place::Inspector && focus.is_none() {
            self.message = "请选择一项工作".into();
            return Some(Action::Continue);
        }
        Some(self.visit(vault, at, focus))
    }
    pub(super) fn show_details(&mut self, vault: &Workspace, paths: &WorkspacePaths) {
        let Some(id) = self.markdown_focus(vault).map(FocusIdentity::document_id) else {
            self.message = "请选择工作".into();
            return;
        };
        match daemon_client::dependency_details(paths, id) {
            Ok(details) => {
                let zone = self.workspace_zone.unwrap_or(vault.timezone());
                let mut rows = vec![
                    escaped(&details.item.title),
                    id.to_string(),
                    format!(
                        "{} / {}",
                        escaped(&details.item.project),
                        escaped(&details.item.task)
                    ),
                ];
                if let Some(due) = details.item.deadline.and_then(|v| v.local_date(zone)) {
                    rows.push(format!("截止 {}", due));
                }
                for slot in details.blocks {
                    rows.push(daily::span_label(slot.when, zone));
                }
                for item in details.prerequisites {
                    rows.push(format!("前置 ← {}  {}", escaped(&item.title), item.id));
                }
                for item in details.dependents {
                    rows.push(format!("后继 → {}  {}", escaped(&item.title), item.id));
                }
                self.markdown.navigation.help = false;
                self.markdown.navigation.details = Some((Default::default(), rows.join("\n")));
            }
            Err(e) => self.message = format!("工作详情读取失败 · {e}"),
        }
    }
}
