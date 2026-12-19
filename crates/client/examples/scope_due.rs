//! A deterministic Scope Shell adapter. No Vault, ticket, clock or network.
use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::json;
use std::io::{self, Read, Write};

#[derive(Deserialize)]
struct Input {
    prompt: String,
    date: Option<NaiveDate>,
    focus: Option<Work>,
}

#[derive(Deserialize)]
struct Work {
    title: String,
    due: Option<NaiveDate>,
}

fn main() -> Result<()> {
    let input: Input = serde_json::from_reader(io::stdin().lock().take(65536))?;
    let answer = match (input.prompt.as_str(), input.date, input.focus) {
        ("检查" | "check", Some(day), Some(work)) => {
            // No filesystem access. Report the actual local comparison. A demo
            // delay lets a human observe the two states of this fast operation.
            let mut out = io::stdout().lock();
            writeln!(out, "{}", json!({"delta":"正在核对选中工作的截止日期。"}))?;
            writeln!(
                out,
                "{}",
                json!({"tool":{"id":"due","name":"compare_due","status":"running","detail":format!("工作台日期  {day}")}})
            )?;
            out.flush()?;
            std::thread::sleep(std::time::Duration::from_millis(1800));
            let result = match work.due {
                Some(due) if due < day => format!("已过期 {} 天", (day - due).num_days()),
                Some(due) if due == day => "今天截止".to_owned(),
                Some(due) => format!("距截止还有 {} 天", (due - day).num_days()),
                None => "尚未设置截止日".to_owned(),
            };
            writeln!(
                out,
                "{}",
                json!({"tool":{"id":"due","name":"compare_due","status":"completed","detail":result}})
            )?;
            json!({"message": format!("\n「{}」{result}。",work.title)})
        }
        ("明天截止" | "tomorrow", Some(day), Some(work)) => {
            let due = day.succ_opt().context("invalid next day")?;
            if work.due == Some(due) {
                json!({"message":"这项工作已经安排在明天截止。"})
            } else {
                let title = work
                    .title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(48)
                    .collect::<String>();
                json!({"message":format!("建议将「{title}」的截止日定为 {due}。"),"edits":[{"action":"due","date":due}]})
            }
        }
        _ => {
            json!({"message":"选中一项工作，输入 /ask --focus 明天截止。我会按工作台日期起草修改。"})
        }
    };
    println!("{answer}");
    Ok(())
}
