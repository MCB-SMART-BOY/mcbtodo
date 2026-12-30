//! Optional, metadata-only discovery on the existing foreground connection.
use super::{Bridge, Value};
use mcbtodo_agent_codex::app_server::{skill_metadata, skills_reply, skills_request as request};
#[cfg(test)]
use {mcbtodo_agent_codex::app_server::SKILLS_ID as ID, serde_json::json};

pub(super) struct Discovery {
    pending: bool,
    id: String,
}

impl Discovery {
    pub(super) fn start(
        io: &mut Bridge<'_>,
        initialized: &Value,
        thread: &str,
        connection: &mut super::codex::Session,
    ) -> Option<Self> {
        let mut rpc = request(initialized, io.foreground(), io.cwd())?;
        let id = format!("{}-{}", super::codex::SKILLS_ID, connection.next_id());
        rpc["id"] = Value::String(id.clone());
        io.try_skills_list(rpc)?;
        connection.track_probe(thread, id.clone());
        Some(Self { pending: true, id })
    }

    pub(super) fn observe(
        &mut self,
        frame: &Value,
        cwd: &str,
        publish: impl FnOnce(Vec<Entry>),
    ) -> bool {
        if !skills_reply(frame) || frame["id"] != self.id {
            return false;
        }
        if std::mem::take(&mut self.pending)
            && let Some(entries) = entries(frame, cwd)
        {
            publish(entries);
        }
        true
    }
}

type Entry = (String, String, Option<String>);

fn entries(frame: &Value, cwd: &str) -> Option<Vec<Entry>> {
    Some(
        skill_metadata(frame, cwd)?
            .into_iter()
            .map(|(name, help)| (format!("${name}"), help.to_owned(), None))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_needs_a_foreground_server_and_one_explicit_directory() {
        let init = json!({"userAgent":"mcbtodo/1.0"});
        for value in [
            json!({}),
            json!({"userAgent":false}),
            json!({"userAgent":" "}),
            json!({"userAgent":"bad\n"}),
        ] {
            assert!(request(&value, true, "/work").is_none());
        }
        assert!(request(&init, false, "/work").is_none());
        assert!(request(&init, true, "").is_none());
        assert_eq!(
            request(&init, true, "/my project"),
            Some(json!({
                "id":ID,"method":"skills/list","params":{"cwds":["/my project"],"forceReload":false}
            }))
        );
    }

    fn response() -> Value {
        json!({"id":ID,"result":{"data":[{"cwd":"/work","errors":[],"skills":[
            {"name":"film-edit","enabled":true,"description":"剪辑建议","path":"/private/SKILL.md","scripts":["private.sh"]},
            {"name":"edit","enabled":true,"description":"one"},
            {"name":"edit","enabled":true,"description":"two"},
            {"name":"EDIT","enabled":true,"description":"three"},
            {"name":"Édit","enabled":true,"description":"four"},
            {"name":"édit","enabled":true,"description":"five"},
            {"name":"off","enabled":false,"description":"disabled"},
            {"name":"unknown","description":"unknown"},
            {"name":"broken","enabled":true,"path":"/private"}
        ]}]}})
    }

    #[test]
    fn oversized_catalogues_cannot_hide_duplicate_skills() {
        let mut frame = response();
        frame["result"]["data"][0]["skills"] = Value::Array(vec![json!({}); 2049]);
        assert!(entries(&frame, "/work").is_none());
    }

    #[test]
    fn only_unambiguous_enabled_metadata_from_the_confirmed_directory_is_published() {
        let mut frame = response();
        assert_eq!(
            entries(&frame, "/work"),
            Some(vec![("$film-edit".into(), "剪辑建议".into(), None)])
        );
        assert_eq!(entries(&frame, "/work/"), None);
        let group = frame["result"]["data"][0].clone();
        frame["result"]["data"].as_array_mut().unwrap().push(group);
        assert_eq!(entries(&frame, "/work"), None);
    }

    #[test]
    fn requests_and_steer_receipts_pass_through_and_optional_replies_are_consumed_once() {
        let mut probe = Discovery {
            pending: true,
            id: ID.into(),
        };
        for frame in [
            json!({"id":ID,"method":"item/commandExecution/requestApproval"}),
            json!({"id":"mcb-input-1","result":{"turnId":"t"}}),
            json!({"method":"turn/completed"}),
        ] {
            assert!(!probe.observe(&frame, "/work", |_| panic!()));
        }
        let mut count = 0;
        assert!(probe.observe(&response(), "/work", |v| count += v.len()));
        assert_eq!(count, 1);
        assert!(probe.observe(&response(), "/work", |_| panic!()));
        for frame in [
            json!({"id":ID,"error":{"code":-32601}}),
            json!({"id":ID,"result":null}),
        ] {
            let mut probe = Discovery {
                pending: true,
                id: ID.into(),
            };
            assert!(probe.observe(&frame, "/work", |_| panic!()));
            assert!(probe.observe(&response(), "/work", |_| panic!()));
        }
    }
}
