//! Selectable agent replies. The transcript and its copy action keep the source.
use crate::appearance::{Colors, DARK, colors};
use gpui_kit::{
    ElementId, FontWeight, ImageCacheError, ImageSource, Overflow, SharedUri, StyleRefinement,
    Styled as _,
    base::text::{MarkdownExtensions, TextView, TextViewStyle},
    px, rems, rgb,
};
use std::sync::Arc;

fn markdown() -> MarkdownExtensions {
    MarkdownExtensions::default().raw_html(false)
}

// Agent text does not grant permission to fetch a URL or read a local file.
// A failed resolver lets GPUI show the image's alternative text immediately.
fn image_placeholder(_: &SharedUri) -> ImageSource {
    ImageSource::Custom(Arc::new(|_, _| {
        Some(Err(ImageCacheError::Asset("未加载外部图片".into())))
    }))
}

fn style(palette: &Colors) -> TextViewStyle {
    // Very wide tables scroll within the bubble. Prose and code wrap normally.
    let mut table = StyleRefinement::default().bg(rgb(palette.bg)).rounded_md();
    table.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::default()
        .with_dark(std::ptr::eq(palette, &DARK))
        .with_foreground(rgb(palette.text).into())
        .with_muted_foreground(rgb(palette.muted).into())
        .with_link(rgb(palette.blue).into())
        .with_border(rgb(palette.border).into())
        .with_selection(rgb(palette.blue).opacity(0.25).into())
        .with_paragraph_gap(rems(0.5))
        .with_heading(|level| {
            StyleRefinement::default()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(match level {
                    1 => 19.,
                    2 => 17.,
                    _ => 15.,
                }))
        })
        .with_code_background(rgb(palette.card).into())
        .with_code_block(
            StyleRefinement::default()
                .rounded_md()
                .font_family("Maple Mono NF CN")
                .text_size(px(13.)),
        )
        .with_inline_code_style(
            StyleRefinement::default()
                .font_family("Maple Mono NF CN")
                .text_size(px(14.))
                .bg(rgb(palette.card))
                .px(px(3.))
                .rounded_sm(),
        )
        .with_table(table)
}

pub(super) fn render(id: impl Into<ElementId>, text: &str) -> TextView {
    // A stable message ID lets TextView parse appended chunks incrementally.
    TextView::markdown(id, text.to_owned())
        .markdown_extensions(markdown())
        .image_source(image_placeholder)
        .link(|_, _| None)
        .style(style(colors()))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .text_size(px(15.))
        .line_height(px(24.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::LIGHT;
    use gpui_kit::base::text::editor_host::{BlockNode, parse_markdown};

    fn parse(text: &str) -> Vec<BlockNode> {
        parse_markdown(text, Arc::new(markdown())).unwrap()
    }

    #[test]
    fn chinese_reply_uses_inline_code_and_emphasis_without_delimiters() {
        let blocks = parse("当前工作目录 `/work` 是**空的**。");
        let [BlockNode::Paragraph(p)] = blocks.as_slice() else {
            panic!("expected one reply paragraph")
        };
        let body: String = p.children().iter().map(|run| run.text()).collect();
        assert_eq!(body, "当前工作目录 /work 是空的。");
        let marks = p.children().iter().flat_map(|run| {
            run.mark_runs()
                .iter()
                .map(|(range, mark)| (&run.text()[range.clone()], mark))
        });
        assert!(marks.clone().any(|(s, mark)| s == "/work" && mark.code));
        assert!(marks.into_iter().any(|(s, mark)| s == "空的" && mark.bold));
    }

    #[test]
    fn streaming_fence_keeps_code_literal_before_and_after_closing() {
        for closing in ["", "\n```"] {
            let blocks = parse(&format!("- 待办\n- 复盘\n\n```sh\necho '**ok**'{closing}"));
            let [BlockNode::List { children, .. }, BlockNode::CodeBlock(code)] = blocks.as_slice()
            else {
                panic!("expected a list and fenced block")
            };
            assert_eq!(children.len(), 2);
            assert_eq!(code.code().as_str(), "echo '**ok**'");
        }
    }

    #[test]
    fn replies_cannot_embed_html_or_request_image_resources() {
        let html = "<img src='file:///preview.png'>";
        let blocks = parse(html);
        let [BlockNode::Paragraph(p)] = blocks.as_slice() else {
            panic!("HTML should remain readable as text")
        };
        assert_eq!(
            p.children()
                .iter()
                .map(|run| run.text())
                .collect::<String>(),
            html
        );
        for url in [
            "https://example.org/icon",
            "file:///preview.png",
            "data:image/png;base64,x",
        ] {
            assert!(matches!(
                image_placeholder(&url.into()),
                ImageSource::Custom(_)
            ));
        }
    }

    #[test]
    fn code_and_text_follow_the_desktop_appearance() {
        for palette in [&LIGHT, &DARK] {
            let style = style(palette);
            assert_eq!(style.foreground(), rgb(palette.text).into());
            assert_eq!(style.code_background(), rgb(palette.card).into());
            assert_eq!(style.table().overflow.x, Some(Overflow::Scroll));
        }
    }
}
