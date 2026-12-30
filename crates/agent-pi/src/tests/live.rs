use super::*;

fn fresh() -> PiSession {
    PiLaunch::new(URL, MODEL).unwrap().session()
}

fn exchange(first: u64, before: u64, question: &str, system: bool) -> Memory {
    let query = question == "/session";
    let mut io = if query { stats_io() } else { sample() };
    let state = &mut io.records[0]["data"];
    state["sessionId"] = json!("test-id");
    state["messageCount"] = json!(before);
    state["autoCompactionEnabled"] = json!(false);
    if query {
        let stats = &mut io.records[2]["data"];
        stats["sessionId"] = json!("test-id");
        stats["totalMessages"] = json!(before);
        stats["userMessages"] = json!(before / 2);
        stats["assistantMessages"] = json!(before / 2);
        stats["tokens"] = json!({"input":4,"cacheRead":1,"cacheWrite":0,"output":2,"total":7});
    } else {
        let user = json!({"role":"user","content":[{"type":"text","text":question}]});
        io.records[7]["message"] = user.clone();
        io.records[8]["message"] = user.clone();
        io.records[13]["messages"][0] = user;
        if system {
            let system = json!({"role":"system","sections":{"test":"test"},"content":""});
            io.records[13]["messages"]
                .as_array_mut()
                .unwrap()
                .insert(0, system.clone());
            io.records
                .insert(7, json!({"type":"message_start","message":system}));
            io.records
                .insert(8, json!({"type":"message_end","message":system}));
        }
        let mut after = io.records[0].clone();
        after["data"]["messageCount"] = json!(before + 2 + u64::from(system));
        io.records.push_back(after);
    }
    for (index, record) in io
        .records
        .iter_mut()
        .filter(|v| v["type"] == "response")
        .enumerate()
    {
        record["id"] = json!(format!("live_{}", first + index as u64));
    }
    io
}

#[test]
fn native_history_and_repeated_stats_with_distinct_ids() {
    let mut session = fresh();
    let mut io = exchange(1, 0, "第一轮", true);
    io.records.extend(exchange(7, 3, "/session", false).records);
    io.records
        .extend(exchange(10, 3, "/session", false).records);
    io.records.extend(exchange(13, 3, "追问", false).records);
    io.records
        .extend(exchange(19, 5, "/session", false).records);
    session.run(&mut io, "第一轮").unwrap();
    let mut moved = session;
    for _ in 0..2 {
        let stats = moved.run(&mut io, "/session").unwrap();
        assert!(stats.text.contains("用户 1 条"));
        assert!(stats.text.contains("Token 共 7"));
        assert!(!stats.text.contains("test-id"));
        assert!(!stats.text.contains("不含此前对话"));
        assert_eq!(stats.usage.total_tokens, 0);
    }
    moved.run(&mut io, "追问").unwrap();
    assert!(
        moved
            .run(&mut io, "/session")
            .unwrap()
            .text
            .contains("用户 2 条")
    );
    assert!(io.records.is_empty());
    assert_eq!(io.sent.len(), 21);
    for (n, (frame, action)) in io.sent.iter().enumerate() {
        assert_eq!(frame["id"], format!("live_{}", n + 1));
        assert_eq!(
            *action,
            matches!(frame["type"].as_str(), Some("prompt" | "get_session_stats"))
        );
    }
    assert_eq!(
        io.sent[16].0,
        json!({"type":"prompt","id":"live_17","message":"追问"})
    );
}

#[test]
fn never_attach_or_recover_after_failure() {
    for (path, bad) in [
        ("/sessionId", Value::Null),
        ("/sessionFile", json!("private")),
        ("/messageCount", json!(2)),
        ("/pendingMessageCount", json!(1)),
        ("/isStreaming", json!(true)),
        ("/isCompacting", json!(true)),
        ("/model/id", json!("changed")),
        ("/model/baseUrl", json!("other")),
    ] {
        let mut io = exchange(1, 0, "test", false);
        io.records[0]["data"]["sessionFile"] = Value::Null;
        *io.records[0]["data"].pointer_mut(path).unwrap() = bad;
        let mut session = fresh();
        assert!(session.run(&mut io, "test").is_err());
        assert_eq!(io.sent.len(), 1);
        let mut replacement = exchange(1, 0, "test", false);
        assert!(session.run(&mut replacement, "test").is_err());
        assert!(replacement.sent.is_empty());
    }
}

#[test]
fn refuses_foreign_or_changed_session_and_stale_records() {
    for (index, path, value) in [
        (0, "/data/sessionId", json!("foreign")),
        (0, "/data/messageCount", json!(0)),
        (0, "/data/autoCompactionEnabled", json!(true)),
        (0, "/data/model/provider", json!("other")),
        (1, "/data/commands", json!([{"name":"x","source":"skill"}])),
        (2, "/data/sessionId", json!("foreign")),
        (2, "/data/totalMessages", json!(5)),
        (2, "/id", json!("live_3")),
    ] {
        let mut session = fresh();
        session
            .run(&mut exchange(1, 0, "test", false), "test")
            .unwrap();
        let mut io = exchange(7, 2, "/session", false);
        *io.records[index].pointer_mut(path).unwrap() = value;
        assert!(session.run(&mut io, "/session").is_err());
        assert_eq!(io.sent.len(), index + 1);
        assert!(session.run(&mut io, "test").is_err());
        assert_eq!(io.sent.len(), index + 1);
    }
}

#[test]
fn uncertain_delivery_or_invalid_events_permanently_end_connection() {
    for n in 0..8 {
        let mut io = exchange(1, 0, "test", false);
        match n {
            0 => io.records[4]["id"] = json!("req_5"),
            1 => io.records[7]["message"]["content"][0]["text"] = json!("different"),
            2 => io.records.insert(
                8,
                json!({"type":"queue_update","steering":["x"],"followUp":[]}),
            ),
            3 => io.records[15]["data"]["messageCount"] = json!(3),
            4 => io.records[15]["data"]["sessionId"] = json!("new"),
            5 => io.records[5]["id"] = json!("other"),
            6 => io.records[9]["message"]["provider"] = json!("other"),
            _ => {
                io.records.pop_back();
            }
        }
        let mut session = fresh();
        assert!(session.run(&mut io, "test").is_err());
        let sent = io.sent.len();
        assert!(session.run(&mut io, "test").is_err());
        assert_eq!(io.sent.len(), sent);
        assert_eq!(io.sent.iter().filter(|(_, action)| *action).count(), 1);
    }
}
