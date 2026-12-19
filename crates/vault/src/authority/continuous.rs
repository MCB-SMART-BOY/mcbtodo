//! Continuous, durable writes against two independent temporary workspaces.
//! See the README for how submission, reader catch-up and maintenance differ.
//! No user path or implicit heavy run via `cargo test --all-targets`.
use super::{
    Authority, Change, Commit, Cursor, Document, Engine, Event, Identity, Mode, Origin, Page,
    Receipt, Request,
};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_domain::Id;
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeMap, env, fs, path::Path, time::Instant};

const ITEMS: u64 = 256;
const PAGE: usize = 256;
const LAGS: [u64; 3] = [1, 100, 10_000];

fn ns(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

fn item(slot: u64) -> Id {
    Id::from_u128(slot.into())
}

fn path(slot: u64) -> String {
    format!("work-items/{}.md", item(slot))
}

// v=0 is the initial image. Only the last item gains/loses a dependency
// each cycle. The graph is always acyclic and no target repeats in a group.
fn source(slot: u64, v: u64) -> String {
    let progress = v != 0 && ((v - 1) / ITEMS).is_multiple_of(2);
    let status = if progress { "in_progress" } else { "todo" };
    let deps = if progress && slot == ITEMS {
        item(1).to_string()
    } else {
        String::new()
    };
    format!(
        "---\nschema: mcbtodo.work-item/v2\nid: {}\nstatus: {status}\ndepends_on: [{deps}]\n---\n\n# Work {slot} at {v}\n\nExact body for version {v}.\n",
        item(slot)
    )
}

fn image(slot: u64, head: u64) -> Result<Document> {
    let v = if slot > head {
        0
    } else {
        head - (head - slot) % ITEMS
    };
    Document::from_source(path(slot), source(slot, v))
}

fn documents(head: u64) -> Result<BTreeMap<Id, Document>> {
    (1..=ITEMS)
        .map(|slot| Ok((item(slot), image(slot, head)?)))
        .collect()
}

fn event(v: u64) -> Event {
    Event {
        id: Id::from_u128((2 << 64) + u128::from(v)),
        document: item((v - 1) % ITEMS + 1),
        kind: "edit".into(),
        payload: format!("{{\"version\":{v}}}"),
    }
}

fn events(head: u64) -> BTreeMap<Id, Event> {
    (1..=head)
        .step_by(8)
        .map(|v| {
            let fact = event(v);
            (fact.id, fact)
        })
        .collect()
}

#[derive(Default, Serialize)]
struct Stage {
    editor_ns: u64,
    read_ns: u64,
    prepare_ns: u64,
    submit_ns: u64,
    versions: u64,
}

struct Workload {
    origin: Origin,
    cursors: BTreeMap<u64, Cursor>,
    first: Option<Commit>,
}

impl Workload {
    fn write(&mut self, db: &mut Authority, fixture: &Path, count: u64) -> Result<Stage> {
        let mut stage = Stage {
            versions: count,
            ..Default::default()
        };
        let mut requests = Vec::with_capacity(count as usize);
        let mut expected = Vec::with_capacity(count as usize);
        let mut parent = db.head().clone();
        for _ in 0..count {
            let v = parent.version + 1;
            let slot = (v - 1) % ITEMS + 1;
            let id = item(slot);
            let relative = path(slot);
            let mut text = source(slot, v);
            if self.origin == Origin::External {
                // An ordinary editor updates a known path. Neither editor
                // time nor a separate durable projection is part of submit.
                let target = fixture.join(&relative);
                let start = Instant::now();
                fs::write(&target, &text)?;
                stage.editor_ns += ns(start);
                let start = Instant::now();
                text = fs::read_to_string(target)?;
                stage.read_ns += ns(start);
            }
            let start = Instant::now();
            let req = Request {
                id: Id::from_u128((1 << 64) + u128::from(v)),
                parent,
                origin: self.origin,
                changes: vec![Change {
                    id,
                    before: Some(db.documents()[&id].digest.clone()),
                    after: Some(Document::from_source(relative, text)?),
                }],
                events: if v % 8 == 1 { vec![event(v)] } else { vec![] },
            };
            let candidate = req.receipt()?;
            parent = candidate.cursor.clone();
            stage.prepare_ns += ns(start);
            if self.first.is_none() {
                self.first = Some(Commit {
                    request: req.clone(),
                    receipt: candidate.clone(),
                });
            }
            requests.push(req);
            expected.push(candidate);
        }
        let start = Instant::now();
        let actual = db.submit(requests)?;
        stage.submit_ns = ns(start);
        ensure!(
            actual == expected && db.head() == &parent,
            "wrong durable acknowledgement"
        );
        for Receipt { cursor, .. } in actual {
            self.cursors.insert(cursor.version, cursor);
        }
        Ok(stage)
    }
}

// Each independent reader starts with the exact state at its own cursor,
// reconstructed from the workload definition outside the timed operation.
struct Reader {
    head: Cursor,
    docs: BTreeMap<Id, Document>,
    events: BTreeMap<Id, Event>,
}

impl Reader {
    fn at(head: Cursor) -> Result<Self> {
        Ok(Self {
            docs: documents(head.version)?,
            events: events(head.version),
            head,
        })
    }

    fn consume(&mut self, page: Page) -> Result<()> {
        match page {
            Page::Delta(commits) => {
                ensure!(!commits.is_empty() && commits.len() <= PAGE, "bad page");
                for Commit { request, receipt } in commits {
                    ensure!(request.parent == self.head);
                    ensure!(receipt.cursor.version == self.head.version + 1);
                    for change in request.changes {
                        let dest = self.docs.get_mut(&change.id).context("unknown work")?;
                        ensure!(change.before.as_ref() == Some(&dest.digest));
                        *dest = change.after.context("unexpected deletion")?;
                    }
                    for fact in request.events {
                        ensure!(
                            self.events.insert(fact.id, fact).is_none(),
                            "duplicate event"
                        );
                    }
                    self.head = receipt.cursor;
                }
            }
            Page::Reset {
                head,
                documents,
                events,
            } => {
                ensure!(documents.len() as u64 == ITEMS);
                ensure!(events.len() as u64 == head.version.div_ceil(8));
                self.docs = documents.into_iter().map(|d| (d.id, d)).collect();
                self.events = events.into_iter().map(|e| (e.id, e)).collect();
                self.head = head;
            }
        }
        Ok(())
    }

    fn catch_up(
        mut self,
        db: &mut Authority,
        final_state: &Self,
        floor: u64,
        view: bool,
    ) -> Result<serde_json::Value> {
        let from = self.head.version;
        let reset = from < floor || (view && final_state.head.version - from > PAGE as u64);
        let mut pages = 0;
        let mut read_ns = 0;
        let mut apply_ns = 0;
        while self.head.version < final_state.head.version {
            let start = Instant::now();
            let page = if view {
                db.read_view(&self.head, PAGE)?
            } else {
                db.read(&self.head, PAGE)?
            };
            read_ns += ns(start);
            ensure!(matches!(page, Page::Reset { .. }) == reset);
            let start = Instant::now();
            self.consume(page)?;
            apply_ns += ns(start);
            pages += 1;
            ensure!(self.head == final_state.head || self.head.version < final_state.head.version);
        }
        ensure!(
            self.head == final_state.head
                && self.docs == final_state.docs
                && self.events == final_state.events,
            "reader diverged"
        );
        ensure!(matches!(db.read(&self.head, PAGE)?, Page::Delta(d) if d.is_empty()));
        Ok(
            json!({"lag":self.head.version-from,"pages":pages,"reset":reset,
                  "read_ns":read_ns,"apply_ns":apply_ns}),
        )
    }

    fn verify(&self, db: &Authority) -> Result<()> {
        ensure!(
            db.head() == &self.head && db.documents() == &self.docs && db.events() == &self.events,
            "independent state mismatch"
        );
        Ok(())
    }
}

#[derive(Default, Serialize)]
struct Bytes {
    logical: u64,
    allocated: u64,
}

// Include the live WAL, shared memory and any retained checkpoints. The
// editor's input files are a separate tree. No estimate of device writes.
fn storage(dir: &Path) -> Result<serde_json::Value> {
    let mut files = BTreeMap::new();
    let mut total = Bytes::default();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        ensure!(meta.is_file(), "unaccounted storage: {:?}", entry.path());
        let bytes = Bytes {
            logical: meta.len(),
            allocated: std::os::unix::fs::MetadataExt::blocks(&meta) * 512,
        };
        total.logical += bytes.logical;
        total.allocated += bytes.allocated;
        files.insert(entry.file_name().into_string().unwrap(), bytes);
    }
    Ok(json!({"total":total,"files":files}))
}

fn retry(db: &mut Authority, first: &Commit) -> Result<u64> {
    let prior = db.head().clone();
    let duplicate = vec![first.request.clone()];
    let start = Instant::now();
    let result = db.submit(duplicate)?;
    let cost = ns(start);
    ensure!(result.as_slice() == std::slice::from_ref(&first.receipt) && db.head() == &prior);
    Ok(cost)
}

fn maintain(
    dir: &Path,
    mut db: Authority,
    compact: bool,
    workload: &Workload,
    expected: &Reader,
) -> Result<(Authority, serde_json::Value)> {
    let start = Instant::now();
    if compact {
        db.compact()?;
    } else {
        db.checkpoint()?;
    }
    let maintenance_ns = ns(start);
    let files = storage(dir)?;
    let start = Instant::now();
    drop(db);
    let close_ns = ns(start);
    let start = Instant::now();
    let mut db = Authority::open(dir, &expected.head)?;
    let open_ns = ns(start);
    expected.verify(&db)?;
    let floor = if compact { expected.head.version } else { 0 };
    ensure!(db.floor() == floor);
    let retry_ns = retry(&mut db, workload.first.as_ref().unwrap())?;
    for (v, cursor) in &workload.cursors {
        ensure!(db.cursor(*v)? == cursor, "lost receipt at {v}");
    }
    let after = expected.head.version.saturating_sub(LAGS[2]);
    let reader = Reader::at(workload.cursors[&after].clone())?;
    let catch_up = reader.catch_up(&mut db, expected, floor, false)?;
    Ok((
        db,
        json!({"maintenance_ns":maintenance_ns,"storage":files,
                   "close_ns":close_ns,"open_ns":open_ns,"floor":floor,
                   "retry_ns":retry_ns,"catch_up":catch_up}),
    ))
}

fn summary(stages: &[Stage]) -> serde_json::Value {
    let mut costs: Vec<_> = stages.iter().map(|s| s.submit_ns).collect();
    costs.sort_unstable();
    let p = |percent: usize| costs[(percent * costs.len()).div_ceil(100) - 1];
    let versions: u64 = stages.iter().map(|s| s.versions).sum();
    let submitted: u64 = costs.iter().sum();
    let sum = |field: fn(&Stage) -> u64| stages.iter().map(field).sum::<u64>();
    json!({"versions":versions, "groups":stages.len(),
           "editor_ns":sum(|s|s.editor_ns),"read_ns":sum(|s|s.read_ns),
           "prepare_ns":sum(|s|s.prepare_ns),"submit_ns":submitted,
           "amortized_ns":submitted as f64 / versions as f64,
           "group_p50_ns":p(50),"group_p95_ns":p(95),"group_max_ns":p(100)})
}

fn run(engine: Engine, mode: Mode, versions: u64, group: u64, round: usize) -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("authority");
    let fixture = root.path().join("editor");
    let initial = documents(0)?;
    let origin = if mode == Mode::Open {
        fs::create_dir_all(fixture.join("work-items"))?;
        for doc in initial.values() {
            fs::write(fixture.join(&doc.path), &doc.source)?;
        }
        Origin::External
    } else {
        Origin::Application
    };
    let identity = Identity {
        workspace: Id::from_u128(100_000),
        epoch: Id::from_u128(100_001),
        mode,
    };
    let seed = initial.into_values().collect();
    let start = Instant::now();
    let mut db = Authority::create(&dir, engine, identity, seed)?;
    let create_ns = ns(start);
    ensure!(db.head().version == 0 && db.head().identity == identity);
    let mut workload = Workload {
        origin,
        cursors: BTreeMap::from([(0, db.head().clone())]),
        first: None,
    };
    let mut end = 0;
    for to in [1_000, 10_000, 100_000, versions] {
        if to <= end || to > versions {
            continue;
        }
        let from = end;
        let initial_storage = storage(&dir)?;
        let mut stages = Vec::new();
        while end < to {
            let count = group.min(to - end);
            stages.push(workload.write(&mut db, &fixture, count)?);
            end += count;
        }
        let before = storage(&dir)?;
        let retry_ns = retry(&mut db, workload.first.as_ref().unwrap())?;
        let expected = Reader::at(workload.cursors[&to].clone())?;
        expected.verify(&db)?;
        if origin == Origin::External {
            for doc in expected.docs.values() {
                ensure!(fs::read_to_string(fixture.join(&doc.path))? == doc.source);
            }
        }
        let readers = LAGS
            .into_iter()
            .map(|lag| {
                let cursor = &workload.cursors[&to.saturating_sub(lag)];
                Reader::at(cursor.clone())?.catch_up(&mut db, &expected, 0, false)
            })
            .collect::<Result<Vec<_>>>()?;
        let view = Reader::at(workload.cursors[&to.saturating_sub(LAGS[2])].clone())?
            .catch_up(&mut db, &expected, 0, true)?;
        let checkpoint;
        (db, checkpoint) = maintain(&dir, db, false, &workload, &expected)?;
        let mut compact = None;
        if end == versions {
            let (after, stats) = maintain(&dir, db, true, &workload, &expected)?;
            db = after;
            compact = Some(stats);
        }
        println!(
            "{}",
            json!({"round":round, "engine":engine, "mode":mode,
            "items":ITEMS, "group":group,"from":from,"to":to,
            "create_ns":create_ns, "head":expected.head.digest, "page_size":PAGE,
            "events":expected.events.len(),"edges_changed":to/ITEMS - from/ITEMS,
            "initial_storage":initial_storage, "written_storage":before,
            "retry_ns":retry_ns,"readers":readers,"view":view,
            "checkpoint":checkpoint,"compact":compact,
            "window":summary(&stages),"samples":stages})
        );
    }
    Ok(())
}

#[test]
#[ignore = "long history comparison, use cargo xtask bench authority"]
fn measure() -> Result<()> {
    let versions: u64 = env::var("MCB_AUTHORITY_VERSIONS")?.parse()?;
    let group: u64 = env::var("MCB_AUTHORITY_GROUP")?.parse()?;
    let rounds: usize = env::var("MCB_AUTHORITY_ROUNDS")?.parse()?;
    ensure!(versions > 0 && rounds > 0 && (1..=ITEMS).contains(&group));
    let filter = env::var("MCB_AUTHORITY_FILTER")?;
    let filter = filter.as_str();
    let mut cases: Vec<_> = [
        ("sqlite", "open", Engine::Sqlite, Mode::Open),
        ("log", "open", Engine::Log, Mode::Open),
        ("log", "managed", Engine::Log, Mode::Managed),
        ("sqlite", "managed", Engine::Sqlite, Mode::Managed),
    ]
    .into_iter()
    .filter(|(backend, mode, _, _)| {
        ["all", *backend, *mode].contains(&filter) || format!("{backend}-{mode}") == filter
    })
    .collect();
    if cases.is_empty() {
        bail!("unknown authority filter {filter}");
    }
    for round in 1..=rounds {
        for &(_, _, engine, mode) in &cases {
            run(engine, mode, versions, group, round)?;
        }
        if cases.len() > 1 {
            cases.rotate_left(1);
        }
    }
    Ok(())
}
