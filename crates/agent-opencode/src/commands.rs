//! ACP v1 session/update metadata only. Never synthesize a prompt or replay
//! a transcript while opening a session.
//! https://agentclientprotocol.com/protocol/v1/slash-commands
use serde_json::Value;
use std::collections::BTreeMap;

pub type Entry = (String, String, Option<String>);
const MAX_COMMANDS: usize = 256;
const MAX_PENDING: usize = 8;

fn valid_completion_name(name: &str) -> bool {
    // Hangul fillers are alphabetic in Rust but can render as blanks.
    name.len() <= 96
        && name.starts_with(char::is_alphanumeric)
        && name.chars().all(|c| {
            !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
                && (c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        })
}

fn entry(value: &Value) -> Option<Entry> {
    let name = value["name"].as_str()?;
    let description = value["description"].as_str()?;
    let hint = match &value["input"] {
        Value::Null => None,
        input => Some(input["hint"].as_str()?),
    };
    if description.len() > 1024 || hint.is_some_and(|s| s.len() > 512) {
        return None;
    }
    let bare = name.strip_prefix(['/', '$']).unwrap_or(name);
    // Drop malformed names before replacement so an all-invalid list
    // cannot turn into a clear when the shared catalog sanitizes it.
    if !valid_completion_name(bare) {
        return None;
    }
    let command = if name == bare {
        format!("/{name}")
    } else {
        name.to_owned()
    };
    Some((command, description.to_owned(), hint.map(str::to_owned)))
}

pub fn advertised(params: &Value) -> bool {
    params["update"]["sessionUpdate"] == "available_commands_update"
}

fn snapshot(params: &Value) -> Option<Vec<Entry>> {
    let update = &params["update"];
    if !advertised(params)
        || [params, update]
            .iter()
            .any(|v| v["_meta"].get("opencode/child-session").is_some())
        || update
            .get("sessionId")
            .is_some_and(|id| id != &params["sessionId"])
    {
        return None;
    }
    let items = update["availableCommands"].as_array()?;
    if items.len() > MAX_COMMANDS {
        return None;
    }
    // Official order is commands, builtins, then skills. Preserve the first
    // spelling within a snapshot. Later notifications replace the entire list.
    let mut seen = std::collections::BTreeSet::new();
    let entries: Vec<_> = items
        .iter()
        .filter_map(entry)
        .filter(|(name, _, _)| seen.insert(name.to_lowercase()))
        .collect();
    // Only an explicitly empty list clears a previous advertisement.
    (items.is_empty() || !entries.is_empty()).then_some(entries)
}

pub fn current(params: &Value, session: &str) -> Option<Vec<Entry>> {
    if params["sessionId"] != session {
        return None;
    }
    snapshot(params)
}

// session/new can announce commands before we know the assigned ID. Keep
// only the latest complete snapshot per bounded candidate until the reply.
#[derive(Default)]
pub struct Pending(BTreeMap<String, Vec<Entry>>);

impl Pending {
    pub fn observe(&mut self, params: &Value, expected: Option<&str>) {
        let Some(id) = params["sessionId"].as_str() else {
            return;
        };
        if id.len() > 256
            || id.trim().is_empty()
            || id.chars().any(char::is_control)
            || expected.is_some_and(|known| known != id)
            || (self.0.len() >= MAX_PENDING && !self.0.contains_key(id))
        {
            return;
        }
        if let Some(entries) = snapshot(params) {
            self.0.insert(id.to_owned(), entries);
        }
    }

    // New sessions require an assigned ID. Load/resume and model replies
    // may omit it, but cannot change the ID supplied by the client.
    pub fn confirmed(mut self, expected: Option<&str>, result: &Value) -> Option<Vec<Entry>> {
        let id = match result.get("sessionId") {
            Some(value) => value.as_str()?,
            None => expected?,
        };
        if expected.is_some_and(|known| known != id) {
            return None;
        }
        self.0.remove(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(id: &str, items: Value) -> Value {
        json!({"sessionId":id,"update":{"sessionUpdate":"available_commands_update","availableCommands":items}})
    }

    #[test]
    fn new_waits_for_the_assigned_session_and_replaces_instead_of_appending() {
        let mut pending = Pending::default();
        pending.observe(
            &update("a", json!([{"name":"old","description":"old"}])),
            None,
        );
        pending.observe(
            &update(
                "a",
                json!([
                    {"name":"web","description":"搜索","input":{"hint":"关键词"}},
                    {"name":"/test","description":"运行测试","input":null},
                    {"name":"$edit","description":"编辑"}
                ]),
            ),
            None,
        );
        pending.observe(&update("b", json!([])), None);
        assert_eq!(
            pending.confirmed(None, &json!({"sessionId":"a"})).unwrap(),
            [
                ("/web".into(), "搜索".into(), Some("关键词".into())),
                ("/test".into(), "运行测试".into(), None),
                ("$edit".into(), "编辑".into(), None)
            ]
        );
    }

    #[test]
    fn restore_and_model_changes_ignore_replay_and_respect_explicit_empty_lists() {
        let mut pending = Pending::default();
        let valid = update("a", json!([{"name":"new","description":"显示"}]));
        pending.observe(&valid, Some("a"));
        pending.observe(&json!({"sessionId":"a","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"old"}}}),Some("a"));
        pending.observe(&update("b", json!([])), Some("a"));
        assert_eq!(pending.0.len(), 1);
        assert_eq!(pending.0["a"], current(&valid, "a").unwrap());
        pending.observe(&update("a", json!([])), Some("a"));
        pending.observe(&update("a", json!([{"name":"oops"}])), Some("a"));
        assert_eq!(pending.confirmed(Some("a"), &json!({})), Some(vec![]));
    }

    #[test]
    fn unconfirmed_or_changed_session_never_publishes() {
        for (expected, reply) in [
            (None, json!({})),
            (None, json!({"sessionId":"other"})),
            (Some("a"), json!({"sessionId":"other"})),
            (Some("a"), json!({"sessionId":null})),
        ] {
            let mut pending = Pending::default();
            pending.observe(&update("a", json!([])), expected);
            assert_eq!(pending.confirmed(expected, &reply), None);
        }
    }

    #[test]
    fn stream_drops_other_sessions_children_and_malformed_metadata() {
        let mut child = update("a", json!([]));
        assert_eq!(current(&child, "b"), None);
        assert_eq!(current(&child, "a"), Some(vec![]));
        child["update"]["_meta"] = json!({"opencode/child-session":"child"});
        assert_eq!(current(&child, "a"), None);
        let mut nested = update("a", json!([]));
        nested["update"]["sessionId"] = json!("child");
        assert_eq!(current(&nested, "a"), None);
        for bad in [
            json!(null),
            json!({}),
            json!([{"name":"bad name","description":"x"}]),
            json!([{"name":"test\u{3164}","description":"x"}]),
            json!([{"name":"test","description":"x","input":{}}]),
            json!([{"name":"foo/bar","description":"x"}]),
            json!([{"name":"test\u{202e}","description":"x"}]),
            json!([{"name":"test","description":"x".repeat(1025)}]),
            json!(vec![
                json!({"name":"test","description":"x"});
                MAX_COMMANDS + 1
            ]),
        ] {
            assert_eq!(current(&update("a", bad), "a"), None);
        }
    }

    #[test]
    fn early_notifications_have_bounded_session_storage() {
        let mut pending = Pending::default();
        for i in 0..MAX_PENDING + 5 {
            pending.observe(&update(&i.to_string(), json!([])), None);
        }
        assert_eq!(pending.0.len(), MAX_PENDING);
        pending.observe(
            &update("0", json!([{"name":"test","description":"x"}])),
            None,
        );
        assert_eq!(
            pending
                .confirmed(None, &json!({"sessionId":"0"}))
                .unwrap()
                .len(),
            1
        );
    }
}
