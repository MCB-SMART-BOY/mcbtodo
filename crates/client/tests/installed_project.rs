//! Test the installed clients with a local model, a synthetic project and
//! no inherited account material. CI requests each available client separately.
#![cfg(all(target_os = "linux", feature = "host", feature = "native-agent"))]

#[path = "question_delivery/local.rs"]
mod local;
#[path = "question_delivery/project.rs"]
mod project;

use anyhow::{Result, ensure};
use project::{ANSWER, MARKER, WORK};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

fn reply(mut socket: TcpStream) -> Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(&socket).take(4 << 20);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        ensure!(headers.len() < 16384 && reader.read_line(&mut headers)? != 0);
    }
    if headers.starts_with("GET ") {
        let models = r#"{"data":[{"id":"gpt-5"}]}"#;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{models}",
            models.len()
        )?;
        return Ok(());
    }
    let size: usize = headers
        .lines()
        .find_map(|s| {
            s.to_ascii_lowercase()
                .strip_prefix("content-length:")?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0);
    ensure!((1..=4 << 20).contains(&size));
    let mut body = vec![0; size];
    reader.read_exact(&mut body)?;
    let input: Value = serde_json::from_slice(&body)?;
    let answer = if input.to_string().contains(WORK) {
        "received-work"
    } else if input.to_string().contains(MARKER) {
        ANSWER
    } else {
        "no-project-rule"
    };
    let codex = headers.starts_with("POST /v1/responses ");
    ensure!(codex || headers.starts_with("POST /v1/chat/completions "));
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )?;
    if codex {
        let message = |text: &str| json!({"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":text}]});
        let response = json!({"id":"resp_1"});
        for event in [
            json!({"type":"response.created","response":response}),
            json!({"type":"response.output_item.added","item":message("")}),
            json!({"type":"response.output_text.delta","delta":answer}),
            json!({"type":"response.output_item.done","item":message(answer)}),
            json!({"type":"response.completed","response":response}),
        ] {
            writeln!(
                socket,
                "event: {}\ndata: {event}\n",
                event["type"].as_str().unwrap()
            )?;
        }
    } else {
        for (delta, stop) in [
            (json!({"role":"assistant"}), None),
            (json!({"content":answer}), None),
            (json!({}), Some("stop")),
        ] {
            let event = json!({"id":"chatcmpl_1","object":"chat.completion.chunk","model":input["model"],"created":1797657600,"choices":[{"index":0,"delta":delta,"finish_reason":stop}]});
            writeln!(socket, "data: {event}\n")?;
        }
        writeln!(socket, "data: [DONE]\n")?;
    }
    Ok(())
}

fn configure(name: &str, home: &Path, project: &Path) -> Result<(PathBuf, String)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            thread::spawn(move || {
                let _ = reply(socket);
            });
        }
    });
    let (config, data) = if name == "codex" {
        (
            home.join(".codex/config.toml"),
            format!(
                r#"
model="gpt-5"
model_provider="sample"
[model_providers.sample]
name="Local"
wire_api="responses"
base_url="{endpoint}"
request_max_retries=0
stream_max_retries=0
[projects."{}"]
trust_level="trusted"
"#,
                project.display()
            ),
        )
    } else {
        (home.join(".config/opencode/opencode.json"), json!({
            "model":"sample/gpt-5",
            "providers":{"sample":{"package":"@opencode/ai/providers/openai-compatible",
                "settings":{"baseURL":endpoint,"apiKey":"fixture"},"models":{"gpt-5":{"modelID":"gpt-5"}}}}
        }).to_string())
    };
    Ok((config, data))
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR and /usr/bin/codex"]
fn installed_codex() -> Result<()> {
    project::launch("codex", "installed_codex", Some(configure))
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR and /usr/bin/opencode"]
fn installed_opencode() -> Result<()> {
    project::launch("opencode", "installed_opencode", Some(configure))
}
