//! Real local root and SQLite I/O. Reopening replaces the owner in this process.
//! No CLI, IPC, cold-cache or physical power-loss costs are implied.
#![cfg(unix)]

use anyhow::{Result, ensure};
use mcbtodo_application::workspace::Workspace;
use mcbtodo_domain::{
    Id, WorkItemStatus,
    workspace::{Action, Member, RelationKind, Request},
};
use serde_json::{Value, json};
use std::time::Instant;

const HOME: Id = Id::from_u128(10);
const NOTE: Id = Id::from_u128(20);
const ORIGINAL: &str = "# Shared scope notes\n";
const REVISED: &str = "# Shared scope notes\n\nReview the results.\n";

fn put(text: &str) -> Action {
    Action::Put {
        id: NOTE,
        home: HOME,
        media: "text/markdown".into(),
        text: text.into(),
    }
}

fn request(db: &Workspace, actions: Vec<Action>) -> Request {
    Request {
        request_id: Id::new_v4(),
        base: db.head().clone(),
        actions,
    }
}

fn timed<T>(op: impl FnOnce() -> Result<T>) -> Result<(T, u128)> {
    let start = Instant::now();
    let value = op()?;
    Ok((value, start.elapsed().as_nanos()))
}

fn ids(start: u128, count: usize) -> Vec<Id> {
    (start..start + count as u128).map(Id::from_u128).collect()
}

fn measure(sample: usize, unrelated: usize, batch: usize, fan_out: usize) -> Result<Value> {
    let tmp = tempfile::tempdir()?;
    let (mut db, create_ns) = timed(|| Workspace::create(tmp.path(), "Lab"))?;
    assert_eq!(db.head().seq, 0);
    let root = db.head().root;
    // Deliberately choose decreasing IDs for the chain: sorting the request
    // by ID alone would complete the last stage before its prerequisites.
    let mut chain = ids(100, batch);
    chain.reverse();
    let leaves = ids(2000, fan_out);
    let others = ids(3000, unrelated);
    let mut actions = vec![Action::Scope {
        id: HOME,
        home: root,
        name: "Research".into(),
        project: Some(Default::default()),
    }];
    let mut add = |id, previous: Option<Id>| {
        actions.push(Action::Add {
            id,
            home: HOME,
            title: format!("Step {id}"),
            requires: previous.into_iter().collect(),
        });
    };
    let mut parent = None;
    for &id in &chain {
        add(id, parent);
        parent = Some(id);
    }
    for &id in &leaves {
        add(id, parent);
    }
    for &id in &others {
        add(id, None);
    }
    actions.extend([
        Action::Collect {
            scope: root,
            item: chain[0],
        },
        put(ORIGINAL),
        Action::Link {
            id: Id::from_u128(30),
            item: chain[0],
            resource: NOTE,
        },
        Action::Link {
            id: Id::from_u128(31),
            item: leaves[0],
            resource: NOTE,
        },
    ]);
    let seed = request(&db, actions);
    let ((seed_receipt, seed_stages), seed_ns) = timed(|| db.profile(&seed))?;
    assert_eq!(seed_receipt.cursor.seq, 1);
    let initial = db.snapshot()?;
    assert_eq!(initial.items.len(), unrelated + batch + fan_out);
    assert_eq!(initial.scopes.len(), 2);
    assert_eq!(
        initial.members,
        [Member {
            scope: root,
            item: chain[0]
        }]
    );
    assert_eq!(initial.relations.len(), batch - 1 + fan_out + 2);
    assert_eq!(
        initial
            .relations
            .iter()
            .filter(|r| r.kind == RelationKind::Describes)
            .count(),
        2
    );
    assert_eq!(initial.resources.len(), 1);
    assert!(initial.events.is_empty());
    let revision = initial.resources[0].revision;

    let revise = request(&db, vec![put(REVISED)]);
    let ((updated, revise_stages), revise_ns) = timed(|| db.profile(&revise))?;
    assert_eq!(updated.cursor.seq, 2);
    let mut items = chain.iter().copied().rev().collect::<Vec<_>>();
    items.push(chain[0]);
    let done = request(&db, vec![Action::Done { items }]);
    let ((lost, done_stages), done_ns) = timed(|| db.profile(&done))?;
    // Discard even the commit ID. The client only knows its original intent.
    drop(lost);
    let close = Instant::now();
    drop(db);
    let close_ns = close.elapsed().as_nanos();
    let ((mut db, reopen_stages), reopen_ns) = timed(|| Workspace::profile_open(tmp.path()))?;
    let ((reply, retry_stages), retry_ns) = timed(|| db.profile(&done))?;
    let (stored, receipt_ns) = timed(|| db.receipt(done.request_id))?;
    assert_eq!(stored.as_ref(), Some(&reply));
    assert_eq!(db.head(), &reply.cursor);
    assert_eq!(reply.cursor.seq, 3);
    assert_eq!(reply.request_id, done.request_id);
    assert_eq!(reply.completed, chain);
    assert_eq!(reply.unlocked, leaves);
    assert_eq!(reply.events.len(), batch);
    for (event, &id) in reply.events.iter().zip(&chain) {
        assert_eq!(
            (event.seq, event.item, event.status),
            (3, id, WorkItemStatus::Completed)
        );
    }
    let (committed, snapshot_ns) = timed(|| db.snapshot())?;
    assert_eq!(committed.events, reply.events);
    assert_eq!(committed.relations, initial.relations);
    assert_eq!(committed.members, initial.members);
    assert_eq!(committed.resources.len(), 1);
    assert_ne!(committed.resources[0].revision, revision);
    let (old, read_previous_ns) = timed(|| db.read(NOTE, Some(revision)))?;
    let (current, read_latest_ns) = timed(|| db.read(NOTE, None))?;
    assert_eq!(old, ORIGINAL.as_bytes());
    assert_eq!(current, REVISED.as_bytes());
    assert_eq!(committed.items.len(), initial.items.len());
    for item in &committed.items {
        let expected = if chain.contains(&item.id) {
            WorkItemStatus::Completed
        } else {
            WorkItemStatus::Todo
        };
        assert_eq!(item.status, expected);
        assert_eq!(item.home, HOME);
    }

    let undo = request(
        &db,
        vec![Action::Undo {
            commit: reply.commit.unwrap(),
        }],
    );
    let ((reversed, undo_stages), undo_ns) = timed(|| db.profile(&undo))?;
    let expected: Vec<_> = chain.iter().rev().copied().collect();
    assert_eq!(reversed.reopened, expected);
    assert_eq!(reversed.events.len(), batch);
    assert_eq!(reversed.cursor.seq, 4);
    for (event, &id) in reversed.events.iter().zip(&expected) {
        assert_eq!(
            (event.seq, event.item, event.status),
            (4, id, WorkItemStatus::Todo)
        );
    }
    drop(db);
    let (mut db, reopen_undo_ns) = timed(|| Workspace::open(tmp.path()))?;
    assert_eq!(db.submit(&done)?, reply);
    assert_eq!(db.submit(&undo)?, reversed);
    let final_state = db.snapshot()?;
    assert_eq!(final_state.cursor, reversed.cursor);
    assert_eq!(final_state.events, [reply.events, reversed.events].concat());
    assert_eq!(final_state.resources, committed.resources);
    assert_eq!(final_state.relations, initial.relations);
    assert_eq!(final_state.members, initial.members);
    assert_eq!(final_state.items.len(), initial.items.len());
    for (item, prior) in final_state.items.iter().zip(&initial.items) {
        let mut expected = prior.clone();
        if chain.contains(&prior.id) {
            expected.rev += 2;
        }
        assert_eq!(item, &expected);
    }
    let control = tmp.path().join(".mcb");
    let size = |file: &str| -> Result<u64> { Ok(control.join(file).metadata()?.len()) };
    let content_bytes = std::fs::read_dir(control.join("objects/sha256"))?
        .try_fold(0u64, |n, e| -> Result<u64> { Ok(n + e?.metadata()?.len()) })?;
    Ok(json!({
        "sqlite_bytes":size("workspace.sqlite3")?, "wal_bytes":size("workspace.sqlite3-wal")?,
        "shm_bytes":size("workspace.sqlite3-shm")?, "content_bytes":content_bytes,
        "sample":sample, "unrelated":unrelated, "batch":batch, "fan_out":fan_out,
        "items":initial.items.len(), "relations":initial.relations.len(),
        "events":final_state.events.len(), "unlocked":reply.unlocked.len(),
        "create_ns":create_ns, "seed_ns":seed_ns, "revise_ns":revise_ns,
        "done_ns":done_ns, "close_ns":close_ns, "reopen_ns":reopen_ns,
        "retry_ns":retry_ns, "receipt_ns":receipt_ns, "snapshot_ns":snapshot_ns,
        "read_previous_ns":read_previous_ns, "read_latest_ns":read_latest_ns,
        "undo_ns":undo_ns, "reopen_undo_ns":reopen_undo_ns,
        "stages":{
            "seed":seed_stages, "revise":revise_stages, "done":done_stages,
            "retry":retry_stages, "undo":undo_stages, "reopen":reopen_stages
        }
    }))
}

#[test]
#[ignore = "cargo xtask bench workspace-commit"]
fn measure_workspace_commit() -> Result<()> {
    let samples: usize = std::env::var("MCB_WORKSPACE_SAMPLES")?.parse()?;
    ensure!(samples > 0, "expected at least one sample");
    for sample in 0..samples {
        for offset in 0..8 {
            let case = (offset + sample) % 8;
            println!(
                "{}",
                measure(
                    sample + 1,
                    [1, 1024][case & 1],
                    [1, 64][(case >> 1) & 1],
                    [1, 256][case >> 2]
                )?
            );
        }
    }
    Ok(())
}

/// Compare a formerly verified owner re-reading blobs to streaming them
/// straight into the backup during the same mandatory opening pass.
#[test]
#[ignore = "cargo xtask bench workspace-recovery"]
fn measure_workspace_recovery() -> Result<()> {
    let samples: usize = std::env::var("MCB_WORKSPACE_SAMPLES")?.parse()?;
    ensure!(samples > 0, "expected at least one sample");
    for sample in 0..samples {
        for case in 0..3 {
            let (items, bytes) =
                [(16, 128), (2048, 128), (16, 4 * 1024 * 1024)][(case + sample) % 3];
            let tmp = tempfile::tempdir()?;
            let root = tmp.path().join("src");
            let mut ws = Workspace::create(&root, "Recovery")?;
            let scope = ws.head().root;
            let mut actions = vec![Action::Scope {
                id: HOME,
                home: scope,
                name: "Docs".into(),
                project: None,
            }];
            for id in ids(100, items) {
                actions.push(Action::Add {
                    id,
                    home: HOME,
                    title: format!("prepare {id}"),
                    requires: vec![],
                });
            }
            // Avoid compressing a benchmark of filesystem I/O into a few pages.
            let mut rng = 3948921u32;
            let mut text = || -> String {
                (0..bytes)
                    .map(|_| {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        (32 + (rng % 95) as u8) as char
                    })
                    .collect()
            };
            let original = text();
            let revised = text();
            actions.push(put(&original));
            ws.submit(&request(&ws, actions))?;
            let revision = ws.resource(NOTE)?.unwrap().revision;
            ws.submit(&request(&ws, vec![put(&revised)]))?;
            let item = Id::from_u128(100);
            let done = ws.submit(&request(&ws, vec![Action::Done { items: vec![item] }]))?;
            let noop = ws.submit(&request(&ws, vec![Action::Done { items: vec![item] }]))?;
            ensure!(noop.commit.is_none() && done.cursor == noop.cursor);
            drop(ws);
            std::fs::write(root.join("draft.md"), "draft")?;
            let archive = tmp.path().join("archive");
            let second = tmp.path().join("reference");
            let direct = || timed(|| Workspace::backup_root(&root, &archive));
            let reference = || timed(|| Workspace::open(&root)?.backup(&second));
            let ((info, capture_ns), (alternative, two_pass_ns)) = if (sample + case) % 2 == 0 {
                (direct()?, reference()?)
            } else {
                let baseline = reference()?;
                (direct()?, baseline)
            };
            ensure!(
                info == alternative && info.objects == 2 && info.object_bytes == 2 * bytes as u64
            );
            let (trial, verify_ns) = timed(|| Workspace::verify_backup(&archive))?;
            let target = tmp.path().join("restored");
            let (restored, restore_ns) = timed(|| Workspace::restore(&archive, &target))?;
            let ((recovered, reopen), reopen_ns) = timed(|| Workspace::profile_open(&target))?;
            ensure!(info == trial && restored.snapshot == trial);
            ensure!(
                recovered.head() == &restored.head
                    && restored.head.root == scope
                    && restored.head.epoch != noop.cursor.epoch
                    && restored.head.seq == noop.cursor.seq + 1
            );
            ensure!(
                recovered.receipt(noop.request_id)? == Some(noop)
                    && recovered.receipt(done.request_id)? == Some(done)
            );
            ensure!(recovered.read(NOTE, Some(revision))? == original.as_bytes());
            ensure!(recovered.read(NOTE, None)? == revised.as_bytes());
            ensure!(std::fs::read(target.join("draft.md"))? == b"draft");
            ensure!(recovered.snapshot()?.items.len() == items);
            let sqlite_bytes = archive.join("workspace.sqlite3").metadata()?.len();
            println!(
                "{}",
                json!({"sample":sample+1,"items":items,"object_bytes":info.object_bytes,"sqlite_bytes":sqlite_bytes,
                "capture_ns":capture_ns,"two_pass_ns":two_pass_ns,"verify_ns":verify_ns,"restore_ns":restore_ns,
                "reopen_ns":reopen_ns,"reopen":reopen})
            );
        }
    }
    Ok(())
}
