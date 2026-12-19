//! Shared desktop presentation for daily lists and plan differences.
use gpui_kit::{Div, FontWeight, ParentElement as _, Rgba, Styled as _, div, px};
use mcbtodo_domain::{Edit, planning::PlanRow};
pub(crate) const BG: u32 = 0x1a1b26;
pub(crate) const PANEL: u32 = 0x1e2130;
pub(crate) const CARD: u32 = 0x24283b;
pub(crate) const BORDER: u32 = 0x343950;
pub(crate) const TEXT: u32 = 0xe5ebfc;
pub(crate) const HOVER: u32 = 0x30354c;
pub(crate) const MINT: u32 = 0x9ece6a;
pub(crate) const AMBER: u32 = 0xe0af68;
pub(crate) const SKY: u32 = 0x92beff;
pub(crate) const BLUE: u32 = 0x7aa2f7;
pub(crate) const MUTED: u32 = 0x98a5c5;
pub(crate) const RED: u32 = 0xf7768e;
pub(crate) const SELECT: u32 = 0x293654;
pub(crate) const RULE: u32 = 0x2d3246;
pub(crate) const VIOLET: u32 = 0xbb9af7;
pub(crate) const WEEK: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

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
