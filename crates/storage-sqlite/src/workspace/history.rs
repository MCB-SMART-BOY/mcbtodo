//! History is inside the same transaction as the typed tables. The decision
//! chain also covers no-ops, whose absence would otherwise go undetected.
use super::*;
#[cfg(unix)]
mod upgrade;

const JOURNAL: &str = "
CREATE TABLE vault(
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    root BLOB NOT NULL REFERENCES scopes(id),
    epoch BLOB NOT NULL CHECK(length(epoch)=16),
    contract TEXT NOT NULL,
    head_seq INTEGER NOT NULL REFERENCES commits(seq),
    head_hash TEXT NOT NULL,
    seal TEXT NOT NULL
) STRICT;
CREATE TABLE commits(
    seq INTEGER PRIMARY KEY CHECK(seq>=0),
    commit_id BLOB NOT NULL UNIQUE CHECK(length(commit_id)=16),
    parent_hash TEXT NOT NULL,
    digest TEXT NOT NULL UNIQUE CHECK(length(digest)=64)
) STRICT;
CREATE TABLE changes(
    seq INTEGER PRIMARY KEY REFERENCES commits(seq),
    payload BLOB NOT NULL
) STRICT;
CREATE TABLE receipts(
    position INTEGER PRIMARY KEY,
    request_id BLOB NOT NULL UNIQUE CHECK(length(request_id)=16),
    request_hash TEXT NOT NULL CHECK(length(request_hash)=64),
    seq INTEGER NOT NULL REFERENCES commits(seq),
    commit_id BLOB UNIQUE REFERENCES commits(commit_id),
    result BLOB NOT NULL
) STRICT;
";

fn schema(db: &Connection) -> Result<Vec<String>> {
    Ok(db
        .prepare("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY sql")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn install(db: &Connection) -> Result<()> {
    db.execute_batch(JOURNAL)?;
    db.execute_batch(rows::SCHEMA)?;
    Ok(())
}

pub(super) struct Decision {
    payload: Vec<u8>,
    result: Vec<u8>,
    pub seal: String,
}

// A small request can expand to many after-images. Stop serializing at the
// contract boundary, before hashing the payload or opening a write transaction.
struct Payload {
    bytes: Vec<u8>,
    remaining: usize,
}

impl std::io::Write for Payload {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.remaining = self
            .remaining
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("change payload exceeds batch budget"))?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn encode_changes(changes: &[Change], limit: usize) -> Result<Vec<u8>> {
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let mut payload = Payload {
        bytes: Vec::with_capacity(128),
        remaining: limit,
    };
    serde_json::to_writer(&mut payload, changes)?;
    Ok(payload.bytes)
}

fn bind_commit(
    format: &str,
    parent: &str,
    hash: &str,
    receipt: &mut Receipt,
    payload: &[u8],
) -> Result<()> {
    receipt.cursor.digest.clear();
    receipt.cursor.digest = digest(&serde_json::to_vec(&(
        "workspace.commit",
        format,
        parent,
        hash,
        &receipt,
        digest(payload),
    ))?);
    Ok(())
}

impl Decision {
    pub fn encode(
        previous: &str,
        parent: &str,
        hash: &str,
        receipt: &mut Receipt,
        changes: &[Change],
    ) -> Result<Self> {
        ensure!(
            receipt.commit.is_none() == changes.is_empty(),
            "missing commit or changes"
        );
        let payload = encode_changes(changes, CHANGE_BATCH_BYTES)?;
        if receipt.commit.is_some() {
            bind_commit(contract(), parent, hash, receipt, &payload)?;
        }
        let result = serde_json::to_vec(receipt)?;
        let seal = decision_seal(previous, hash, &result)?;
        Ok(Self {
            payload,
            result,
            seal,
        })
    }

    pub fn change_bytes(&self) -> usize {
        self.payload.len()
    }

    pub fn append(
        &self,
        db: &Connection,
        parent: &str,
        hash: &str,
        receipt: &Receipt,
    ) -> Result<()> {
        let seq = i64::try_from(receipt.cursor.seq)?;
        if let Some(id) = receipt.commit {
            db.prepare_cached("INSERT INTO commits VALUES (?1,?2,?3,?4)")?
                .execute(params![seq, id.as_bytes(), parent, receipt.cursor.digest])?;
            db.prepare_cached("INSERT INTO changes VALUES (?1,?2)")?
                .execute(params![seq, self.payload])?;
        }
        db.prepare_cached("INSERT INTO receipts(request_id,request_hash,seq,commit_id,result) VALUES (?1,?2,?3,?4,?5)")?
            .execute(params![receipt.request_id.as_bytes(),hash,seq,receipt.commit.as_ref().map(Id::as_bytes),self.result])?;
        Ok(())
    }
}

fn decision_seal(previous: &str, hash: &str, result: &[u8]) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&(
        "workspace.decision",
        previous,
        hash,
        digest(result),
    ))?))
}

pub(super) fn initialize(db: &Connection, root: Scope) -> Result<()> {
    install(db)?;
    let id = root.id;
    let user = access::User {
        id: Id::new_v4(),
        name: "owner".into(),
    };
    let mut receipt = Receipt {
        cursor: Cursor {
            root: id,
            epoch: Id::new_v4(),
            seq: 0,
            digest: String::new(),
        },
        request_id: Id::nil(),
        actor: None,
        effect: None,
        commit: Some(Id::new_v4()),
        created: vec![id, user.id],
        completed: vec![],
        unlocked: vec![],
        reopened: vec![],
        events: vec![],
    };
    let changes = [Change::Scope(root), Change::User(user)];
    let hash = digest(b"workspace.genesis");
    let decision = Decision::encode("", "", &hash, &mut receipt, &changes)?;
    for change in &changes {
        rows::write(db, change)?;
    }
    db.execute(
        "INSERT INTO local_binding VALUES(1,?1)",
        [receipt.created[1].as_bytes()],
    )?;
    rows::write(
        db,
        &Change::Grant(access::bootstrap(id, receipt.created[1])),
    )?;
    decision.append(db, "", &hash, &receipt)?;
    db.execute(
        "INSERT INTO vault VALUES (1,?1,?2,?3,0,?4,?5)",
        params![
            id.as_bytes(),
            receipt.cursor.epoch.as_bytes(),
            contract(),
            receipt.cursor.digest,
            decision.seal
        ],
    )?;
    Ok(())
}

// A converted genesis may include an ordinary scope and grant so that
// every historical edit still addresses the same team. It has no special
// standing in later decisions. Only this exact initial handoff is accepted.
fn initial_team(root: Id, user: Id, team: Id) -> [Change; 4] {
    let grant = access::bootstrap(root, user);
    [
        Change::Scope(Scope {
            id: team,
            home: Some(root),
            rev: 1,
            name: "Imported managers".into(),
            project: None,
        }),
        Change::Roster(access::RosterEdit {
            team,
            add: Some(user),
            remove: None,
            session: None,
        }),
        Change::Grant(access::Grant {
            id: Id::new_v5(&team, b"mcbtodo/initial-team-manage"),
            subject: access::Subject::Team(team),
            ..grant.clone()
        }),
        Change::Grant(access::Grant {
            revoked: true,
            ..grant
        }),
    ]
}

pub(super) struct Recovery {
    pub head: Cursor,
    pub seal: String,
    pub previous: String,
    pub position: u64,
    pub epoch_start: u64,
    pub facts: Facts,
    pub revisions: BTreeMap<Id, Resource>,
}

pub(super) fn recent_changes(
    db: &Connection,
    head: &Cursor,
    epoch_start: u64,
    limit: usize,
    budget: usize,
) -> Result<Changes> {
    // Probe BLOB lengths first. Reuse the forward reader and its full chain
    // validation once we have a base that fits, in the same transaction.
    let after = head
        .seq
        .saturating_sub(u64::try_from(limit)?)
        .max(epoch_start);
    let mut query = db.prepare_cached(
        "SELECT c.seq, c.parent_hash, length(d.payload) + length(r.result)
         FROM commits c
         LEFT JOIN changes d ON d.seq=c.seq
         LEFT JOIN receipts r ON r.commit_id=c.commit_id
         WHERE c.seq>?1 AND c.seq<=?2 ORDER BY c.seq DESC",
    )?;
    let mut rows = query.query(params![i64::try_from(after)?, i64::try_from(head.seq)?])?;
    let mut remaining = budget;
    let mut base = head.clone();
    while base.seq > after {
        let row = rows.next()?.context("missing recent workspace commit")?;
        ensure!(
            u64::try_from(row.get::<_, i64>(0)?)? == base.seq,
            "discontinuous recent workspace history"
        );
        let bytes = usize::try_from(row.get::<_, i64>(2)?)?;
        let Some(left) = remaining.checked_sub(bytes) else {
            break;
        };
        remaining = left;
        base.seq -= 1;
        base.digest = row.get(1)?;
    }
    if base.seq == head.seq {
        return Ok(Vec::new());
    }
    changes_since(db, &base, head, limit, budget)?.context("recent workspace anchor mismatch")
}

pub(super) fn changes_since(
    db: &Connection,
    base: &Cursor,
    head: &Cursor,
    limit: usize,
    mut remaining: usize,
) -> Result<Option<Changes>> {
    let start = i64::try_from(base.seq)?;
    let mut parent: String = db
        .prepare_cached("SELECT digest FROM commits WHERE seq=?1")?
        .query_row([start], |r| r.get(0))
        .context("missing workspace history anchor")?;
    let count = (head.seq - base.seq).min(u64::try_from(limit)?);
    let mut query = db.prepare_cached(
        "SELECT c.seq,c.commit_id,c.parent_hash,c.digest,r.seq,r.request_id,r.request_hash,r.result,d.payload
         FROM commits c
         LEFT JOIN receipts r ON r.commit_id=c.commit_id
         LEFT JOIN changes d ON d.seq=c.seq
         WHERE c.seq>?1 AND c.seq<=?2 ORDER BY c.seq",
    )?;
    let mut rows = query.query(params![start, i64::try_from(base.seq + count)?])?;
    let mut page = Vec::new();
    for seq in (base.seq + 1)..=(base.seq + count) {
        let row = rows.next()?.context("missing committed workspace change")?;
        ensure!(
            u64::try_from(row.get::<_, i64>(0)?)? == seq && row.get_ref(2)?.as_str()? == parent,
            "discontinuous workspace history at {seq}"
        );
        if seq == base.seq + 1 && base.digest != parent {
            return Ok(None);
        }
        let bytes = row.get_ref(8)?.as_blob()?;
        ensure!(
            bytes.len() <= CHANGE_BATCH_BYTES,
            "oversized workspace change at {seq}"
        );
        if bytes.len() > remaining {
            ensure!(!page.is_empty(), "change page cannot fit a single batch");
            return Ok(Some(page));
        }
        remaining -= bytes.len();
        let result = row.get_ref(7)?.as_blob()?;
        let mut receipt: Receipt = serde_json::from_slice(result)?;
        let expected = row.get_ref(3)?.as_str()?;
        ensure!(
            receipt.commit == Some(Id::from_bytes(row.get(1)?))
                && receipt.cursor.root == base.root
                && receipt.cursor.epoch == base.epoch
                && receipt.cursor.seq == seq
                && receipt.cursor.digest == expected
                && u64::try_from(row.get::<_, i64>(4)?)? == seq
                && receipt.request_id == Id::from_bytes(row.get(5)?),
            "inconsistent workspace change at {seq}"
        );
        // Check the digest of the exact bytes before decoding the changes.
        // The decision chain (including no-ops) is checked once on open.
        bind_commit(
            contract(),
            &parent,
            row.get_ref(6)?.as_str()?,
            &mut receipt,
            bytes,
        )?;
        ensure!(
            receipt.cursor.digest == expected && serde_json::to_vec(&receipt)? == result,
            "workspace digest mismatch at {seq}"
        );
        parent.clone_from(&receipt.cursor.digest);
        let changes: Vec<Change> = serde_json::from_slice(bytes)?;
        ensure!(!changes.is_empty(), "empty workspace change at {seq}");
        page.push((receipt.cursor, changes));
    }
    ensure!(
        base.seq + count != head.seq || parent == head.digest,
        "workspace head mismatch"
    );
    Ok(Some(page))
}

pub(super) fn inspect(db: &Connection) -> Result<(Cursor, String)> {
    // The schema contains only tables and indexes, with no semicolons inside
    // statements. Compare the actual DDL, without rebuilding a reference DB.
    let mut expected: Vec<_> = [JOURNAL, rows::SCHEMA]
        .into_iter()
        .flat_map(|ddl| ddl.split(';'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    expected.sort_unstable();
    ensure!(schema(db)? == expected, "unexpected workspace schema");
    inspect_head(db, contract())
}

fn inspect_head(db: &Connection, expected_format: &str) -> Result<(Cursor, String)> {
    let check: String = db.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    ensure!(check == "ok", "SQLite integrity: {check}");
    ensure!(
        db.prepare("PRAGMA foreign_key_check")?
            .query([])?
            .next()?
            .is_none(),
        "broken workspace reference"
    );
    let (head, expected_seal, format) = db.query_row(
        "SELECT root,epoch,head_seq,head_hash,seal,contract FROM vault WHERE singleton=1",
        [],
        |r| {
            Ok((
                Cursor {
                    root: Id::from_bytes(r.get(0)?),
                    epoch: Id::from_bytes(r.get(1)?),
                    seq: r.get::<_, i64>(2)? as u64,
                    digest: r.get(3)?,
                },
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        },
    )?;
    ensure!(
        format == expected_format && !head.epoch.is_nil(),
        "unknown workspace contract or epoch"
    );
    Ok((head, expected_seal))
}

pub(super) fn restore_hash(parent: &Cursor, seal: &str, to: Id) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&(
        "workspace.restore",
        parent,
        seal,
        to,
    ))?))
}

pub(super) fn recover(db: &Connection, times: &mut OpenTimings) -> Result<Recovery> {
    let start = Instant::now();
    let (head, expected_seal) = inspect(db)?;
    times.integrity_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    let mut facts = Facts::default();
    let mut revisions = BTreeMap::<Id, Resource>::new();
    let mut seal = String::new();
    let mut previous = String::new();
    let mut epochs = std::collections::BTreeSet::new();
    let mut epoch = Id::nil();
    let mut epoch_start = 0;
    let mut parent = String::new();
    let mut next = 0;
    let mut stmt=db.prepare(
        "SELECT r.position,r.request_id,r.request_hash,r.result,r.seq,r.commit_id,c.seq,c.parent_hash,c.digest,d.payload
         FROM receipts r LEFT JOIN commits c ON c.commit_id=r.commit_id LEFT JOIN changes d ON c.seq=d.seq ORDER BY r.position")?;
    let mut records = stmt.query([])?;
    let mut position = 0;
    while let Some(row) = records.next()? {
        position += 1;
        let hash = row.get_ref(2)?.as_str()?;
        let result = row.get_ref(3)?.as_blob()?;
        let mut receipt: Receipt = serde_json::from_slice(result)?;
        let cursor = &receipt.cursor;
        ensure!(
            row.get::<_, i64>(0)? == position
                && receipt.request_id.is_nil() == (position == 1)
                && Id::from_bytes(row.get(1)?) == receipt.request_id
                && cursor.root == head.root
                && !cursor.epoch.is_nil()
                && cursor.seq == u64::try_from(row.get::<_, i64>(4)?)?
                && row.get::<_, Option<[u8; 16]>>(5)?.map(Id::from_bytes) == receipt.commit,
            "invalid workspace receipt at position {position}"
        );
        if receipt.commit.is_none() {
            ensure!(
                next > 0
                    && cursor.seq == next - 1
                    && cursor.digest == parent
                    && cursor.epoch == epoch
                    && receipt.effect.is_none(),
                "no-op cursor mismatch"
            );
            let decision = Decision::encode(&seal, &parent, hash, &mut receipt, &[])?;
            ensure!(decision.result == result, "invalid no-op encoding");
            previous = std::mem::replace(&mut seal, decision.seal);
            continue;
        }
        ensure!(
            cursor.seq == next
                && u64::try_from(row.get::<_, i64>(6)?)? == next
                && row.get_ref(7)?.as_str()? == parent
                && row.get_ref(8)?.as_str()? == cursor.digest,
            "non-contiguous workspace history at {next}"
        );
        let bytes = row.get_ref(9)?.as_blob()?;
        ensure!(
            bytes.len() <= CHANGE_BATCH_BYTES,
            "oversized workspace change at {next}"
        );
        let changes: Vec<Change> = serde_json::from_slice(bytes)?;
        let decision = Decision::encode(&seal, &parent, hash, &mut receipt, &changes)?;
        ensure!(
            decision.result == result && decision.payload == bytes,
            "workspace digest mismatch at {next}"
        );
        if next == 0 {
            ensure!(
                matches!(&changes[..], [Change::Scope(root), Change::User(user), rest @ ..]
                    if root.id == head.root && receipt.created == [root.id, user.id]
                        && (rest.is_empty() || matches!(rest, [Change::Scope(team), ..]
                            if rest == initial_team(root.id, user.id, team.id))))
                    && receipt.actor.is_none()
                    && hash == digest(b"workspace.genesis"),
                "invalid workspace genesis"
            );
            epoch = receipt.cursor.epoch;
            epochs.insert(epoch);
        }
        if let [Change::Restored { from, local }] = changes.as_slice() {
            facts.recovery_user(*local)?;
            let to = receipt.cursor.epoch;
            ensure!(
                next > 0
                    && epoch == *from
                    && epochs.insert(to)
                    && receipt.actor.is_none()
                    && receipt.effect == Some(access::Effect::Restored { from: epoch })
                    && hash
                        == restore_hash(
                            &Cursor {
                                root: head.root,
                                epoch,
                                seq: next - 1,
                                digest: parent.clone()
                            },
                            &seal,
                            to
                        )?,
                "invalid workspace restore"
            );
            epoch = to;
            epoch_start = next;
        } else {
            ensure!(
                receipt.cursor.epoch == epoch
                    && !matches!(receipt.effect, Some(access::Effect::Restored { .. }))
                    && !changes.iter().any(|c| matches!(c, Change::Restored { .. })),
                "unexpected epoch transition"
            );
        }
        facts.check_withdrawals(&changes, &receipt)?;
        let mut ordinal = 0;
        for change in &changes {
            match change {
                Change::User(_) | Change::Roster(_) | Change::Session(_) | Change::Grant(_)
                    if next > 0 =>
                {
                    // A later close or revocation must not conceal a broken
                    // grant lineage or an illegal transition at issuance.
                    ensure!(changes.len() == 1, "mixed access decision");
                    facts.replay_access(change, &receipt)?;
                    continue;
                }
                Change::Membership { member, .. } if facts.is_user(member.item) => {
                    anyhow::bail!("user membership requires a roster decision")
                }
                Change::Event(e) => {
                    ensure!(
                        e.seq == next
                            && e.ordinal == ordinal
                            && receipt.events.get(ordinal) == Some(e),
                        "inconsistent event"
                    );
                    ordinal += 1;
                }
                Change::Relation(_) | Change::RemovedRelation(_) => {
                    facts.replay_relation(change, head.root)?;
                    continue;
                }
                Change::Resource(r) => {
                    let prior = revisions.entry(r.revision).or_insert_with(|| r.clone());
                    ensure!(
                        r.id == prior.id
                            && r.hash == prior.hash
                            && r.len == prior.len
                            && r.media == prior.media,
                        "resource revision reused"
                    );
                }
                _ => (),
            }
            facts.apply(change);
        }
        ensure!(ordinal == receipt.events.len(), "event history mismatch");
        previous = std::mem::replace(&mut seal, decision.seal);
        parent = receipt.cursor.digest;
        next += 1;
    }
    let count: i64 = db.query_row("SELECT count(*) FROM commits", [], |r| r.get(0))?;
    ensure!(
        next == head.seq + 1
            && epoch == head.epoch
            && next == u64::try_from(count)?
            && parent == head.digest
            && seal == expected_seal,
        "workspace head or decision chain mismatch"
    );
    times.replay_ns = start.elapsed().as_nanos();
    let start = Instant::now();
    rows::verify(db, &facts.snapshot(head.clone()), &revisions)?;
    times.verify_rows_ns = start.elapsed().as_nanos();
    Ok(Recovery {
        head,
        seal,
        previous,
        position: u64::try_from(position)?,
        epoch_start,
        facts,
        revisions,
    })
}
