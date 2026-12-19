//! Scope navigation is a preview. Only opening an item, board or chat
//! changes the active Desk. All comparisons come from a single observation.
use super::*;
use chrome::{control, outline};
use gpui_kit::component::input::{Textarea, TextareaState};
use mcbtodo_client::desk::environment::{Environment, new_id};
use mcbtodo_domain::workspace::{Action, Cursor, RelationKind, Scope};
use std::collections::{BTreeMap, BTreeSet};
// The set workbench follows the Scope study's independent palette.
const BG: u32 = 0x101516;
const PANEL: u32 = 0x141b1d;
const BORDER: u32 = 0x303c3e;
const RULE: u32 = 0x263133;
const SELECT: u32 = 0x1e3a39;
const BLUE: u32 = 0x65dec3;
const HOVER: u32 = 0x263637;
const MUTED: u32 = 0x9caeaf;
const TEXT: u32 = 0xeff7f4;
const AMBER: u32 = 0xffb366;
mod boundary;
mod directory;
mod sets;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Directory,
    Boundary,
    Matrix,
    References,
}
#[derive(Clone, Copy)]
enum Operation {
    Child,
    Rename,
    Markdown,
    Text,
    Revise(Id),
}
struct Editor {
    base: Cursor,
    scope: Id,
    op: Operation,
    field: Entity<TextareaState>,
}
#[derive(Default)]
pub(in crate::desk) struct Room {
    tab: Tab,
    inventory: Option<Environment>,
    load: u64,
    editor: Option<Editor>,
    picker: Option<Option<Id>>,
    opened: Option<(Id, Id, String)>,
    sets: sets::Lens,
    jump: Option<(Id, Option<Id>, bool)>,
}
impl Room {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }
    pub(super) fn home(&mut self) {
        self.tab = Tab::Directory;
        self.picker = None;
        self.opened = None;
        self.sets.trial = None;
    }
    fn select(&mut self, tab: Tab) {
        self.tab = tab;
        self.picker = None;
        self.opened = None;
        self.sets.detail = false;
        if matches!(tab, Tab::References | Tab::Directory) {
            self.sets.trial = None;
        }
        if tab == Tab::Boundary && self.sets.pair.1 == 3 {
            self.sets.pair = (0, 1);
        }
    }
}
impl Workbench {
    pub(in crate::desk) fn refresh_room(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.room.inventory.as_ref().is_some_and(|env| {
            env.cursor == self.shown.view.cursor && env.date == self.shown.view.date
        }) {
            return;
        }
        self.room.inventory = None;
        self.room.opened = None;
        self.room.picker = None;
        self.room.sets.trial = None;
        self.room.load += 1;
        let ticket = self.room.load;
        let desk = self.shown.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { desk.environment() }).await;
            let _ = this.update(cx, |app, cx| {
                if ticket != app.room.load {
                    return;
                }
                match result {
                    Ok(env)
                        if env.cursor == app.shown.view.cursor
                            && env.date == app.shown.view.date =>
                    {
                        if !env.scopes.iter().any(|s| s.id == app.selected_scope) {
                            app.selected_scope = app.shown.scope;
                        }
                        app.room.sets.bind(&env, app.selected_scope);
                        app.room.inventory = Some(env);
                    }
                    Ok(_) => return,
                    Err(e) => app.error = Some(format!("{e:#}")),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(in crate::desk) fn finish_room_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((scope, work, graph)) = self.room.jump.take()
            && scope == self.shown.scope
        {
            if let Some(work) = work {
                self.inspect_visible_work(work, w, cx);
                if graph {
                    self.set_mode(Mode::Graph, w, cx);
                }
            } else {
                self.new_work(w, cx);
            }
        }
    }
    fn open_item(&mut self, id: Id, graph: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .room
            .inventory
            .as_ref()
            .is_some_and(|e| e.items.iter().any(|i| i.id == id && i.inbox))
        {
            self.error = Some("这项工作仍在收件箱，尚未进入日程。".into());
            cx.notify();
            return;
        }
        if self.shown.view.rows.iter().any(|r| r.item.id == id) {
            self.inspect_visible_work(id, w, cx);
            if graph {
                self.set_mode(Mode::Graph, w, cx);
            }
        } else if let Some(item) = self
            .room
            .inventory
            .as_ref()
            .and_then(|e| e.items.iter().find(|i| i.id == id))
        {
            let home = item.home;
            self.room.jump = Some((home, Some(id), graph));
            self.choose_scope(home, Page::Board, w, cx);
        }
    }
    pub(super) fn dismiss_room(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sending {
            return true;
        }
        if self.room.editor.take().is_some() {
            w.focus(&self.focus, cx);
        } else if self.room.picker.take().is_none() && self.room.opened.take().is_none() {
            if self.room.sets.detail {
                self.room.sets.detail = false;
            } else if self.room.tab != Tab::Directory {
                self.room.home();
            } else {
                return false;
            }
        }
        self.error = None;
        cx.notify();
        true
    }
    pub(super) fn toggle_sets(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Scopes && self.room.tab != Tab::Directory {
            self.room.home();
            self.navigate(Page::Board, w, cx);
        } else {
            self.room.select(Tab::Boundary);
            if self.page != Page::Scopes {
                self.navigate(Page::Scopes, w, cx);
            }
            cx.notify();
        }
    }
    pub(super) fn enter_room(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.room.tab == Tab::Directory {
            self.choose_scope(self.selected_scope, Page::Chat, w, cx)
        } else {
            self.scope_key("enter", w, cx)
        }
    }
    pub(super) fn room_step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.room.tab == Tab::Directory {
            self.room.home();
            self.move_scope(by, cx);
        } else if let Some(env) = &self.room.inventory {
            self.room.sets.step(env, self.room.tab, by);
            cx.notify();
        }
    }
    pub(super) fn scope_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        match key {
            "0" => self.room.home(),
            "1" => self.room.select(Tab::Boundary),
            "2" => self.room.select(Tab::Matrix),
            "3" => self.room.select(Tab::References),
            "j" | "k" => self.room_step(if key == "j" { 1 } else { -1 }, cx),
            "r" if self.room.tab != Tab::Directory => {
                self.room.sets = sets::Lens::default();
                if let Some(env) = &self.room.inventory {
                    self.room.sets.bind(env, self.selected_scope);
                }
            }
            "n" if self.room.tab == Tab::Directory => self.edit_object(Operation::Child, w, cx),
            "m" if self.room.tab == Tab::Directory => self.edit_object(Operation::Markdown, w, cx),
            "a" if self.room.tab == Tab::Directory => self.room_add(w, cx),
            "c" => self.choose_scope(self.selected_scope, Page::Chat, w, cx),
            _ if self.room.tab != Tab::Directory => self.query_key(key, w, cx),
            _ => return,
        }
        cx.notify();
    }
    pub(super) fn fit_sets(&mut self, width: f32) {
        if self.page == Page::Scopes
            && self.room.tab == Tab::Boundary
            && (width < 760.
                || self
                    .room
                    .inventory
                    .as_ref()
                    .is_some_and(|e| self.room.sets.dense(e)))
        {
            self.room.select(Tab::Matrix);
        }
    }
    pub(super) fn scopes(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let mut tabs = row()
            .flex_none()
            .flex_wrap()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER));
        for (tab, id, label, icon_kind) in [
            (Tab::Directory, 0, "工作环境", Icon::Scope),
            (Tab::Boundary, 1, "边界图", Icon::Multi),
            (Tab::Matrix, 2, "成员矩阵", Icon::List),
            (Tab::References, 3, "集合引用", Icon::Graph),
        ] {
            let active = self.room.tab == tab;
            let ink = if active { BLUE } else { MUTED };
            let mut b = control(("lens", id as usize))
                .child(icon(icon_kind, ink))
                .text_color(rgb(ink))
                .child(label);
            if active {
                b = b.bg(rgb(SELECT));
            }
            tabs = tabs.child(b.on_click(cx.listener(move |a, _, w, cx| {
                if a.room.editing() {
                    return;
                }
                a.room.select(tab);
                w.focus(&a.focus, cx);
                cx.notify();
            })));
        }
        let mut root = column().flex_1().w_full().bg(rgb(BG)).text_color(rgb(TEXT));
        let Some(env) = &self.room.inventory else {
            return root.child(tabs).child(
                row().p_5().child(caption("正在核对工作区…")).child(
                    outline("load-again")
                        .child("重新读取")
                        .on_click(cx.listener(|a, _, w, cx| {
                            a.error = None;
                            a.refresh_room(w, cx)
                        })),
                ),
            );
        };
        if self.room.tab != Tab::Directory {
            tabs = tabs
                .child(div().flex_1())
                .child(self.trial_control(env, cx))
                .child(
                    control("reset-sets")
                        .child(icon(Icon::Undo, MUTED))
                        .child("复位")
                        .on_click(cx.listener(|a, _, w, cx| a.scope_key("r", w, cx))),
                );
        }
        root = root.child(tabs);
        if self.room.tab != Tab::Directory {
            return root.child(self.query_page(env, width, height, cx));
        }
        if let Some(editor) = &self.room.editor {
            return root.child(self.editor(editor, height, cx));
        }
        root.child(self.directory(env, width, cx))
    }
    fn scope_option(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let scope = &desk.scopes[index];
        let id = scope.id;
        let selected = id == self.selected_scope;
        // The server sends a pre-order traversal. Show only visible parents,
        // capping visual indentation so deeply nested names still fit.
        let mut parent = scope.home;
        let mut indent = 0.;
        for ancestor in desk.scopes[..index].iter().rev() {
            if parent.is_none() || indent >= 90. {
                break;
            }
            if Some(ancestor.id) == parent {
                indent += 18.;
                parent = ancestor.home;
            }
        }
        let mut entry = row()
            .id(("scope-entry", index))
            .h(px(42.))
            .w_full()
            .gap_3()
            .pl(px(12. + indent))
            .pr_2()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(if selected { SELECT } else { PANEL }))
            .hover(move |v| v.bg(rgb(if selected { SELECT } else { HOVER })))
            .child(if scope.home.is_none() {
                icon(Icon::Scope, BLUE)
            } else {
                agenda::scope_dot(desk, id)
            })
            .child(div().flex_1().truncate().child(scope.name.clone()))
            .on_click(cx.listener(move |app, e: &gpui_kit::ClickEvent, w, cx| {
                app.room.home();
                app.selected_scope = id;
                if e.click_count() == 2 {
                    app.choose_scope(id, Page::Chat, w, cx);
                }
                cx.notify();
            }));
        if id == desk.scope {
            entry = entry.child(caption("当前").text_color(rgb(SKY)));
        } else if self.has_draft(id) {
            entry = entry.child(caption("草稿").text_color(rgb(AMBER)));
        } else if scope.project.is_some() {
            entry = entry.child(icon(Icon::Calendar, MUTED));
        }
        div().h(px(46.)).px_3().child(entry)
    }

    fn directory(&self, env: &Environment, width: f32, cx: &mut Context<Self>) -> Div {
        let stacked = width < 800.;
        let choices = uniform_list(
            "scope-options",
            self.shown.scopes.len(),
            cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter(|&i| i < app.shown.scopes.len())
                    .map(|i| app.scope_option(i, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scope_scroll)
        .w_full()
        .flex_1();
        let mut tree = column()
            .bg(rgb(PANEL))
            .border_color(rgb(BORDER))
            .child(
                row()
                    .flex_none()
                    .h(px(56.))
                    .px_5()
                    .child(title("工作范围").text_size(px(16.)))
                    .child(div().flex_1())
                    .child(mono("↑ ↓").text_color(rgb(MUTED)))
                    .child(caption("选择")),
            )
            .child(choices);
        if stacked {
            let height = 58. + 46. * self.shown.scopes.len().min(3) as f32;
            tree = tree.flex_1().max_h(px(height)).border_b_1();
        } else {
            tree = tree
                .flex_none()
                .w(px(if width < 960. { 265. } else { 262. }))
                .border_r_1()
                .child(
                    row()
                        .flex_none()
                        .h(px(56.))
                        .px_5()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .child(mono("Enter").text_color(rgb(SKY)))
                        .child(caption("进入会话"))
                        .child(div().flex_1())
                        .child(mono("Esc").text_color(rgb(MUTED)))
                        .child(caption("返回")),
                );
        }
        let mut page = if stacked {
            column()
        } else {
            row().gap_0().items_stretch().min_h_0()
        };
        page = page.flex_1().child(tree);

        if let Some(scope) = env.scopes.iter().find(|s| s.id == self.selected_scope) {
            page = page.child(self.contents(scope, env, width, stacked, cx));
        } else {
            page = page.child(caption("当前范围已不可见，请重新选择。").p_4());
        }
        page
    }
}
