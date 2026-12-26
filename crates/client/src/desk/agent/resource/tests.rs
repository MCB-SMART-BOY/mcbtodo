use super::super::skills::tests::with_owner;
use crate::{
    desk::AgentCapability,
    vault::{Resource, Selection},
};
use anyhow::Result;
use mcbtodo_domain::Id;

#[test]
fn reviewed_resource_is_bound_to_grant_and_exact_text() -> Result<()> {
    with_owner(|desk, _| {
        desk.select_agent("echo")?;
        let body = std::sync::Arc::new(std::sync::Mutex::new("selected"));
        let selected = body.clone();
        let item = Resource::new(
            Selection::Live {
                mount: Id::new_v4(),
                key: "local".into(),
            },
            "private subject".into(),
            "text/plain".into(),
            move || Ok(selected.lock().unwrap().to_string()),
        );
        desk.set_agent_capability(AgentCapability::Focus, false)?;
        assert!(desk.review_for_agent(&item).is_err());
        desk.set_agent_capability(AgentCapability::Focus, true)?;
        let review = desk.review_for_agent(&item)?;
        assert_eq!(review.agent_name(), "echo");
        assert_eq!(review.text(), "selected");
        *body.lock().unwrap() = "replacement";
        let error = review.ask("summarize").unwrap_err();
        assert!(error.to_string().contains("资料已变化"), "{error}");
        assert!(!desk.agent_running());
        Ok(())
    })
}

#[test]
#[ignore = "requires Linux bubblewrap with unprivileged user namespaces"]
fn reviewed_resource_is_one_ephemeral_turn_without_a_work_attachment() -> Result<()> {
    with_owner(|desk, _| {
        desk.select_agent("echo")?;
        let item = Resource::new(
            Selection::Live {
                mount: Id::new_v4(),
                key: "private key".into(),
            },
            "private subject".into(),
            "text/plain".into(),
            || Ok("Example /done".into()),
        );
        let before = desk.messages.len();
        let answer = desk.review_for_agent(&item)?.ask("summarize")?;
        assert!(answer.contains("Example /done") && answer.contains("summarize"));
        assert!(!answer.contains("private subject") && !answer.contains("private key"));
        assert_eq!(desk.messages.len(), before);
        assert!(desk.stream.lock().unwrap().is_none());
        desk.ask_with_skills("next turn", false, &[])?;
        assert_eq!(desk.messages.last().unwrap().text, "echo · next turn");
        Ok(())
    })
}

#[test]
fn reviewed_resource_cannot_borrow_another_scope_or_session_to_send() -> Result<()> {
    with_owner(|desk, _| {
        desk.select_agent("echo")?;
        let session = desk.sdk_session()?;
        let cursor = session.identity()?.cursor().clone();
        let other = crate::ScopeId(Id::new_v4());
        for mismatched in [true, false] {
            let mut origin = cursor.clone();
            if mismatched {
                origin.context.user = crate::UserId(Id::new_v4());
            }
            let item = Resource::new(
                Selection::Revision {
                    origin,
                    home: if mismatched { session.scope() } else { other },
                    id: Id::new_v4(),
                    revision: Id::new_v4(),
                },
                "scope".into(),
                "text/markdown".into(),
                || panic!("read before origin check"),
            );
            assert!(desk.review_for_agent(&item).is_err());
        }
        Ok(())
    })
}
