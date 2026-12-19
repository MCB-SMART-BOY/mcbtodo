//! Compare warm-cache process recovery after an acknowledged final group.
//! Explicit exit bypasses the DB handle's destructor. No power loss is simulated.
use super::*;
use serde_json::json;
use std::{env, process::Command, time::Instant};

const CHILD: &str = "MCB_AUTHORITY_RECOVERY_CHILD";
const TEST: &str = "authority::recovery_bench::measure_recovery";
const GROUP: u64 = 256;
const ITEMS: u64 = 64;

fn image(slot: u64, version: u64) -> Result<Document> {
    let id = Id::from_u128(slot.into());
    Document::from_source(
        format!("work-items/{id}.md"),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: todo\n---\n\n# Work {slot} at {version}\n"
        ),
    )
}

fn request(parent: Cursor) -> Result<Request> {
    let v = parent.version + 1;
    let slot = (v - 1) % ITEMS + 1;
    let after = image(slot, v)?;
    let id = after.id;
    Ok(Request {
        id: Id::from_u128((1 << 64) + u128::from(v)),
        parent,
        origin: Origin::Application,
        changes: vec![Change {
            id,
            before: Some(image(slot, v.saturating_sub(ITEMS))?.digest),
            after: Some(after),
        }],
        events: if v % 8 == 1 {
            vec![Event {
                id: Id::from_u128((2 << 64) + u128::from(v)),
                document: id,
                kind: "edit".into(),
                payload: format!("{{\"version\":{v}}}"),
            }]
        } else {
            vec![]
        },
    })
}

fn writer(engine: Engine, checkpoint: bool, versions: u64) -> Result<()> {
    let dir = env::current_dir()?.join("authority");
    let identity = Identity {
        workspace: Id::from_u128(100_000),
        epoch: Id::from_u128(100_001),
        mode: Mode::Managed,
    };
    let docs = (1..=ITEMS).map(|i| image(i, 0)).collect::<Result<_>>()?;
    let mut db = Authority::create(&dir, engine, identity, docs)?;
    let initial = db.head().clone();
    let mut parent = initial.clone();
    // Identical group boundaries on both runs, including any partial group.
    for end in [versions - GROUP, versions] {
        while parent.version < end {
            let mut batch = vec![];
            for _ in 0..GROUP.min(end - parent.version) {
                let req = request(parent)?;
                parent = req.receipt()?.cursor;
                batch.push(req);
            }
            let receipts = db.submit(batch)?;
            ensure!(receipts.last().map(|r| &r.cursor) == Some(&parent));
        }
        if end != versions && checkpoint {
            db.checkpoint()?;
        }
    }
    ensure!(db.head() == &parent);
    serde_json::to_writer(File::create_new("witness")?, &(initial, parent))?;
    std::process::exit(73)
}

fn run(engine: Engine, checkpoint: bool, versions: u64, trial: u64) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let output = Command::new(env::current_exe()?)
        .args([
            "--exact",
            TEST,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .current_dir(tmp.path())
        .env_remove("MCB_AUTHORITY_EXIT")
        .env(
            CHILD,
            serde_json::to_string(&(engine, checkpoint, versions))?,
        )
        .output()?;
    ensure!(
        output.status.code() == Some(73),
        "writer {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let (initial, head): (Cursor, Cursor) =
        serde_json::from_slice(&fs::read(tmp.path().join("witness"))?)?;
    ensure!(head.version == versions && initial.version == 0);
    let dir = tmp.path().join("authority");
    let start = Instant::now();
    let mut db = Authority::open(&dir, &head)?;
    let open_ns = start.elapsed().as_nanos();
    ensure!(db.head() == &head && db.floor() == 0 && db.engine() == engine);
    let first = request(initial.clone())?;
    let expected = first.receipt()?;
    let start = Instant::now();
    let retry = db.submit(vec![first])?;
    let retry_ns = start.elapsed().as_nanos();
    ensure!(retry == [expected] && db.head() == &head);

    let tail = db.cursor(versions - GROUP)?.clone();
    let start = Instant::now();
    let page = db.read(&tail, GROUP as usize)?;
    let read_tail_ns = start.elapsed().as_nanos();
    let Page::Delta(last) = page else {
        anyhow::bail!("unexpected reset")
    };
    ensure!(last.len() == GROUP as usize);
    let mut cursor = initial;
    let mut read_all_ns = 0;
    let mut events = vec![];
    while cursor.version < versions {
        let start = Instant::now();
        let page = db.read(&cursor, GROUP as usize)?;
        read_all_ns += start.elapsed().as_nanos();
        let Page::Delta(batch) = page else {
            anyhow::bail!("unexpected reset")
        };
        ensure!(!batch.is_empty() && batch.len() <= GROUP as usize);
        for commit in batch {
            let req = request(cursor)?;
            let receipt = req.receipt()?;
            ensure!(commit.request == req && commit.receipt == receipt);
            cursor = receipt.cursor;
            if cursor.version > tail.version {
                ensure!(commit == last[(cursor.version - tail.version - 1) as usize]);
            }
            events.extend(req.events);
        }
    }
    ensure!(cursor == head && db.head() == &head);
    ensure!(db.events().len() == events.len() && db.ordered_events().eq(&events));
    ensure!(db.documents().len() == ITEMS as usize);
    for slot in 1..=ITEMS {
        let doc = image(slot, versions - (versions - slot) % ITEMS)?;
        ensure!(db.documents().get(&doc.id) == Some(&doc));
    }
    println!(
        "{}",
        json!({
            "engine": engine, "versions": versions, "group": GROUP, "items": ITEMS,
            "trial": trial, "checkpoint_at": checkpoint.then_some(tail.version),
            "events": events.len(), "head": head.digest, "open_ns": open_ns,
            "retry_ns": retry_ns, "read_tail_ns": read_tail_ns, "read_all_ns": read_all_ns
        })
    );
    Ok(())
}

#[test]
#[ignore = "explicit long history process restart benchmark"]
fn measure_recovery() -> Result<()> {
    if let Ok(args) = env::var(CHILD) {
        let (engine, checkpoint, versions) = serde_json::from_str(&args)?;
        return writer(engine, checkpoint, versions);
    }
    let trials: u64 = env::var("MCB_AUTHORITY_TRIALS")
        .unwrap_or_else(|_| "1".into())
        .parse()?;
    let versions: u64 = env::var("MCB_AUTHORITY_VERSIONS")
        .unwrap_or_else(|_| "10000".into())
        .parse()?;
    ensure!(
        trials > 0 && versions > GROUP,
        "need positive trials and >256 versions"
    );
    let mut cases = [
        (Engine::Sqlite, false),
        (Engine::Log, false),
        (Engine::Sqlite, true),
        (Engine::Log, true),
    ];
    // Start a fresh line after the test harness prefix.
    println!();
    for trial in 1..=trials {
        for (engine, checkpoint) in cases {
            run(engine, checkpoint, versions, trial)?;
        }
        cases.rotate_left(1);
    }
    Ok(())
}
