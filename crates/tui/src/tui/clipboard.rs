//! Only direct user gestures may request clipboard writes. Delimiters and
//! text are separated so the terminal never interprets pasted control bytes.
use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{IsTerminal, Write};

fn write_text(out: &mut impl Write, text: &str) -> Result<()> {
    ensure!(!text.is_empty(), "没有可复制的文字");
    write!(out, "\x1b]52;c;{}\x07", STANDARD.encode(text.as_bytes()))?;
    out.flush()?;
    Ok(())
}
pub(crate) fn copy_text(text: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    ensure!(
        !cfg!(test) && out.is_terminal(),
        "终端不支持复制，请手动选择正文"
    );
    write_text(&mut out, text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_protocol_keeps_untrusted_text_in_the_payload() {
        let text = "调期至 09:30\n\x07\x1b[2J";
        let mut out = Vec::new();
        write_text(&mut out, text).unwrap();
        let request = String::from_utf8(out).unwrap();
        let payload = request
            .strip_prefix("\x1b]52;c;")
            .unwrap()
            .strip_suffix('\x07')
            .unwrap();
        assert!(!payload.contains(char::is_control));
        assert_eq!(STANDARD.decode(payload).unwrap(), text.as_bytes());
    }
}
