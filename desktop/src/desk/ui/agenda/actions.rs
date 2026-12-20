//! Context click, the ellipsis and direct row controls all use the command
//! palette's operations. Merely opening a menu never changes the target.
use super::*;
use gpui_kit::{
    Anchor, WeakEntity,
    component::{
        IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    },
};
use mcbtodo_client::model::workspace::Cursor;

#[derive(Clone)]
pub(super) struct RowTarget {
    id: Id,
    scope: Id,
    cursor: Cursor,
    day: chrono::NaiveDate,
    mode: Mode,
}

impl RowTarget {
    pub(super) fn new(app: &Workbench, id: Id) -> Self {
        Self {
            id,
            scope: app.shown.scope,
            cursor: app.shown.view.cursor.clone(),
            day: app.shown.view.date,
            mode: app.nav.mode,
        }
    }
    fn current(&self, app: &Workbench) -> bool {
        app.shown.scope == self.scope
            && self.mode == app.nav.mode
            && self.day == app.shown.view.date
            && self.cursor == app.shown.view.cursor
    }
    pub(super) fn apply(
        &self,
        app: &mut Workbench,
        action: Task,
        w: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        if !app.row_controls() {
            return;
        }
        let target = app.shown.view.rows.iter().find(|r| r.item.id == self.id);
        if !self.current(app) || target.is_none() || !app.enabled_for(action, target) {
            app.notice = Some("工作已变化，请重新选择操作。".into());
            cx.notify();
            return;
        }
        if matches!(action, Task::Graph | Task::Canvas | Task::Details) {
            app.remember();
        }
        app.select(self.id, cx);
        app.perform(action, w, cx);
    }
    fn menu(
        &self,
        mut menu: PopupMenu,
        owner: &WeakEntity<Workbench>,
        cx: &Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(view) = owner.upgrade() else {
            return menu;
        };
        let app = view.read(cx);
        let Some(item) = app.shown.view.rows.iter().find(|r| r.item.id == self.id) else {
            return menu;
        };
        if !self.current(app) || !app.row_controls() {
            return menu;
        }
        menu = menu
            .min_w(px(218.))
            .max_w(px(260.))
            .action_context(app.focus.clone());
        let title = item.item.title.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| caption(title.clone()).truncate().max_w(px(188.)))
                .disabled(true),
        );
        let mut editing = false;
        for action in [
            Task::Rename,
            Task::Schedule,
            Task::Due,
            Task::Unschedule,
            Task::Done,
            Task::Details,
            Task::Graph,
            Task::Canvas,
        ] {
            if !app.enabled_for(action, Some(item)) {
                continue;
            }
            if action == Task::Details && editing {
                menu = menu.separator();
            }
            editing = true;
            let target = self.clone();
            let owner = owner.clone();
            let (label, shortcut, _, symbol) = action.info();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    row()
                        .min_w(px(184.))
                        .h(px(30.))
                        .child(icon(symbol, colors().muted))
                        .child(label)
                        .child(div().flex_1())
                        .child(caption(shortcut))
                })
                .on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |app, cx| target.apply(app, action, w, cx));
                }),
            );
        }
        menu
    }
}

impl Workbench {
    pub(super) fn row_controls(&self) -> bool {
        self.page == Page::Board
            && self.palette.is_none()
            && !self.scope_picker
            && !self.nav.finding
            && !self.shown.confirm
            && self.enabled_for(Task::Details, None)
    }
    pub(super) fn row_menu(
        &self,
        line: Stateful<Div>,
        target: RowTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.row_controls() {
            return line.into_any_element();
        }
        let target_id = target.id;
        let popup = {
            let owner = cx.weak_entity();
            move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
                target.menu(menu, &owner, cx)
            }
        };
        let more = Button::new("work-options")
            .icon(IconName::Ellipsis)
            .small()
            .ghost()
            .tab_stop(false)
            .tooltip("更多操作 · 也可右键点击工作")
            .dropdown_menu(popup.clone())
            .anchor(Anchor::TopRight);
        // Reserve the hit target on every row. Only the selected or hovered
        // item needs the visible affordance and columns must never shift.
        let visible = self.shown.focus == Some(target_id);
        let accessory = div().flex_none().child(more);
        let accessory = if visible {
            accessory
        } else {
            accessory
                .invisible()
                .group_hover("work-row", |s| s.visible())
        };
        line.group("work-row")
            .child(accessory)
            .context_menu(popup)
            .into_any_element()
    }
    pub(super) fn row_shortcut(
        &self,
        content: Div,
        target: &RowTarget,
        action: Task,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = target.clone();
        let hint = action.hint(&self.shown);
        content
            .id(action.info().0)
            .cursor_pointer()
            .aria_label(action.info().0)
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
            })
            .hover(|s| s.text_color(rgb(colors().blue)).bg(rgb(colors().hover)))
            .on_click(
                cx.listener(move |app, event: &gpui_kit::ClickEvent, w, cx| {
                    if event.modifiers().control || event.modifiers().shift {
                        return;
                    }
                    cx.stop_propagation();
                    // A fast first receipt can place a different item under
                    // the pointer before GPUI dispatches the second click.
                    if action == Task::Done && event.click_count() > 1 {
                        return;
                    }
                    target.apply(app, action, w, cx);
                }),
            )
    }
}
