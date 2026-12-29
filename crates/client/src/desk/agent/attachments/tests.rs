use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

fn png_sample() -> Vec<u8> {
    let mut buf = Vec::new();
    let mut e = png::Encoder::new(&mut buf, 3, 2);
    e.set_color(png::ColorType::Rgb);
    e.add_text_chunk("Title".into(), "private title".into())
        .unwrap();
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[180; 18]).unwrap();
    w.finish().unwrap();
    buf
}

#[test]
fn strip_image_metadata_while_preserving_pixels_and_avoiding_implicit_references() {
    let raw = png_sample();
    let image = TurnAttachment::png(&raw).unwrap();
    let data = image.as_png().unwrap();
    assert!(!data.windows(7).any(|w| w == b"private"));
    let mut r = png::Decoder::new(std::io::Cursor::new(data))
        .read_info()
        .unwrap();
    let mut pixels = [0_u8; 18];
    r.next_frame(&mut pixels).unwrap();
    assert_eq!(pixels, [180; 18]);
    assert_eq!(image.dimensions(), Some((3, 2)));
    for bytes in [&raw[..10], &raw[..raw.len() - 5], b"<svg/>"] {
        assert!(TurnAttachment::png(bytes).is_err());
    }
    let mut bad = raw.clone();
    bad[17] = 0xff;
    assert!(TurnAttachment::png(&bad).is_err());
}

#[test]
fn plain_text_is_literal_bounded_and_non_loggable() {
    for v in [
        "secret/host",
        r"C:\private",
        "\n",
        ".env",
        "..",
        "x\u{202e}png",
    ] {
        assert!(TurnAttachment::text(v, "a").is_err());
    }
    for v in ["", "\0", &"q".repeat(48 * 1024 + 1)] {
        assert!(TurnAttachment::text("note.txt", v).is_err());
    }
    let text = TurnAttachment::text("字幕.txt", "/done\n原文").unwrap();
    assert!(!format!("{text:?}").contains("原文"));
    let msg = with_files("校对", std::slice::from_ref(&text)).unwrap();
    assert!(msg.starts_with("校对") && msg.contains("/done\\n原文"));
    assert!(!summary(std::slice::from_ref(&text)).contains("字幕"));
    assert!(validate_parts(&vec![text.clone(); 5], false).is_err());
    let max = TurnAttachment::text("a.txt", &"a".repeat(48 * 1024)).unwrap();
    assert!(validate_parts(&[text, max], false).is_err());
}

#[test]
fn no_image_downgrade_and_both_transports_send_only_the_reencoded_data() {
    let picture = TurnAttachment::png(&png_sample()).unwrap();
    let data = STANDARD.encode(picture.as_png().unwrap());
    let media = [picture];
    assert!(validate_parts(&media, false).is_err());
    assert!(
        blocks("请校对", &media, Wire::Acp { image: false })
            .unwrap_err()
            .is::<ImageUnsupported>()
    );
    let acp = blocks("请校对", &media, Wire::Acp { image: true }).unwrap();
    assert_eq!(acp[0]["text"], "请校对");
    assert_eq!(
        acp[1],
        serde_json::json!({"type":"image","mimeType":"image/png","data":data})
    );
    let codex = blocks("请校对", &media, Wire::Codex).unwrap();
    assert_eq!(codex[1]["url"], format!("data:image/png;base64,{data}"));
    assert!(!summary(&media).contains(&data));
    assert_eq!(
        blocks("原问题", &[], Wire::Codex).unwrap(),
        vec![serde_json::json!({"type":"text","text":"原问题"})]
    );
}
