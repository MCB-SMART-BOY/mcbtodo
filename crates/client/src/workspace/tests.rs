use super::*;
use std::{fs, os::unix::net::UnixListener};

fn owner_context(base: &Cursor) -> crate::session::Context {
    crate::session::Context {
        root: crate::RootId(base.root),
        epoch: crate::EpochId(base.epoch),
        user: crate::UserId(Id::from_u128(42)),
        session: None,
        scope: ScopeId(base.root),
    }
}

fn fixture(root: &Path, open: Option<terminal::Open>) -> Workspace {
    Workspace {
        material: Default::default(),
        root: root.to_owned(),
        scope: None,
        route: Route::Pending {
            socket: root.join("daemon.sock"),
            access: Access::local("cli"),
            open,
        },
    }
}

#[test]
fn failed_handshake_cannot_switch_to_local_after_the_listener_disappears() -> Result<()> {
    let home = tempfile::tempdir()?;
    let socket = home.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket)?;
    let mut workspace = fixture(home.path(), Some(|_| panic!("crossed ownership boundary")));
    // The listener is reachable but has no local owner credential.
    let error = workspace.head().unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::NotSent);
    assert_eq!(failure.cause, crate::ClientError::Authentication);
    drop(listener);
    fs::remove_file(socket)?;
    assert!(workspace.head().is_err());
    Ok(())
}

#[test]
fn only_an_explicit_local_owner_can_handle_a_missing_listener() -> Result<()> {
    let home = tempfile::tempdir()?;
    let mut online = fixture(home.path(), None);
    let mut offline = fixture(
        home.path(),
        Some(|_| bail!(crate::ClientError::PermissionDenied)),
    );
    for (workspace, cause) in [
        (&mut online, crate::ClientError::Unavailable),
        (&mut offline, crate::ClientError::PermissionDenied),
    ] {
        let error = workspace.head().unwrap_err();
        let failure = error.downcast_ref::<WorkspaceError>().unwrap();
        assert_eq!((failure.phase, failure.cause), (Phase::NotSent, cause));
    }
    Ok(())
}

fn request() -> Request {
    Request {
        request_id: Id::new_v4(),
        base: Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 1,
            digest: "original".into(),
        },
        actions: vec![],
    }
}

fn receipt(request: Request) -> Receipt {
    use mcbtodo_domain::workspace::access::Attribution;
    Receipt {
        actor: Some(Attribution {
            user: Id::from_u128(42),
            session: None,
            scope: request.base.root,
            grant: None,
            input: "cli".into(),
        }),
        request_id: request.request_id,
        cursor: request.base,
        commit: None,
        effect: None,
        completed: vec![],
        created: vec![],
        reopened: vec![],
        unlocked: vec![],
        events: vec![],
    }
}

#[test]
fn scoped_manager_checks_receipt_scope_even_when_auditing() -> Result<()> {
    let request = request();
    let key = request.request_id;
    let context = owner_context(&request.base);
    let mut original = receipt(request);
    original.actor.as_mut().unwrap().scope = Id::new_v4();
    let execute = move |_| Some(Ok(Reply::Receipt(original.clone())));
    let mut workspace = Workspace {
        material: Default::default(),
        root: PathBuf::new(),
        scope: Some(context.scope.0),
        route: Route::Local(Box::new(execute), context),
    };
    assert!(workspace.receipt(key).is_err());
    workspace.scope = None;
    assert_eq!(workspace.receipt(key)?.request_id, key);
    Ok(())
}

#[test]
fn preview_never_displays_a_receipt_as_a_save() -> Result<()> {
    let execute = |command: Command| -> Option<Result<Reply>> {
        let Command::Daily {
            request,
            preview: true,
            ..
        } = command
        else {
            unreachable!()
        };
        Some(Ok(Reply::Receipt(receipt(request))))
    };
    let request = request();
    let workspace = Workspace {
        material: Default::default(),
        root: PathBuf::new(),
        scope: None,
        route: Route::Local(Box::new(execute), owner_context(&request.base)),
    };
    assert!(
        workspace
            .daily(request, chrono_tz::UTC, true, None)
            .is_err()
    );
    Ok(())
}

#[test]
fn uncertain_local_commit_preserves_the_exact_request_id() {
    let request = request();
    let id = request.request_id;
    let mut execute: terminal::Execute = Box::new(|_| None);
    let error = terminal::local(&mut execute, Command::Apply(request)).unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::Unknown);
    assert_eq!(failure.request_id, Some(id));
    assert_eq!(failure.recovery(), Some(OperationEffect::Receipt(id)));
}

#[test]
fn rejected_apply_has_no_recovery_hint_or_host_diagnostic() {
    use mcbtodo_protocol::workspace::FailureCode;
    let request = request();
    let workspace = Workspace {
        material: Default::default(),
        root: PathBuf::new(),
        scope: None,
        route: Route::Local(
            Box::new(|_| {
                Some(Err(
                    anyhow::Error::new(FailureCode::InvalidRequest).context("private diagnostic")
                ))
            }),
            owner_context(&request.base),
        ),
    };
    let error = workspace.apply(request).unwrap_err();
    assert!(!format!("{error:#}").contains("private diagnostic"));
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::Rejected);
    assert_eq!(failure.code, Some(FailureCode::InvalidRequest));
    assert_eq!(failure.recovery(), None);
}

#[test]
fn unknown_administration_and_untyped_local_errors_require_review() {
    let req = request();
    let mut workspace = Workspace {
        material: Default::default(),
        root: PathBuf::new(),
        scope: None,
        route: Route::Local(
            Box::new(|_| Some(Ok(Reply::Users(vec![])))),
            owner_context(&req.base),
        ),
    };
    let error = workspace.close_session(Id::new_v4()).unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.recovery(), Some(OperationEffect::Administration));
    assert!(failure.request_id.is_none());

    workspace.route = Route::Local(
        Box::new(|_| Some(Err(anyhow::anyhow!("stale plan proof")))),
        owner_context(&req.base),
    );
    let error = workspace.work(req).unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::Unknown);
    assert_eq!(failure.reason, None);
}

#[test]
fn local_plan_refusal_uses_typed_reason_not_the_outer_context() {
    let req = request();
    let id = Id::new_v4();
    let mut workspace = Workspace {
        material: Default::default(),
        root: PathBuf::new(),
        scope: Some(req.base.root),
        route: Route::Local(
            Box::new(|_| {
                Some(Err(anyhow::Error::new(FailureCode::Conflict)
                    .context(FailureReason::StalePlanProof)
                    .context("unrelated host diagnostic")))
            }),
            owner_context(&req.base),
        ),
    };
    let error = workspace
        .plan(
            chrono_tz::UTC,
            PlanRequest::Apply {
                id,
                proof: "private proof".into(),
            },
        )
        .unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::Rejected);
    assert_eq!(failure.reason, Some(FailureReason::StalePlanProof));
    assert_eq!(failure.plan_id, Some(id));
    assert_eq!(failure.recovery(), None);
    assert!(!format!("{error:#}").contains("host diagnostic"));
}

#[test]
fn supported_legacy_manifest_is_a_preflight_stop_not_an_outage() -> Result<()> {
    use mcbtodo_platform::workspace::manifest::UpgradeRequired;
    let home = tempfile::tempdir()?;
    let mut workspace = fixture(
        home.path(),
        Some(|_| Err(anyhow::Error::new(UpgradeRequired).context("private path"))),
    );
    let error = workspace.head().unwrap_err();
    let failure = error.downcast_ref::<WorkspaceError>().unwrap();
    assert_eq!(failure.phase, Phase::NotSent);
    assert_eq!(failure.cause, crate::ClientError::UpgradeRequired);
    assert_eq!(failure.cause.as_str(), "upgrade_required");
    assert_eq!(failure.recovery(), None);
    assert!(!format!("{error:#}").contains("private path"));
    Ok(())
}
