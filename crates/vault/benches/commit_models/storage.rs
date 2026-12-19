//! One durable parent checkpoint, at most one subsequent commit in a trial.
//! The independent reader validates the full frame, including exact event
//! identities, and refuses a damaged suffix instead of guessing a safe offset.
use super::*;

pub(super) struct Store {
    pub root: PathBuf,
    pub model: Model,
    journal: Option<CompletionJournal>,
    typed: Option<Connection>,
}

fn encode(frame: &Frame) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(frame)?;
    let mut record = (payload.len() as u64).to_le_bytes().to_vec();
    record.extend(Sha256::digest(&payload));
    record.extend(payload);
    Ok(record)
}

fn decode(record: &[u8]) -> Result<Frame> {
    ensure!(record.len() >= 40, "truncated header");
    let len = u64::from_le_bytes(record[..8].try_into()?);
    let payload = &record[40..];
    ensure!(len == payload.len() as u64, "torn or extra frame");
    ensure!(
        record[8..40] == Sha256::digest(payload)[..],
        "damaged frame"
    );
    Ok(serde_json::from_slice(payload)?)
}

fn event_base() -> Result<CompletionBase> {
    // All transient journal trials have the empty checkpoint as parent.
    Ok(serde_json::from_value(json!({"sequence":0, "event":null}))?)
}
fn facts(frame: &Frame) -> Vec<CompletionFact> {
    frame.changes.iter().map(|row| row.fact.clone()).collect()
}

impl Store {
    pub fn init(root: &Path, model: Model, frame: &Frame) -> Result<Self> {
        fs::create_dir(root.join("units"))?;
        for row in &frame.changes {
            fs::write(row.path(root), row.before())?;
        }
        // Initial materialization is outside the timed trial. Synchronize
        // the starting checkpoint before any child can be interrupted.
        std::thread::scope(|scope| {
            frame
                .changes
                .iter()
                .map(|row| scope.spawn(move || File::open(row.path(root))?.sync_all()))
                .collect::<Vec<_>>()
                .into_iter()
                .try_for_each(|h| h.join().unwrap())
        })?;
        sync_dir(&root.join("units"))?;
        if model == Append {
            create(&root.join("log"), &[])?.sync_all()?;
        }
        if !model.transient() {
            create(&root.join("cursor"), b"0")?.sync_all()?;
        }
        let store = Self::connect(root, model, true)?;
        if let Some(db) = &store.typed {
            db.execute_batch("
              CREATE TABLE documents(id TEXT PRIMARY KEY, status TEXT NOT NULL, markdown TEXT NOT NULL) STRICT;
              CREATE TABLE commits(version INTEGER PRIMARY KEY, workspace TEXT, tx TEXT UNIQUE, checksum TEXT) STRICT;
              CREATE TABLE events(seq INTEGER PRIMARY KEY, event_id TEXT UNIQUE, unit TEXT UNIQUE, fact TEXT) STRICT;
            ")?;
            let tx = db.unchecked_transaction()?;
            for row in &frame.changes {
                tx.execute(
                    "INSERT INTO documents VALUES (?,'todo',?)",
                    params![row.fact.event.work_unit_id.to_string(), row.before()],
                )?;
            }
            tx.commit()?;
        }
        sync_dir(root)?;
        Ok(store)
    }

    pub fn connect(root: &Path, model: Model, init: bool) -> Result<Self> {
        let typed = if model == Typed {
            let conn = if init {
                Connection::open(root.join("typed"))?
            } else {
                Connection::open_with_flags(
                    root.join("typed"),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?
            };
            if init {
                conn.execute_batch("PRAGMA journal_mode=WAL")?;
            }
            let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
            ensure!(mode == "wal");
            conn.execute_batch("PRAGMA synchronous=FULL")?;
            Some(conn)
        } else {
            None
        };
        let journal = if model.transient() {
            Some(if init {
                CompletionJournal::open(root, true)?.unwrap()
            } else {
                CompletionJournal::open_for_recovery(root)?
            })
        } else {
            None
        };
        Ok(Self {
            root: root.to_owned(),
            model,
            typed,
            journal,
        })
    }

    pub fn decide(&self, frame: &Frame, stop: &str) -> Result<()> {
        if let Some(db) = &self.typed {
            let tx = db.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO commits VALUES(?,?,?,?)",
                params![
                    frame.version,
                    frame.workspace.to_string(),
                    frame.tx.to_string(),
                    digest(serde_json::to_vec(frame)?)
                ],
            )?;
            let mut update = tx.prepare("UPDATE documents SET status='completed',markdown=? WHERE id=? AND status='todo' AND markdown=?")?;
            let mut insert = tx.prepare("INSERT INTO events(event_id,unit,fact) VALUES (?,?,?)")?;
            for row in &frame.changes {
                let id = row.fact.event.work_unit_id.to_string();
                ensure!(update.execute(params![row.markdown, id, row.before()])? == 1);
                insert.execute(params![
                    row.fact.event.event_id.to_string(),
                    id,
                    serde_json::to_string(&row.fact)?
                ])?;
                cut(stop, "partial");
            }
            drop((update, insert));
            tx.commit()?;
        } else {
            let data = encode(frame)?;
            if self.model == Append {
                let mut f = File::options().append(true).open(self.root.join("log"))?;
                ensure!(f.metadata()?.len() == 0, "existing frame");
                f.write_all(&data[..data.len() / 2])?;
                cut(stop, "partial");
                f.write_all(&data[data.len() / 2..])?;
                f.sync_all()?;
            } else {
                let tmp = self.root.join("record.new");
                create(&tmp, &data)?.sync_all()?;
                cut(stop, "partial");
                fs::rename(tmp, self.root.join("record"))?;
                sync_dir(&self.root)?;
            }
        }
        Ok(())
    }

    fn read(&self) -> Result<Option<Frame>> {
        if let Some(db) = &self.typed {
            let n: i64 = db.query_row("SELECT COUNT(*) FROM commits", [], |r| r.get(0))?;
            if n == 0 {
                let n: i64 = db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
                ensure!(n == 0);
                return Ok(None);
            }
            ensure!(n == 1, "unexpected extra commit");
            let (version, workspace, tx, hash): (i64, String, String, String) =
                db.query_row("SELECT * FROM commits", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
            let mut changes = vec![];
            let mut query=db.prepare(
                "SELECT unit,event_id,fact,status,markdown FROM events LEFT JOIN documents ON unit=id ORDER BY seq")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let fact: CompletionFact = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
                ensure!(fact.event.work_unit_id.to_string() == row.get_ref(0)?.as_str()?);
                ensure!(fact.event.event_id.to_string() == row.get_ref(1)?.as_str()?);
                ensure!(row.get_ref(3)?.as_str()? == "completed");
                changes.push(Change {
                    fact,
                    markdown: row.get(4)?,
                });
            }
            let frame = Frame {
                version,
                workspace: workspace.parse()?,
                tx: tx.parse()?,
                changes,
            };
            ensure!(
                digest(serde_json::to_vec(&frame)?) == hash,
                "typed data mismatch"
            );
            return Ok(Some(frame));
        }
        let bytes = if self.model == Append {
            fs::read(self.root.join("log"))?
        } else if self.root.join("record").try_exists()? {
            fs::read(self.root.join("record"))?
        } else {
            return Ok(None);
        };
        if bytes.is_empty() && self.model == Append {
            return Ok(None);
        }
        Ok(Some(decode(&bytes)?))
    }

    pub fn finish(&self, frame: &Frame, times: &mut Times, stop: &str) -> Result<()> {
        if let Some(db) = &self.journal {
            let t = Instant::now();
            db.append_batch(event_base()?, &facts(frame))?;
            times.events_ns = ns(t);
            cut(stop, "events");
        }
        let t = Instant::now();
        if self.model.transient() {
            fs::remove_file(self.root.join("record"))?;
        } else {
            let tmp = self.root.join("cursor.new");
            if tmp.try_exists()? {
                fs::remove_file(&tmp)?;
            }
            create(&tmp, digest(serde_json::to_vec(frame)?).as_bytes())?.sync_all()?;
            fs::rename(tmp, self.root.join("cursor"))?;
        }
        cut(stop, "ack");
        sync_dir(&self.root)?;
        times.finish_ns = ns(t);
        Ok(())
    }

    pub fn recover(&self, stop: &str) -> Result<bool> {
        let cursor = if self.model.transient() {
            String::from("0")
        } else {
            fs::read_to_string(self.root.join("cursor"))?
        };
        let Some(frame) = self.read()? else {
            ensure!(cursor == "0", "lost acknowledged frame");
            return Ok(false);
        };
        ensure!(frame.version == 1, "version gap");
        ensure!(frame.workspace == Id::from_u128(400_000), "wrong workspace");
        ensure!(!frame.changes.is_empty());
        for row in &frame.changes {
            ensure!(
                digest(&row.markdown) == row.fact.after && digest(row.before()) == row.fact.before
            );
        }
        if cursor != "0" {
            ensure!(
                cursor == digest(serde_json::to_vec(&frame)?),
                "cursor mismatch"
            );
            return Ok(false);
        }
        if let Some(db) = &self.journal {
            db.batch_present(event_base()?, &facts(&frame))?;
        }
        project(self, &frame, &mut Times::default(), stop, true)?;
        Ok(true)
    }

    pub fn verify(&self, frame: &Frame, committed: bool) -> Result<()> {
        for row in &frame.changes {
            let rev = digest(fs::read(row.path(&self.root))?);
            ensure!(
                rev == *if committed {
                    &row.fact.after
                } else {
                    &row.fact.before
                }
            );
            if let Some(db) = &self.typed {
                let (state, markdown): (String, String) = db.query_row(
                    "SELECT status,markdown FROM documents WHERE id=?",
                    [row.fact.event.work_unit_id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                ensure!(
                    state == if committed { "completed" } else { "todo" }
                        && rev == digest(markdown)
                );
            }
        }
        if let Some(journal) = &self.journal {
            ensure!(self.read()?.is_none());
            ensure!(journal.batch_present(event_base()?, &facts(frame))? == committed);
        } else {
            ensure!(self.read()?.as_ref() == committed.then_some(frame));
        }
        Ok(())
    }

    pub fn authority_bytes(&self) -> Result<u64> {
        fs::read_dir(&self.root)?.try_fold(0, |sum, e| {
            let e = e?;
            let m = e.metadata()?;
            Ok(
                if m.is_file()
                    && e.file_name() != "experiment"
                    && !e.file_name().to_string_lossy().ends_with("-shm")
                {
                    sum + m.len()
                } else {
                    sum
                },
            )
        })
    }
}

impl Store {
    // A retained, validated change batch can also feed an independent view.
    pub fn check_receipt(&self, original: &Frame) -> Result<()> {
        let change = self.read()?.context("missing receipt")?;
        let mut seen = None;
        let mut heads: std::collections::BTreeMap<_, _> = original
            .changes
            .iter()
            .map(|r| (r.fact.event.work_unit_id, digest(r.before())))
            .collect();
        let mut consume = |receipt: &Frame| -> Result<usize> {
            ensure!(receipt.workspace == original.workspace && receipt.version == 1);
            let key = (receipt.tx, digest(serde_json::to_vec(receipt)?));
            if let Some(v) = &seen {
                ensure!(v == &key);
                return Ok(0);
            }
            for row in &receipt.changes {
                ensure!(heads[&row.fact.event.work_unit_id] == row.fact.before);
            }
            for row in &receipt.changes {
                heads.insert(row.fact.event.work_unit_id, row.fact.after.clone());
            }
            seen = Some(key);
            Ok(receipt.changes.len())
        };
        ensure!(consume(&change)? == original.changes.len() && consume(&change)? == 0);
        let mut wrong = change;
        wrong.tx = Id::nil();
        ensure!(consume(&wrong).is_err());
        for row in &original.changes {
            ensure!(heads[&row.fact.event.work_unit_id] == row.fact.after);
        }
        // A lost acknowledged record must be detected even when the entire
        // frame disappears, not just when a partial suffix is visible.
        if self.model == Append {
            fs::write(self.root.join("log"), [])?;
            ensure!(self.recover("").unwrap_err().to_string() == "lost acknowledged frame");
        }
        Ok(())
    }
    pub fn verify_absent(&self) -> Result<()> {
        ensure!(self.read()?.is_none());
        if let Some(db) = &self.journal {
            ensure!(db.watermark()? == 0);
        }
        Ok(())
    }
    pub fn corrupt(&self, gap: bool) -> Result<()> {
        let mut frame = self.read()?.context("absent decision")?;
        if gap {
            frame.version += 1;
        }
        if let Some(db) = &self.typed {
            if gap {
                db.execute(
                    "UPDATE commits SET version=?,checksum=?",
                    params![frame.version, digest(serde_json::to_vec(&frame)?)],
                )?;
            } else {
                db.execute("UPDATE commits SET checksum='broken'", [])?;
            }
        } else {
            let mut record = encode(&frame)?;
            if !gap {
                record[18] ^= 1;
            }
            fs::write(
                self.root.join(if self.model == Append {
                    "log"
                } else {
                    "record"
                }),
                record,
            )?;
        }
        Ok(())
    }
}
