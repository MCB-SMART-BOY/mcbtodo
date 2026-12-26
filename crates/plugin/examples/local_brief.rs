//! One offline agent with three entry points. See docs/agent-workflow-bridge.md.
use std::io::{self, BufRead, Read, Write};

use mcbtodo_plugin::{
    HostMessage, PROTOCOL_VERSION, PluginMessage, read_host_message, write_plugin_message,
};
use mcbtodo_ports::Scalar;

const CAPABILITY: &str = "local_brief";
const TEXT_LIMIT: usize = 64 * 1024;

// Replace just this function with your own in-process logic. Prefer the first
// open checkbox, then the first nonempty line. Never interpret text as a command.
fn brief(text: &str) -> io::Result<String> {
    let lines = text.lines().map(str::trim).filter(|s| !s.is_empty());
    let first = lines
        .clone()
        .find_map(|line| line.strip_prefix("- [ ] ").map(str::trim))
        .or_else(|| lines.into_iter().next())
        .ok_or_else(|| invalid("empty input"))?;
    if first.chars().any(char::is_control) {
        return Err(invalid("control character in title"));
    }
    let mut chars = first.chars();
    let mut title: String = chars.by_ref().take(60).collect();
    if chars.next().is_some() {
        title.push('…');
    }
    Ok(title)
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn plugin(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let HostMessage::Hello {
        version: PROTOCOL_VERSION,
    } = read_host_message(&mut input)?
    else {
        return Err(invalid("unsupported handshake"));
    };
    write_plugin_message(
        &mut output,
        &PluginMessage::Ready {
            version: PROTOCOL_VERSION,
            capabilities: vec![CAPABILITY.into()],
        },
    )?;
    let HostMessage::Execute {
        id,
        capability,
        inputs,
    } = read_host_message(&mut input)?
    else {
        return Err(invalid("expected execute"));
    };
    if capability != CAPABILITY || inputs.len() != 1 {
        return Err(invalid("unexpected capability or input count"));
    }
    let Some(Scalar::String(text)) = inputs.get("text") else {
        return Err(invalid("expected a text string"));
    };
    write_plugin_message(
        &mut output,
        &PluginMessage::Result {
            id,
            outputs: [("title".into(), Scalar::String(brief(text)?))].into(),
        },
    )
}

fn terminal(mut input: impl BufRead, mut output: impl Write, interactive: bool) -> io::Result<()> {
    if interactive {
        writeln!(output, "提炼标题 · 每次输入一行，/exit 退出")?;
    }
    loop {
        let mut text = String::new();
        let mut limited = input.by_ref().take(TEXT_LIMIT as u64 + 1);
        if interactive {
            write!(output, "原文 > ")?;
            output.flush()?;
            if limited.read_line(&mut text)? == 0 {
                return Ok(());
            }
        } else {
            limited.read_to_string(&mut text)?;
        }
        if text.len() > TEXT_LIMIT {
            return Err(invalid("input exceeds 64 KiB"));
        }
        if !interactive {
            return writeln!(output, "{}", brief(&text)?);
        }
        if text.trim() == "/exit" {
            return Ok(());
        }
        match brief(&text) {
            Ok(title) => writeln!(output, "标题 > {title}")?,
            Err(_) => writeln!(output, "请输入非空文本，避免控制字符。")?,
        }
    }
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (input, output) = (io::stdin().lock(), io::stdout().lock());
    match (args.next(), args.next()) {
        (None, None) => plugin(input, output),
        (Some(mode), None) if mode == "--text" => terminal(input, output, false),
        (Some(mode), None) if mode == "--tui" => terminal(input, output, true),
        _ => Err(invalid("usage: local_brief [--text | --tui]")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_plugin::{read_plugin_message, write_host_message};

    const NOTE: &str = "会议\n- [x] 整理记录\n- [ ] 校对报告\n- [ ] 发邮件\n";

    fn exchange(version: u16, capability: &str, value: Scalar) -> (io::Result<()>, Vec<u8>) {
        let mut wire = Vec::new();
        write_host_message(&mut wire, &HostMessage::Hello { version }).unwrap();
        write_host_message(
            &mut wire,
            &HostMessage::Execute {
                id: 42,
                capability: capability.into(),
                inputs: [("text".into(), value)].into(),
            },
        )
        .unwrap();
        let mut reply = Vec::new();
        (plugin(wire.as_slice(), &mut reply), reply)
    }

    #[test]
    fn same_title_in_chat_and_approved_plugin_contract() {
        let mut plain = Vec::new();
        terminal(NOTE.as_bytes(), &mut plain, false).unwrap();
        assert_eq!(plain, "校对报告\n".as_bytes());

        let (result, bytes) = exchange(PROTOCOL_VERSION, CAPABILITY, Scalar::String(NOTE.into()));
        result.unwrap();
        let mut reply = bytes.as_slice();
        assert_eq!(
            read_plugin_message(&mut reply).unwrap(),
            PluginMessage::Ready {
                version: PROTOCOL_VERSION,
                capabilities: vec![CAPABILITY.into()]
            }
        );
        assert_eq!(
            read_plugin_message(&mut reply).unwrap(),
            PluginMessage::Result {
                id: 42,
                outputs: [("title".into(), Scalar::String("校对报告".into()))].into()
            }
        );
        assert!(reply.is_empty());
    }

    #[test]
    fn invalid_requests_never_emit_results() {
        let (error, reply) = exchange(0, CAPABILITY, Scalar::String(NOTE.into()));
        assert!(error.is_err() && reply.is_empty());
        for (name, input) in [
            ("other", Scalar::String(NOTE.into())),
            (CAPABILITY, Scalar::Boolean(true)),
            (CAPABILITY, Scalar::String(" ".into())),
        ] {
            let (error, bytes) = exchange(PROTOCOL_VERSION, name, input);
            assert!(error.is_err());
            let mut reply = bytes.as_slice();
            assert!(matches!(
                read_plugin_message(&mut reply),
                Ok(PluginMessage::Ready { .. })
            ));
            assert!(reply.is_empty());
        }
    }

    #[test]
    fn interactive_prompts_are_separate_from_text_mode() {
        let mut out = Vec::new();
        terminal("- [ ] 读书\n散步\n/exit\n多余\n".as_bytes(), &mut out, true).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("标题 > 读书") && out.contains("标题 > 散步"));
        assert!(!out.contains("多余"));
        assert!(brief("\x1b[0m").is_err());
        assert_eq!(
            brief(&"书".repeat(61)).unwrap(),
            format!("{}…", "书".repeat(60))
        );
        assert!(terminal("a".repeat(TEXT_LIMIT + 1).as_bytes(), io::sink(), false).is_err());
    }
}
