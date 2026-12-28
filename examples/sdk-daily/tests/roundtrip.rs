//! Only the isolated xtask fixture opts into these writes. This entire crate
//! has exactly one dependency, the default mcbtodo-client SDK.
use mcbtodo_client::{
    Capability, Client, ClientError, Credentials, DailyAction, Date, Endpoint, GrantOutcome,
    ItemId, PlanOutcome, PlanStatus, Query, Right, Status, SubmitOutcome, TimeZone,
};
use std::{env, path::PathBuf};

#[test]
#[ignore = "cargo xtask smoke sdk supplies a private daemon and disposable root"]
fn two_windows_and_a_named_user() -> Result<(), Box<dyn std::error::Error>> {
    let home = PathBuf::from(env::var_os("MCB_SDK_FIXTURE").ok_or("missing fixture")?);
    let root = home.join(".mcbtodo/vault");
    let endpoint = Endpoint::new(home.join(".mcbtodo/state/mcbtodo-daemon.sock"), &root);
    let open = || Client::connect(endpoint.clone(), Credentials::from_env()?);
    let client = open()?;
    assert!(client.capabilities().supports(Capability::Daily));
    let first = client.session(None)?;
    let second = open()?.session(None)?;
    let identity = first.identity()?;
    assert!(identity.is_owner());
    let zone = TimeZone::UTC;
    let day: Date = "2026-12-20".parse()?;
    let mut left = first.board(Some(day), zone)?;
    let mut right = second.board(Some(day), zone)?;
    assert_eq!(left.cursor(), right.cursor());
    let id = |name: &str| {
        left.rows()
            .iter()
            .find(|row| row.title() == name)
            .unwrap()
            .id()
    };
    let (a, b, c) = (id("Draft"), id("Check"), id("Internal"));
    assert_eq!(first.resolve(&["Draft"])?.items()[0].id(), a);
    assert!(!right.get(b).unwrap().ready());
    let baseline = left.cursor().clone();
    // The command-line example must be usable outside this test process.
    // EOF cannot consent to a preview. A receipt query must remain read-only.
    let sample = |action: &str, key: String| -> Result<String, Box<dyn std::error::Error>> {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_sdk-daily"))
            .arg(home.join(".mcbtodo/state/mcbtodo-daemon.sock"))
            .arg(&root)
            .arg(action)
            .arg(key)
            .output()?;
        assert!(result.status.success(), "sample {action} failed");
        Ok(String::from_utf8(result.stdout)?)
    };
    assert!(sample("preview", a.to_string())?.contains("preview only"));
    assert!(sample("complete", a.to_string())?.contains("cancelled before submission"));
    assert_eq!(first.board(Some(day), zone)?.cursor(), &baseline);
    let prepared = first.prepare_daily(&baseline, zone, [DailyAction::Complete(a)])?;
    assert!(matches!(
        first.prepare_daily(
            &baseline,
            zone,
            std::iter::repeat_n(DailyAction::Complete(a), 1025)
        ),
        Err(ClientError::InvalidRequest)
    ));
    let late_day = second.refresh(&right, day.succ_opt())?;
    right.apply(second.refresh(&right, Some(day))?)?;
    assert!(right.apply(late_day).is_err());
    assert_eq!(right.date(), day);
    let other_zone = first.board(Some(day), TimeZone::Asia__Shanghai)?;
    assert!(matches!(
        first.prepare_daily(other_zone.cursor(), zone, [DailyAction::Complete(a)]),
        Err(ClientError::ContextMismatch)
    ));
    assert!(right.apply(first.refresh(&other_zone, Some(day))?).is_err());
    let delayed = second.refresh(&right, Some(day))?;
    let access = first.scope_access()?;
    let user = access
        .users()
        .iter()
        .find(|user| user.name() == "peer")
        .unwrap()
        .id();
    let stale = first.review_grant(&access, user, [Right::Read], None)?;
    let SubmitOutcome::Acknowledged(saved) = first.submit(&prepared) else {
        panic!("expected saved")
    };
    assert_eq!(saved.id(), prepared.id());
    assert!(saved.commit().is_some());
    assert_eq!(saved.unlocked(), &[b]);
    assert_eq!(second.receipt(prepared.id())?, saved);
    let query = sample("receipt", saved.id().to_string())?;
    assert!(query.contains(&saved.commit().unwrap().to_string()));
    assert_eq!(first.board(Some(day), zone)?.cursor(), saved.cursor());
    assert_eq!(saved.cursor().sequence(), baseline.sequence() + 1);
    // An explicit identical submission is idempotent and does not unlock B twice.
    assert!(matches!(first.submit(&prepared), SubmitOutcome::Acknowledged(r) if r == saved));
    assert!(matches!(
        first.confirm_grant(&stale),
        GrantOutcome::Rejected(cause) if cause.is_conflict()
    ));
    left.apply(first.refresh(&left, Some(day))?)?;
    right.apply(second.refresh(&right, Some(day))?)?;
    assert!(right.apply(delayed).is_err());
    assert_eq!(left.cursor(), right.cursor());
    assert_eq!(left.get(a).unwrap().status(), Status::Completed);
    assert!(right.get(b).unwrap().ready());
    assert!(
        second
            .query(Query::Next, Some(day), zone)?
            .rows()
            .iter()
            .any(|r| r.id() == b)
    );
    let tomorrow = day.succ_opt();
    let delta = second.refresh(&right, tomorrow)?;
    assert!(delta.reset());
    right.apply(delta)?;
    assert_eq!(Some(right.date()), tomorrow);
    let noop = first.prepare_daily(
        left.cursor(),
        zone,
        [DailyAction::Due {
            item: b,
            date: None,
        }],
    )?;
    let SubmitOutcome::Acknowledged(unchanged) = first.submit(&noop) else {
        panic!("missing no-op receipt")
    };
    assert!(unchanged.commit().is_none());
    assert_eq!(unchanged.cursor(), noop.base());
    assert_eq!(first.receipt(noop.id())?, unchanged);

    // The proxy discards only the write reply and drains it before hanging up.
    let proxy = Client::connect(
        Endpoint::new(home.join("loss.sock"), &root),
        Credentials::from_env()?,
    )?
    .session(None)?;
    let op = first.prepare_daily(
        left.cursor(),
        zone,
        [DailyAction::Due {
            item: b,
            date: Some(day),
        }],
    )?;
    let marker = op.pending().to_string();
    assert!(
        matches!(proxy.submit(&op), SubmitOutcome::OutcomeUnknown { pending, .. } if pending == op.pending())
    );
    let found = open()?.session(None)?.reconcile(&marker.parse()?)?;
    assert_eq!(found.id(), op.id());
    assert_eq!(found.cursor().sequence(), saved.cursor().sequence() + 1);
    let page = first.changes(&baseline, 1)?;
    assert!(page.has_more());
    assert_eq!(page.next_cursor().sequence(), saved.cursor().sequence());
    let next = first.changes(page.next_cursor(), 1)?;
    assert!(!next.has_more());
    assert_eq!(next.next_cursor().sequence(), found.cursor().sequence());

    let plan = first.plans(zone)?.first().unwrap().id();
    let draft = first.review_plan(plan, zone)?;
    assert!(
        matches!(first.apply_plan(&draft), PlanOutcome::Acknowledged(p) if p.status() == PlanStatus::Applied)
    );
    let applied = first.recheck_plan(&draft)?;
    assert!(
        matches!(first.undo_plan(&applied), PlanOutcome::Acknowledged(p) if p.status() == PlanStatus::Undone)
    );
    left.apply(first.refresh(&left, Some(day))?)?;
    assert_eq!(left.plans()[0].status(), PlanStatus::Undone);

    let named = Client::connect(endpoint.clone(), Credentials::from_file(home.join("peer"))?)?
        .session(None)?;
    assert!(matches!(
        named.board(None, zone),
        Err(ClientError::PermissionDenied)
    ));
    let give = first.review_grant(
        &first.scope_access()?,
        user,
        [Right::Read, Right::Write, Right::Decide],
        None,
    )?;
    let GrantOutcome::Acknowledged(grant) = first.confirm_grant(&give) else {
        panic!("grant failed")
    };
    assert!(matches!(
        named.confirm_grant(&stale),
        GrantOutcome::NotSent(ClientError::ContextMismatch)
    ));
    let restricted = named.board(Some(day), zone)?;
    let hidden: ItemId = env::var("MCB_SDK_HIDDEN")?.parse()?;
    assert!(restricted.get(hidden).is_none());
    assert!(
        !restricted
            .get(c)
            .unwrap()
            .dependents()
            .any(|id| id == hidden)
    );
    assert!(matches!(
        named.changes(restricted.cursor(), 1),
        Err(ClientError::PermissionDenied)
    ));
    let restricted_write =
        named.prepare_daily(restricted.cursor(), zone, [DailyAction::Complete(c)])?;
    let SubmitOutcome::Acknowledged(limited) = named.submit(&restricted_write) else {
        panic!("restricted completion")
    };
    assert!(limited.unlocked().is_empty());
    assert_eq!(named.receipt(limited.id())?, limited);
    let board = named.board(Some(day), zone)?;
    let batch = named.prepare_daily(board.cursor(), zone, [DailyAction::Complete(b)])?;
    let review = named.preview(&batch)?;
    assert_eq!(review.id(), batch.id());
    assert!(matches!(
        first.confirm(&review),
        SubmitOutcome::NotSent(ClientError::ContextMismatch)
    ));
    let revoke = first.review_revoke(&first.scope_access()?, grant.id())?;
    assert!(matches!(first.confirm_grant(&revoke), GrantOutcome::Acknowledged(g) if g.revoked()));
    assert!(matches!(
        named.confirm(&review),
        SubmitOutcome::Rejected(ClientError::PermissionDenied)
    ));
    assert!(matches!(
        named.receipt(limited.id()),
        Err(ClientError::PermissionDenied)
    ));
    assert!(matches!(
        named.refresh(&board, Some(day)),
        Err(ClientError::PermissionDenied)
    ));
    assert_eq!(
        second.board(Some(day), zone)?.get(b).unwrap().status(),
        Status::Todo
    );
    let latest = first.board(Some(day), zone)?;
    let restore = first.prepare_daily(
        latest.cursor(),
        zone,
        [DailyAction::Due {
            item: b,
            date: None,
        }],
    )?;
    let review = first.preview(&restore)?;
    assert!(
        matches!(first.confirm(&review), SubmitOutcome::Acknowledged(r) if r.id() == review.id())
    );
    // No interactive adapter or domain dependency is needed for the basic
    // create/edit/read cycle. Reopening retrieves exactly the created ID.
    let baseline = first.board(Some(day), zone)?;
    let create = first.prepare_daily(
        baseline.cursor(),
        zone,
        [DailyAction::Add {
            title: "初稿".into(),
        }],
    )?;
    let marker = create.pending().to_string();
    let SubmitOutcome::Acknowledged(created) = first.submit(&create) else {
        panic!("missing creation receipt")
    };
    assert_eq!(created.created().len(), 1);
    let item = created.created()[0];
    assert_eq!(second.reconcile(&marker.parse()?)?, created);
    assert!(matches!(first.submit(&create), SubmitOutcome::Acknowledged(r) if r==created));
    let title = format!("中{}", "z".repeat(4093));
    let rename = first.prepare_daily(
        created.cursor(),
        zone,
        [DailyAction::Rename {
            item,
            title: title.clone(),
        }],
    )?;
    let review = first.preview(&rename)?;
    assert!(matches!(
        first.confirm(&review),
        SubmitOutcome::Acknowledged(_)
    ));
    let fresh = second.board(Some(day), zone)?;
    assert_eq!(fresh.get(item).unwrap().title(), title);
    assert!(matches!(
        first.prepare_daily(
            fresh.cursor(),
            zone,
            [DailyAction::Add {
                title: format!("{title}x"),
            }]
        ),
        Err(ClientError::InvalidRequest)
    ));
    println!(
        "verified request {} with commit {}, recovered lost reply {}",
        saved.id(),
        saved.commit().unwrap(),
        found.id()
    );
    Ok(())
}
