//! A window-local destination, kept separate from workspace navigation and history.
use super::chat::{composer::agent_label, rule, section};
use super::*;
use crate::{
    Appearance,
    appearance::{Colors, DARK, LIGHT, layers::Level, preferences_error},
};
use gpui_kit::{component::switch::Switch, prelude::FluentBuilder as _};
mod access;
mod chat_options;
mod connections;
mod search;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Appearance,
    Chat,
    Models,
    Privacy,
    Keys,
}

impl Tab {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Chat,
        Self::Models,
        Self::Privacy,
        Self::Keys,
    ];
    fn item(self) -> (&'static str, Icon) {
        match self {
            Self::Appearance => ("外观", Icon::Contrast),
            Self::Chat => ("会话", Icon::Chat),
            Self::Models => ("模型与连接", Icon::Model),
            Self::Privacy => ("能力与权限", Icon::Lock),
            Self::Keys => ("快捷键", Icon::Command),
        }
    }
}

pub(in crate::desk) struct Settings {
    tab: Tab,
    access: access::AccessPage,
    scroll: ScrollHandle,
    level: Option<Level>,
    query: Option<search::Query>,
    connections: Option<connections::ModelSettings>,
}

impl Settings {
    fn new(tab: Tab) -> Self {
        Self {
            tab,
            access: Default::default(),
            scroll: ScrollHandle::new(),
            level: None,
            query: None,
            connections: None,
        }
    }
}

impl Workbench {
    pub(in crate::desk) fn open_preferences(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending
            || self.shown.confirm
            || self.form.is_some()
            || self.room.editing()
            || self.nav.shift.is_some()
        {
            self.notice = Some("请先结束当前操作再打开设置。".into());
            cx.notify();
            return;
        }
        self.close_chat_popovers(w);
        Appearance::reload(w, cx);
        self.preference_layers.reload();
        self.select_settings(Tab::Appearance, w, cx);
    }

    fn select_settings(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let settings = self.settings.get_or_insert_with(|| Settings::new(tab));
        settings.tab = tab;
        settings.scroll = ScrollHandle::new();
        settings.query = None;
        self.load_connections_if_needed(w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(in crate::desk) fn load_connections_if_needed(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.offline.is_none()
            && self
                .settings
                .as_ref()
                .is_some_and(|s| s.tab == Tab::Models && s.connections.is_none())
        {
            self.open_agent_settings(w, cx);
        }
    }

    fn close_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending || self.settings.take().is_none() {
            return;
        }
        if self.page == Page::Chat {
            if let Some(entry) = &self.chat_rename {
                entry.update(cx, |s, cx| s.focus(w, cx));
            } else {
                self.input.update(cx, |s, cx| s.focus(w, cx));
            }
        } else if self.nav.finding {
            self.search.update(cx, |s, cx| s.focus(w, cx));
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn settings_view(
        &self,
        settings: &Settings,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let narrow = width < 730.;
        let short = height < 630. || (settings.tab == Tab::Models && height < 780.);
        let destination = match self.page {
            Page::Chat => "返回会话",
            Page::Board => "返回工作台",
            Page::Review => "返回审阅",
            Page::Scopes if self.room.is_journal() => "返回手账",
            Page::Scopes => "返回工作环境",
        };
        let bar = row()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .px(px(if width < 720. { 10. } else { 17. }))
            .bg(rgb(colors().panel))
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(brand(width >= 950.))
            .child(div().mx_2().w(px(1.)).h(px(17.)).bg(rgb(colors().border)))
            .child(
                control("settings-back")
                    .child(icon(Icon::Left, colors().subtle))
                    .child(destination)
                    .on_click(cx.listener(|app, _, w, cx| app.close_settings(w, cx))),
            )
            .child(div().flex_1())
            .child(self.settings_search(settings, width, cx))
            .when(width >= 800., |b| b.child(caption("Esc 返回").ml_3()));
        let mut nav = column()
            .id("settings-tabs")
            .flex_none()
            .w(px(if narrow { 64. } else { 215. }))
            .h_full()
            .px_3()
            .py_4()
            .overflow_y_scroll()
            .gap_1()
            .bg(rgb(colors().panel))
            .border_r_1()
            .border_color(rgb(colors().border))
            .when(!narrow, |n| n.child(title("设置").px_2().mb_3()));
        for tab in Tab::ALL {
            let selected = tab == settings.tab && settings.query.is_none();
            let (label, kind) = tab.item();
            let ink = if selected {
                colors().blue
            } else {
                colors().muted
            };
            nav = nav.child(
                control(label)
                    .h(px(38.))
                    .gap_2()
                    .when(!narrow, |c| c.justify_start().px_3())
                    .when(selected, |c| {
                        c.bg(rgb(colors().select))
                            .text_color(rgb(colors().text))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(icon(kind, ink))
                    .when(!narrow, |c| c.child(label))
                    .aria_label(label)
                    .when(narrow, |c| {
                        c.tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx)
                        })
                    })
                    .on_click(cx.listener(move |app, _, w, cx| app.select_settings(tab, w, cx))),
            );
        }
        let tab = settings.tab;
        let mut main = column()
            .size_full()
            .max_w(px(744.))
            .pt(px(if short { 6. } else { 22. }))
            .pb_3();
        if self.offline.is_some() {
            main = main.child(self.connection_banner(cx));
        }
        if let Some(error) = preferences_error() {
            main = main.child(
                row()
                    .px_4()
                    .gap_2()
                    .flex_none()
                    .child(caption(error).flex_1().text_color(rgb(colors().red)))
                    .child(button("refresh-device", "重新载入").on_click(cx.listener(
                        |app, _, w, cx| {
                            Appearance::reload(w, cx);
                            app.preference_layers.reload();
                            cx.notify();
                        },
                    ))),
            );
        }
        if let Some(query) = &settings.query {
            main = main.child(self.search_results(query, cx));
        } else if tab == Tab::Models
            && let Some(form) = &settings.connections
        {
            main = main.child(self.model_settings(form, short, cx));
        } else {
            let (label, _) = tab.item();
            let heading = row()
                .h(px(if short { 46. } else { 57. }))
                .px_4()
                .flex_none()
                .child(title(label).text_size(px(23.)));
            let content = match tab {
                Tab::Appearance => vec![themes(cx)],
                Tab::Chat => vec![self.chat_settings(narrow, settings.level, cx)],
                Tab::Privacy => self.privacy(narrow, cx),
                Tab::Keys => vec![shortcuts(narrow, self.chat_options.ctrl_enter)],
                Tab::Models => vec![column().child(caption("工作区重新连接后会自动检测模型。"))],
            };
            main = main.child(heading).child(
                column()
                    .id(("settings-page", tab as usize))
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .track_scroll(&settings.scroll)
                    .children(content.into_iter().map(|section| section.flex_none())),
            );
        }
        window_content()
            .key_context("DailySettings")
            .track_focus(&self.focus)
            .capture_action(cx.listener(|app, _: &Reconnect, w, cx| app.reconnect(w, cx)))
            .capture_action(cx.listener(|_, _: &ChangeAppearance, w, cx| {
                Appearance::cycle(w, cx);
                cx.notify();
            }))
            .capture_action(cx.listener(|app, _: &Find, w, cx| {
                cx.stop_propagation();
                app.start_search(w, cx);
            }))
            .capture_action(cx.listener(|app, _: &PickPrev, _, cx| app.search_step(-1, cx)))
            .capture_action(cx.listener(|app, _: &PickNext, _, cx| app.search_step(1, cx)))
            .capture_action(cx.listener(|app, _: &Back, w, cx| {
                cx.stop_propagation();
                if app.settings.as_ref().is_some_and(|s| s.query.is_some()) {
                    app.end_search(w, cx)
                } else {
                    app.close_settings(w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &Exit, w, cx| {
                if app.can_close(cx) {
                    w.remove_window()
                }
            }))
            .child(bar)
            .child(
                row().gap_0().flex_1().min_h_0().child(nav).child(
                    column()
                        .h_full()
                        .items_center()
                        .flex_1()
                        .px(px(if narrow { 0. } else { 18. }))
                        .child(main),
                ),
            )
    }
}

// A miniature workspace uses the same palette as the window it previews.
fn sample(c: &Colors) -> Div {
    let line = |color| div().rounded_sm().bg(rgb(color)).h(px(7.));
    row()
        .flex_1()
        .gap_0()
        .h_full()
        .min_w_0()
        .items_start()
        .bg(rgb(c.bg))
        .child(
            column()
                .w_1_4()
                .h_full()
                .bg(rgb(c.panel))
                .gap_2()
                .p_1()
                .child(line(c.select).mt_2())
                .child(line(c.border))
                .child(line(c.rule)),
        )
        .child(
            column()
                .flex_1()
                .h_full()
                .justify_center()
                .px_2()
                .gap_2()
                .child(line(c.select).h(px(12.)).w_2_3().self_end())
                .child(
                    line(c.card)
                        .border_1()
                        .border_color(rgb(c.border))
                        .h(px(19.))
                        .w_5_6(),
                )
                .child(line(c.rule).mt_1()),
        )
}

fn themes(cx: &mut Context<Workbench>) -> Div {
    let mut items = row().gap_3().flex_none();
    for theme in [Appearance::System, Appearance::Light, Appearance::Dark] {
        let selected = theme == Appearance::preference();
        let mut preview = row()
            .w_full()
            .h(px(92.))
            .gap_0()
            .rounded_md()
            .overflow_hidden();
        if theme != Appearance::Dark {
            preview = preview.child(sample(&LIGHT));
        }
        if theme != Appearance::Light {
            preview = preview.child(sample(&DARK));
        }
        items = items.child(
            column()
                .id(theme.name())
                .gap_2()
                .flex_1()
                .cursor_pointer()
                .items_center()
                .child(
                    div()
                        .rounded_lg()
                        .w_full()
                        .p(px(3.))
                        .border_2()
                        .border_color(rgb(if selected {
                            colors().blue
                        } else {
                            colors().border
                        }))
                        .hover(|s| s.border_color(rgb(colors().sky)))
                        .child(preview),
                )
                .child(
                    row()
                        .gap_1()
                        .text_size(px(13.))
                        .child(theme.name())
                        .children(selected.then(|| icon(Icon::Check, colors().blue))),
                )
                .on_click(cx.listener(move |_, _, w, cx| {
                    let _ = theme.choose(w, cx);
                    cx.notify();
                })),
        );
    }
    column()
        .gap_3()
        .child(section("主题"))
        .child(items)
        .child(rule())
        .child(
            row()
                .child(caption("切换浅色和深色"))
                .child(div().flex_1())
                .child(chrome::key("Ctrl Shift T")),
        )
}

fn shortcuts(narrow: bool, ctrl_enter: bool) -> Div {
    let send = if ctrl_enter { "Ctrl Enter" } else { "Enter" };
    let mut page = column().gap_1();
    for &(label, key) in [("设置内搜索", "Ctrl F"), ("会话发送消息", send)]
        .iter()
        .chain(palette::GUIDE)
    {
        page = page.child(
            row()
                .py_1()
                .when(narrow, |r| r.flex_col().items_start().gap_1())
                .child(div().flex_1().child(label))
                .child(chrome::key(key)),
        );
    }
    page
}
