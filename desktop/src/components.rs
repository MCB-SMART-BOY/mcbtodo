//! Shared desktop presentation for daily lists and plan differences.
pub(crate) use crate::appearance::colors;
use gpui_kit::{
    Div, ElementId, FontWeight, InteractiveElement as _, ParentElement as _, Rgba, Stateful,
    Styled as _, div, px, rgb,
};
use mcbtodo_client::model::{Edit, planning::PlanRow};
pub(crate) const HEADER_HEIGHT: f32 = 46.;

/// The mark is the same path at every window width. Only the word may collapse.
pub(crate) fn brand(word: bool) -> Div {
    use gpui_kit::{PathBuilder, canvas, point};
    let mark = canvas(
        |_, _, _| {},
        |bounds, _, window, _| {
            let pt = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut path = PathBuilder::stroke(px(3.));
            path.move_to(pt(2., 7.));
            path.line_to(pt(8., 13.));
            path.line_to(pt(18., 3.));
            path.move_to(pt(11., 19.));
            path.line_to(pt(22., 19.));
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(colors().blue));
            }
        },
    )
    .size(px(24.));
    let badge = row().gap_1p5().flex_none().child(mark);
    if word {
        badge.child(
            mono("mcbtodo")
                .text_size(px(17.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(colors().text)),
        )
    } else {
        badge
    }
}
pub(crate) const WEEK: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

/// The setup and both workspaces inherit the same type scale and surfaces.
pub(crate) fn window_content() -> Div {
    column()
        .size_full()
        .bg(rgb(colors().bg))
        .text_color(rgb(colors().text))
        .font_family("Noto Sans CJK SC")
        .text_size(px(14.))
}
pub(crate) fn dialog(width: f32) -> Div {
    column()
        .rounded_xl()
        .shadow_lg()
        .border_1()
        .border_color(rgb(colors().border))
        .bg(rgb(colors().panel))
        .w(px((width - 24.).min(630.)))
}

pub(crate) fn clickable(id: impl Into<ElementId>) -> Stateful<Div> {
    row()
        .id(id)
        .h(px(32.))
        .flex_none()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
}

pub(crate) fn caption(label: impl Into<String>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(colors().muted))
        .child(label.into())
}

pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<String>) -> Stateful<Div> {
    clickable(id)
        .px_3()
        .bg(rgb(colors().card))
        .border_1()
        .border_color(rgb(colors().border))
        .hover(|s| s.border_color(rgb(colors().sky)))
        .child(label.into())
}

pub(crate) fn primary(button: Stateful<Div>) -> Stateful<Div> {
    button
        .bg(rgb(colors().blue))
        .text_color(rgb(colors().bg))
        .border_color(rgb(colors().blue))
        .font_weight(FontWeight::SEMIBOLD)
}

pub(crate) fn control(id: impl Into<ElementId>) -> Stateful<Div> {
    clickable(id)
        .px_2()
        .gap_1p5()
        .text_color(rgb(colors().subtle))
        .hover(|s| s.bg(rgb(colors().hover)).text_color(rgb(colors().text)))
}
pub(crate) fn outline(id: impl Into<ElementId>) -> Stateful<Div> {
    control(id).border_1().border_color(rgb(colors().border))
}

pub(crate) fn row() -> Div {
    div().flex().items_center().gap_2()
}
pub(crate) fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub(crate) fn title(label: impl Into<String>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(19.))
        .truncate()
        .child(label.into())
}
pub(crate) fn mono(label: impl Into<String>) -> Div {
    div()
        .font_family("Maple Mono NF CN")
        .text_size(px(13.))
        .truncate()
        .child(label.into())
}
pub(crate) fn chip(label: impl Into<String>, color: Rgba) -> Div {
    let mut tint = color;
    tint.a = 0.1;
    div()
        .flex_none()
        .bg(tint)
        .px_2()
        .py_0p5()
        .rounded_md()
        .text_color(color)
        .text_size(px(12.))
        .child(label.into())
}
pub(crate) fn action_label(edit: &Edit) -> &'static str {
    match edit {
        Edit::Create { .. } => "新建工作",
        Edit::Schedule {
            replace: Some(_), ..
        } => "移动",
        Edit::Schedule { .. } => "新增时段",
        Edit::Unschedule { .. } => "取消时段",
        Edit::Rename { .. } => "改标题",
        Edit::Due { .. } => "改截止",
        Edit::Dependency { add: true, .. } => "添加前置",
        Edit::Dependency { add: false, .. } => "解除前置",
        _ => "变更",
    }
}

pub(crate) fn changes(r: &PlanRow, undo: bool) -> (&str, &str) {
    if undo && r.selected {
        (&r.after, &r.before)
    } else {
        (&r.before, &r.after)
    }
}
