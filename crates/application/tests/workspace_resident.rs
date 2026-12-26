//! Real SQLite files and one Meros owner. Durations include a round trip
//! through the queue unless a finer-grained internal stage is named.
#![cfg(all(any(unix, windows), feature = "meros-graph"))]
use anyhow::{Result, ensure};
use chrono::NaiveDate;
use mcbtodo_application::workspace::{Workspace, serve};
use mcbtodo_domain::{
    Id,
    workspace::{Action, Request, service::*},
};
use serde_json::{Value, json};
use std::time::Instant;

fn timed<T>(op: impl FnOnce() -> Result<T>) -> Result<(T, u128)> {
    let start = Instant::now();
    let value = op()?;
    Ok((value, start.elapsed().as_nanos()))
}

fn id(i: usize) -> Id {
    Id::from_u128(i as u128 + 1)
}

fn scenario(sample: usize, others: usize, width: usize) -> Result<Value> {
    let dir = tempfile::tempdir()?;
    let date: NaiveDate = "2026-12-19".parse()?;
    let through = date.succ_opt().unwrap();
    let mut db = Workspace::create(dir.path(), "release")?;
    let home = db.head().root;
    let items = others + width * 2 + 1;
    // width prerequisites -> one join -> width successors. The last
    // prerequisite is still open. All unrelated work sorts behind the join.
    let mut actions = Vec::new();
    for i in 0..items {
        actions.push(Action::Add {
            id: id(i),
            home,
            title: format!("row-{i:05}"),
            requires: if i == width {
                (0..width).map(id).collect()
            } else if i > width && i <= width * 2 {
                vec![id(width)]
            } else {
                vec![]
            },
        });
    }
    actions.push(Action::Due {
        id: id(width),
        due: Some(date),
    });
    db.submit(&Request {
        request_id: Id::new_v4(),
        base: db.head().clone(),
        actions,
    })?;
    if width > 1 {
        db.submit(&Request {
            request_id: Id::new_v4(),
            base: db.head().clone(),
            actions: vec![Action::Done {
                items: (0..width - 1).map(id).collect(),
            }],
        })?;
    }
    let base = db.head().clone();
    let (owner, start_ns) = timed(|| serve(db, 3))?;
    let read = |q, day| {
        timed(|| owner.execute(move |s| s.query(q, chrono_tz::UTC, Some(day), Some(10)))?)
    };
    let (before, build_ns) = read(Query::Today, date)?;
    assert_eq!(before.rows.len(), 1);
    assert!(!before.rows[0].ready);
    let (_, cold_next_ns) = read(Query::Next, date)?;
    let resolve = |name: String| {
        timed(|| {
            owner.execute(move |s| {
                s.handle(Command::Resolve {
                    targets: vec![name],
                })
            })?
        })
    };
    let (_, titles_ns) = resolve(format!("row-{width:05}"))?;
    let submit = |req: Request| timed(|| owner.execute(move |s| s.profile(&req))?);
    let req = Request {
        request_id: Id::new_v4(),
        base: base.clone(),
        actions: vec![Action::Done {
            items: vec![id(width - 1)],
        }],
    };
    let ((receipt, stages, publish_ns), done_ns) = submit(req.clone())?;
    assert_eq!(receipt.unlocked, [id(width)]);
    let (first, next_ns) = read(Query::Next, date)?;
    assert_eq!(first.rows[0].item.id, id(width));
    let (today, today_ns) = read(Query::Today, date)?;
    assert!(today.rows[0].ready);
    let (calendar, calendar_ns) = read(Query::Calendar { through }, date)?;
    assert_eq!(calendar, today);
    let (tomorrow, roll_ns) = read(Query::Today, through)?;
    assert!(tomorrow.rows.is_empty());
    let (same, hot_ns) = read(Query::Today, date)?;
    assert_eq!(same, today);
    let (wire, encode_ns) = timed(|| Ok(serde_json::to_vec(&today)?))?;
    let (page, page_ns) = timed(|| {
        owner.execute({
            let base = base.clone();
            move |s| s.changes(base, 1)
        })?
    })?;
    let (status, status_ns) = timed(|| owner.execute(|s| s.status())?)?;
    assert_eq!(status.published, 1);
    assert_eq!(
        status.readiness.as_ref().unwrap().refreshed_items,
        items as u64 + 2
    );
    assert_eq!(
        status.calendar.as_ref().unwrap().refreshed_items,
        items as u64 + 1
    );
    let mut head = receipt.cursor.clone();
    let mut edit_ns = vec![];
    let mut refresh_ns = vec![];
    for n in 0..5 {
        let ((edited, _, _), elapsed) = submit(Request {
            request_id: Id::new_v4(),
            base: head,
            actions: vec![Action::Edit {
                id: id(width),
                title: format!("join-{n}"),
            }],
        })?;
        head = edited.cursor;
        edit_ns.push(elapsed);
        let (next, elapsed) = read(Query::Next, date)?;
        assert_eq!(next.rows[0].item.title, format!("join-{n}"));
        refresh_ns.push(elapsed);
    }
    let (_, expired_titles_ns) = resolve("join-4".into())?;
    let (late, expired_calendar_ns) = read(Query::Today, date)?;
    assert_eq!(late.rows[0].item.title, "join-4");
    let (disk, disk_ns) = timed(|| {
        owner.execute({
            let base = base.clone();
            move |s| s.changes(base, 1)
        })?
    })?;
    assert_eq!(disk.batches, page.batches);
    let ((done, _, fan_publish_ns), fan_done_ns) = submit(Request {
        request_id: Id::new_v4(),
        base: head,
        actions: vec![Action::Done {
            items: vec![id(width)],
        }],
    })?;
    assert_eq!(done.unlocked.len(), width);
    let (unlocked, fan_next_ns) = read(Query::Next, date)?;
    assert_eq!(unlocked.rows[0].item.id, id(width + 1));
    let (final_status, _) = timed(|| owner.execute(|s| s.status())?)?;
    assert_eq!(final_status.readiness.as_ref().unwrap().rebuilds, 1);
    assert_eq!(final_status.calendar.as_ref().unwrap().rebuilds, 1);
    let titles = final_status.titles.as_ref().unwrap();
    assert_eq!(titles.rebuilds, 1);
    assert_eq!(titles.refreshed_items, items as u64 + 1);
    let (full, snapshot_ns) = timed(|| owner.execute(|s| s.handle(Command::Show))?)?;
    let (bytes, snapshot_encode_ns) = timed(|| Ok(serde_json::to_vec(&full)?))?;
    owner.shutdown()?;
    let ((db, recovery), reopen_ns) = timed(|| Workspace::profile_open(dir.path()))?;
    let owner = serve(db, 3)?;
    let (retry, retry_ns) = timed(|| owner.execute(move |s| s.submit(&req))?)?;
    assert_eq!(retry, receipt);
    let (fresh, rebuild_ns) = timed(|| {
        owner.execute(move |s| s.query(Query::Next, chrono_tz::UTC, Some(date), Some(10)))?
    })?;
    assert_eq!(fresh, unlocked);
    let (replay, replay_ns) = timed(|| owner.execute(move |s| s.changes(base, 128))?)?;
    assert_eq!(replay.batches.len(), 7);
    assert_eq!(replay.batches[0], page.batches[0]);
    assert_eq!(replay.head, fresh.cursor);
    assert_eq!(owner.execute(|s| s.status())??.published, 0);
    owner.shutdown()?;
    Ok(json!({
        "sample":sample, "unrelated":others, "width":width, "items":items,
        "start_ns":start_ns, "build_ns":build_ns, "cold_next_ns":cold_next_ns,"titles_ns":titles_ns,
        "done_ns":done_ns, "stages":stages, "publish_ns":publish_ns,
        "next_ns":next_ns,"today_ns":today_ns,"calendar_ns":calendar_ns,
        "roll_ns":roll_ns,"hot_ns":hot_ns, "encode_ns":encode_ns, "view_bytes":wire.len(),
        "page_ns":page_ns,"status_ns":status_ns,"edit_ns":edit_ns,"refresh_ns":refresh_ns,
        "expired_titles_ns":expired_titles_ns,"expired_calendar_ns":expired_calendar_ns,
        "disk_ns":disk_ns,"fan_done_ns":fan_done_ns,"fan_publish_ns":fan_publish_ns,"fan_next_ns":fan_next_ns,
        "snapshot_ns":snapshot_ns,"snapshot_encode_ns":snapshot_encode_ns,"snapshot_bytes":bytes.len(),
        "reopen_ns":reopen_ns, "recovery":recovery, "retry_ns":retry_ns,
        "rebuild_ns":rebuild_ns,"replay_ns":replay_ns,"status":final_status
    }))
}

#[test]
#[ignore = "cargo xtask bench workspace-resident"]
fn measure_workspace_resident() -> Result<()> {
    let samples = std::env::var("MCB_WORKSPACE_SAMPLES")?.parse::<usize>()?;
    ensure!(samples > 0, "samples must be positive");
    for sample in 0..samples {
        for n in 0..4 {
            let case = (sample + n) % 4;
            println!(
                "{}",
                scenario(sample + 1, [0, 2048][case & 1], [1, 512][case >> 1])?
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "cargo xtask bench workspace-board"]
fn measure_workspace_board() -> Result<()> {
    use mcbtodo_domain::{
        Edit,
        planning::{PlanRequest, PlanResponse},
    };
    let samples = std::env::var("MCB_WORKSPACE_SAMPLES")?.parse::<usize>()?;
    let date: NaiveDate = "2026-12-19".parse()?;
    for size in [32, 2048] {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::create(dir.path(), "desk")?;
        let home = db.head().root;
        let actions = (0..size)
            .map(|i| Action::Add {
                id: id(i),
                home,
                title: format!("工作 {i}"),
                requires: vec![],
            })
            .collect();
        db.submit(&Request {
            request_id: Id::new_v4(),
            base: db.head().clone(),
            actions,
        })?;
        let owner = serve(db, 64)?;
        let board = |base, day| {
            timed(|| owner.execute(move |s| s.board(chrono_tz::UTC, Some(day), base))?)
        };
        let plan = |req| {
            timed(|| {
                let PlanResponse::Plan(plan) =
                    owner.execute(move |s| s.planning(chrono_tz::UTC, req))??
                else {
                    anyhow::bail!("expected plan")
                };
                Ok(*plan)
            })
        };
        let (mut prior, _) = board(None, date)?;
        assert_eq!(prior.view.rows.len(), size);
        for sample in 0..samples {
            let (quiet, idle) = board(Some((prior.view.cursor.clone(), date)), date)?;
            assert!(!quiet.reset && quiet.view.rows.is_empty() && quiet.plans.is_none());
            let (p, draft) = plan(PlanRequest::Draft {
                source: "review".into(),
                edits: vec![
                    Edit::Schedule {
                        target: id(0).to_string(),
                        revision: None,
                        start: "2026-12-19T09:00".into(),
                        end: "10:00".into(),
                        replace: None,
                        preview: false,
                    },
                    Edit::Due {
                        target: id(0).to_string(),
                        revision: None,
                        date: Some(date),
                    },
                    Edit::Rename {
                        target: id(1).to_string(),
                        revision: None,
                        title: "later".into(),
                    },
                ],
            })?;
            let (p, preview) = plan(PlanRequest::Show { id: p.id })?;
            let mut rows = p.choices();
            rows[2].selected = false;
            let (p, revise) = plan(PlanRequest::Revise {
                id: p.id,
                proof: p.proof,
                rows,
            })?;
            let (inbox, drafts) = board(Some((prior.view.cursor, date)), date)?;
            assert!(inbox.view.rows.is_empty() && inbox.plans.is_some());
            let (p, apply) = plan(PlanRequest::Apply {
                id: p.id,
                proof: p.proof,
            })?;
            let (patch, delta) = board(Some((inbox.view.cursor, date)), date)?;
            assert_eq!(patch.view.rows.len(), 1);
            let (bytes, encode) = timed(|| Ok(serde_json::to_vec(&patch)?.len()))?;
            let (whole, full) = board(None, date)?;
            assert_eq!(whole.view.rows.len(), size);
            assert!(whole.view.rows.contains(&patch.view.rows[0]));
            let (all_bytes, full_encode) = timed(|| Ok(serde_json::to_vec(&whole)?.len()))?;
            let (next, roll) = board(Some((patch.view.cursor, date)), date.succ_opt().unwrap())?;
            assert!(next.reset && next.view.rows.iter().any(|r| r.overdue && r.yesterday));
            let (_, undo) = plan(PlanRequest::Undo {
                id: p.id,
                proof: p.proof,
            })?;
            (prior, _) = board(None, date)?;
            println!(
                "{}",
                json!({"size":size,"sample":sample,"idle":idle,"draft":draft,"preview":preview,"revise":revise,"drafts":drafts,
                "apply":apply,"delta":delta,"bytes":bytes,"encode":encode,"full":full,"all_bytes":all_bytes,"full_encode":full_encode,"roll":roll,"undo":undo})
            );
        }
    }
    Ok(())
}

/// Authorization includes the SQLite owner guard. Keep the queue, IPC,
/// setup, formatting and clock reads outside the inner loop.
#[test]
#[ignore = "cargo xtask bench scope-shell --authority"]
fn measure_workspace_authority() -> Result<()> {
    use mcbtodo_application::workspace::Resident;
    use mcbtodo_domain::workspace::access::{Admin, Caller, Right};
    let samples = std::env::var("MCB_WORKSPACE_SAMPLES")?.parse::<usize>()?;
    let dir = tempfile::tempdir()?;
    let mut app = Resident::new(Workspace::create(dir.path(), "measure")?, 64)?;
    let mut add = |name: &str| -> Result<Id> {
        let Reply::User(u) = app.handle(Command::Admin(Admin::AddUser { name: name.into() }))?
        else {
            anyhow::bail!("expected user")
        };
        Ok(u.id)
    };
    let subject = add("subject")?;
    let unrelated = add("other")?;
    let verifier = "0".repeat(64);
    app.handle(Command::Admin(Admin::Open {
        id: id(0),
        user: subject,
        verifier: verifier.clone(),
    }))?;
    let caller = || Caller {
        input: "shell".into(),
        session: Some((id(0), verifier.clone())),
    };
    let grant = |app: &mut Resident, user| -> Result<Id> {
        let Reply::Grant(g) = app.handle(Command::Admin(Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(user),
            rights: [Right::Read].into_iter().collect(),
            via: None,
        }))?
        else {
            anyhow::bail!("expected grant")
        };
        Ok(g.id)
    };
    let mut count = 0;
    const QUERIES: u128 = 64;
    for unrelated_grants in [0, 256, 4096] {
        while count < unrelated_grants {
            grant(&mut app, unrelated)?;
            count += 1;
        }
        let live = grant(&mut app, subject)?;
        for allowed in [true, false] {
            if !allowed {
                app.handle(Command::Admin(Admin::Revoke { id: live }))?;
            }
            for sample in 0..=samples {
                let start = Instant::now();
                for _ in 0..QUERIES {
                    let result = app.handle_as(caller(), Command::Head);
                    if allowed {
                        ensure!(matches!(result?, Reply::Head(_)))
                    } else {
                        ensure!(
                            result
                                .unwrap_err()
                                .to_string()
                                .contains("permission denied")
                        )
                    }
                }
                let ns = start.elapsed().as_nanos() / QUERIES;
                if sample > 0 {
                    println!(
                        "{}",
                        json!({"sample":sample,"unrelated_grants":unrelated_grants,"allowed":allowed,"queries":QUERIES,"mean_ns":ns})
                    )
                }
            }
        }
    }
    Ok(())
}
