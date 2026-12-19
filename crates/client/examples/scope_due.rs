//! A deterministic Scope Shell adapter. No Vault, ticket, clock or network.
use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::json;
use std::io::{self, Read};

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
