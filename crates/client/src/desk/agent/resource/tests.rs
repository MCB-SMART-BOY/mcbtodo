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

#[test]
fn mounted_resource_only_reaches_a_window_with_the_original_identity() -> Result<()> {
    use crate::session::Context;
    with_owner(|desk, _| {
        desk.select_agent("echo")?;
        let current = desk.sdk_session()?.context;
        let item = |context: Context| {
            let mut item = Resource::new(
                Selection::Live {
                    mount: Id::new_v4(),
                    key: "source".into(),
                },
                "external".into(),
                "text/plain".into(),
                move || {
                    assert_eq!(
                        context, current,
                        "foreign text read before the origin check"
                    );
                    Ok("approved text".into())
                },
            );
            item.window = Some(context.into());
            item
        };
        let other = Id::new_v4();
        for mismatched in [
            Context {
                root: crate::RootId(other),
                ..current
            },
            Context {
                epoch: crate::EpochId(other),
                ..current
            },
            Context {
                user: crate::UserId(other),
                ..current
            },
            Context {
                session: Some(crate::SessionId(other)),
                ..current
            },
            Context {
                scope: crate::ScopeId(other),
                ..current
            },
        ] {
            let resource = item(mismatched);
            assert!(matches!(
                desk.review_for_agent(&resource)
                    .err()
                    .and_then(|e| e.downcast().ok()),
                Some(crate::ClientError::ContextMismatch)
            ));
        }
        let mut sibling = desk.independent_view();
        sibling.select_agent("echo")?;
        assert_eq!(
            sibling.review_for_agent(&item(current))?.text(),
            "approved text"
        );
        Ok(())
    })
}

#[test]
#[ignore = "requires Linux bubblewrap with unprivileged user namespaces"]
fn a_late_reply_is_discarded_when_source_access_ends_after_dispatch() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    with_owner(|desk, _| {
        desk.select_agent("echo")?;
        let reads = AtomicUsize::new(0);
        let item = Resource::new(
            Selection::Live {
                mount: Id::new_v4(),
                key: "transient".into(),
            },
            "subject".into(),
            "text/plain".into(),
            move || match reads.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => Ok("reviewed and dispatched".into()),
                _ => Err(crate::ClientError::PermissionDenied.into()),
            },
        );
        let before = desk.messages.len();
        let result = desk.review_for_agent(&item)?.ask("summarize");
        assert_eq!(
            result.unwrap_err().downcast_ref(),
            Some(&crate::ClientError::PermissionDenied)
        );
        assert_eq!(desk.messages.len(), before);
        assert!(desk.stream.lock().unwrap().is_none());
        Ok(())
    })
}
