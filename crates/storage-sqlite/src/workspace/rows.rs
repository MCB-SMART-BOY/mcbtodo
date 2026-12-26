//! Typed rows at the accepted head. The owning transaction also records the
//! corresponding changes, events and receipt. References may point forward
//! within a batch, so only the final graph must satisfy the foreign keys.
use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, workspace::*};
use rusqlite::{Connection, Row, params};
use std::collections::BTreeMap;

pub(super) const SCHEMA: &str = "
CREATE TABLE day_plans(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    seq INTEGER UNIQUE NOT NULL REFERENCES commits(seq) DEFERRABLE INITIALLY DEFERRED,
    payload BLOB NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE objects(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    kind TEXT NOT NULL CHECK(kind IN ('scope','work','resource','relation')),
    home BLOB REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    rev INTEGER NOT NULL CHECK(rev>0),
    CHECK(home IS NOT NULL OR kind='scope'),
    CHECK(home IS NOT id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX single_root ON objects((1)) WHERE home IS NULL;
CREATE INDEX by_home ON objects(home,kind,id);
CREATE TABLE scopes(
    id BLOB PRIMARY KEY REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    name TEXT NOT NULL,
    project INTEGER NOT NULL CHECK(project IN (0,1)),
    active_start TEXT,
    active_through TEXT,
    due TEXT,
    CHECK((active_start IS NULL)=(active_through IS NULL)),
    CHECK(active_start<=active_through),
    CHECK(project=1 OR (active_start IS NULL AND due IS NULL))
) STRICT, WITHOUT ROWID;
CREATE TABLE users(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    name TEXT UNIQUE NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE sessions(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    user BLOB NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    scope BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    verifier BLOB UNIQUE NOT NULL CHECK(length(verifier)=32),
    closed INTEGER NOT NULL CHECK(closed IN (0,1)),
    management INTEGER NOT NULL CHECK(management IN (0,1))
) STRICT, WITHOUT ROWID;
CREATE TABLE roster(
    scope BLOB NOT NULL REFERENCES scopes(id),
    user BLOB NOT NULL REFERENCES users(id),
    PRIMARY KEY(scope,user)
) STRICT, WITHOUT ROWID;
CREATE TABLE local_binding(
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    user BLOB NOT NULL REFERENCES users(id)
) STRICT;
CREATE TABLE grants(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    issuer BLOB NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    user BLOB REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    team BLOB REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    scope BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    rights TEXT NOT NULL CHECK(length(rights)>2),
    parent BLOB CHECK(parent IS NOT id),
    revoked INTEGER NOT NULL CHECK(revoked IN (0,1)),
    CHECK((user IS NULL) != (team IS NULL)),
    CHECK(team IS NULL OR parent IS NULL),
    UNIQUE(id,scope),
    FOREIGN KEY(parent,scope) REFERENCES grants(id,scope) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;
CREATE TABLE work_items(
    id BLOB PRIMARY KEY REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    title TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('todo','in_progress','waiting_review','completed','cancelled','archived')),
    inbox INTEGER NOT NULL CHECK(inbox IN (0,1)),
    due TEXT,
    block_start TEXT,
    block_end TEXT,
    CHECK((block_start IS NULL)=(block_end IS NULL)),
    CHECK(block_start IS NULL OR block_start<block_end),
    CHECK(inbox=0 OR (status='todo' AND due IS NULL AND block_start IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX by_status ON work_items(status,id);
CREATE TABLE members(
    scope BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    item BLOB NOT NULL REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    PRIMARY KEY(scope,item)
) STRICT, WITHOUT ROWID;
CREATE INDEX by_member ON members(item,scope);
CREATE TABLE relations(
    id BLOB PRIMARY KEY REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    kind TEXT NOT NULL CHECK(kind IN ('requires','describes')),
    source BLOB NOT NULL REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    target BLOB NOT NULL REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    CHECK(source!=target),
    UNIQUE(kind,source,target)
) STRICT, WITHOUT ROWID;
CREATE INDEX by_target ON relations(target,kind,source);
CREATE TABLE resources(
    id BLOB PRIMARY KEY REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    revision BLOB NOT NULL,
    FOREIGN KEY(id,revision) REFERENCES resource_revisions(id,revision) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;
CREATE TABLE resource_revisions(
    id BLOB NOT NULL REFERENCES resources(id) DEFERRABLE INITIALLY DEFERRED,
    revision BLOB PRIMARY KEY CHECK(length(revision)=16),
    hash BLOB NOT NULL CHECK(length(hash)=32),
    len INTEGER NOT NULL CHECK(len>=0),
    media TEXT NOT NULL,
    UNIQUE(id,revision)
) STRICT, WITHOUT ROWID;
CREATE TABLE events(
    id BLOB NOT NULL UNIQUE CHECK(length(id)=16),
    item BLOB NOT NULL REFERENCES work_items(id) DEFERRABLE INITIALLY DEFERRED,
    home BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    rev INTEGER NOT NULL CHECK(rev>0),
    before_status TEXT NOT NULL,
    status TEXT NOT NULL,
    seq INTEGER NOT NULL REFERENCES commits(seq) DEFERRABLE INITIALLY DEFERRED,
    ordinal INTEGER NOT NULL CHECK(ordinal>=0),
    at_micros INTEGER NOT NULL,
    CHECK((before_status IN ('todo','in_progress','waiting_review') AND status='completed')
       OR (before_status='completed' AND status IN ('todo','in_progress','waiting_review'))),
    PRIMARY KEY(seq,ordinal)
) STRICT, WITHOUT ROWID;
CREATE INDEX events_by_item ON events(item,seq,ordinal);
";

fn object(db: &Connection, id: Id, kind: &str, home: Option<Id>, rev: u64) -> Result<()> {
    let sql = if rev == 1 {
        "INSERT INTO objects(id,kind,home,rev) VALUES (?1,?2,?3,?4)"
    } else {
        "UPDATE objects SET home=?3,rev=?4
         WHERE id=?1 AND kind=?2 AND rev=?4-1 AND (home IS NULL)=(?3 IS NULL)"
    };
    let affected = db.prepare_cached(sql)?.execute(params![
        id.as_bytes(),
        kind,
        home.as_ref().map(Id::as_bytes),
        i64::try_from(rev)?
    ])?;
    ensure!(affected == 1, "unexpected {kind} revision for {id}");
    Ok(())
}

fn project_dates(scope: &Scope) -> [Option<String>; 3] {
    let project = scope.project.unwrap_or_default();
    [
        project.active.map(|span| span.start().to_string()),
        project.active.map(|span| span.through().to_string()),
        project.due.map(|d| d.to_string()),
    ]
}

fn relation_kind(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::Requires => "requires",
        RelationKind::Describes => "describes",
    }
}

// Fixed fractional width makes text order agree with UTC instant order,
// including sub-second appointments that start on the same second.
fn calendar(item: &WorkItem) -> (Option<String>, Option<String>, Option<String>) {
    let stamp =
        |d: chrono::DateTime<chrono::Utc>| d.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    (
        item.due.map(|d| d.to_string()),
        item.block.map(|b| stamp(b.start)),
        item.block.map(|b| stamp(b.end)),
    )
}

// These are effects of the same grant/roster decision, not separate requests.
// The domain derives them from the post-change graph on both commit and replay.
pub(super) fn retire(db: &Connection, plan: &Plan) -> Result<()> {
    if plan.retire_local() {
        ensure!(
            db.execute("DELETE FROM local_binding", [])? == 1,
            "missing local binding"
        );
    }
    for id in plan.retired_sessions() {
        ensure!(
            db.prepare_cached(
                "UPDATE sessions SET closed=1 WHERE id=?1 AND management=1 AND closed=0"
            )?
            .execute([id.as_bytes()])?
                == 1,
            "missing management session"
        );
    }
    Ok(())
}

pub(super) fn write(db: &Connection, change: &Change) -> Result<()> {
    match change {
        Change::Restored { local, .. } => {
            db.execute(
                "INSERT INTO local_binding VALUES(1,?1)
                 ON CONFLICT(singleton) DO UPDATE SET user=excluded.user",
                [local.context("missing local recovery user")?.as_bytes()],
            )?;
            db.execute("UPDATE sessions SET closed=1 WHERE closed=0", [])?;
            db.execute(
                "UPDATE grants SET revoked=1 WHERE revoked=0 AND NOT EXISTS
                    (SELECT 1 FROM json_each(grants.rights) WHERE value='manage')",
                [],
            )?;
        }
        Change::User(u) => {
            db.prepare_cached("INSERT INTO users(id,name) VALUES(?1,?2)")?
                .execute(params![u.id.as_bytes(), u.name])?;
        }
        Change::Session(s) => {
            // Only closing may update an existing session. Never rebind its
            // identity, scope or verifier, including after a process restart.
            let sql = if s.closed {
                "UPDATE sessions SET closed=1 WHERE id=?1 AND user=?2 AND scope=?3
                 AND verifier=?4 AND closed=0 AND management=?5"
            } else {
                "INSERT INTO sessions(id,user,scope,verifier,closed,management) VALUES(?1,?2,?3,?4,0,?5)"
            };
            let verifier = hex::decode(&s.verifier)?;
            ensure!(
                hex::encode(&verifier) == s.verifier,
                "invalid session verifier"
            );
            let changed = db.prepare_cached(sql)?.execute(params![
                s.id.as_bytes(),
                s.user.as_bytes(),
                s.scope.as_bytes(),
                verifier,
                s.management
            ])?;
            ensure!(changed == 1, "missing or changed session");
        }
        Change::Roster(edit) => {
            ensure!(edit.session.is_none(), "cannot promote an existing ticket");
            if let Some(user) = edit.remove {
                db.execute(
                    "UPDATE grants SET revoked=1 WHERE revoked=0 AND issuer=?1
                     AND parent IN (SELECT id FROM grants WHERE team=?2)",
                    params![user.as_bytes(), edit.team.as_bytes()],
                )?;
            }
            for (member, present) in edit.changes() {
                let sql = if present {
                    "INSERT INTO roster(scope,user) VALUES(?1,?2)"
                } else {
                    "DELETE FROM roster WHERE scope=?1 AND user=?2"
                };
                ensure!(
                    db.prepare_cached(sql)?
                        .execute(params![member.scope.as_bytes(), member.item.as_bytes()])?
                        == 1,
                    "missing roster entry"
                );
            }
        }
        Change::Grant(g) => {
            if !g.revoked
                && let Some(p) = g.parent
            {
                let holds: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM grants g
                     WHERE id=?1 AND scope=?2 AND revoked=0
                     AND (user=?3 OR EXISTS(SELECT 1 FROM roster r
                                           WHERE r.scope=g.team AND r.user=?3)))",
                    params![p.as_bytes(), g.scope.as_bytes(), g.issuer.as_bytes()],
                    |r| r.get(0),
                )?;
                ensure!(holds, "issuer does not hold parent");
            }
            let (user, team) = match g.subject {
                access::Subject::User(id) => (Some(id), None),
                access::Subject::Team(id) => (None, Some(id)),
            };
            let sql = if g.revoked {
                "UPDATE grants SET revoked=1 WHERE id=?1 AND issuer=?2 AND user IS ?3 AND team IS ?7
                 AND scope=?4 AND rights=?5 AND parent IS ?6 AND revoked=0"
            } else {
                "INSERT INTO grants(id,issuer,user,scope,rights,parent,revoked,team)
                 VALUES(?1,?2,?3,?4,?5,?6,0,?7)"
            };
            let changed = db.prepare_cached(sql)?.execute(params![
                g.id.as_bytes(),
                g.issuer.as_bytes(),
                user.as_ref().map(Id::as_bytes),
                g.scope.as_bytes(),
                serde_json::to_string(&g.rights)?,
                g.parent.as_ref().map(Id::as_bytes),
                team.as_ref().map(Id::as_bytes)
            ])?;
            ensure!(changed == 1, "missing or changed grant");
        }
        Change::Proposal(p) => {
            db.prepare_cached(
                "INSERT INTO day_plans(id,seq,payload) VALUES(?1,?2,?3)
                ON CONFLICT(id) DO UPDATE SET seq=excluded.seq,payload=excluded.payload",
            )?
            .execute(params![
                p.plan.id.as_bytes(),
                i64::try_from(p.seq)?,
                serde_json::to_vec(p)?
            ])?;
        }
        Change::Scope(s) => {
            object(db, s.id, "scope", s.home, s.rev)?;
            let [start, through, due] = project_dates(s);
            db.prepare_cached(
                "INSERT INTO scopes(id,name,project,active_start,active_through,due) VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(id) DO UPDATE SET name=?2,project=?3,active_start=?4,active_through=?5,due=?6",
            )?
            .execute(params![s.id.as_bytes(), s.name, s.project.is_some(), start, through, due])?;
        }
        Change::Item(w) => {
            let sql = if w.rev == 1 {
                object(db, w.id, "work", Some(w.home), w.rev)?;
                "INSERT INTO work_items(id,title,status,inbox,due,block_start,block_end)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)"
            } else {
                // Avoid rewriting the home index on status and field edits.
                let count=db.prepare_cached(
                    "UPDATE objects SET rev=?2 WHERE id=?1 AND kind='work' AND home=?3 AND rev=?2-1"
                )?.execute(params![w.id.as_bytes(),i64::try_from(w.rev)?,w.home.as_bytes()])?;
                if count == 0 {
                    object(db, w.id, "work", Some(w.home), w.rev)?;
                }
                "UPDATE work_items SET title=?2,status=?3,inbox=?4,due=?5,block_start=?6,block_end=?7 WHERE id=?1"
            };
            let (due, start, end) = calendar(w);
            let changed = db.prepare_cached(sql)?.execute(params![
                w.id.as_bytes(),
                w.title,
                w.status.as_str(),
                w.inbox,
                due,
                start,
                end
            ])?;
            ensure!(changed == 1, "missing or changed work item");
        }
        Change::RemovedItem(w) => {
            let (due, start, end) = calendar(w);
            let removed = db
                .prepare_cached(
                    "DELETE FROM work_items WHERE id=?1 AND title=?2 AND status=?3 AND inbox=?4
                    AND due IS ?5 AND block_start IS ?6 AND block_end IS ?7",
                )?
                .execute(params![
                    w.id.as_bytes(),
                    w.title,
                    w.status.as_str(),
                    w.inbox,
                    due,
                    start,
                    end
                ])?;
            let object = db.prepare_cached(
                "DELETE FROM objects WHERE id=?1 AND kind='work' AND home=?2 AND rev=?3 AND rev=1"
            )?.execute(params![w.id.as_bytes(),w.home.as_bytes(),i64::try_from(w.rev)?])?;
            ensure!(removed == 1 && object == 1, "missing or changed creation");
        }
        Change::Membership { member, present } => {
            let sql = if *present {
                "INSERT INTO members(scope,item) VALUES(?1,?2)"
            } else {
                "DELETE FROM members WHERE scope=?1 AND item=?2"
            };
            let count = db
                .prepare_cached(sql)?
                .execute(params![member.scope.as_bytes(), member.item.as_bytes()])?;
            ensure!(count == 1, "missing membership");
        }
        Change::Relation(r) => {
            object(db, r.id, "relation", Some(r.home), r.rev)?;
            let args = params![
                r.id.as_bytes(),
                relation_kind(r.kind),
                r.source.as_bytes(),
                r.target.as_bytes()
            ];
            if r.rev == 1 {
                db.prepare_cached(
                    "INSERT INTO relations(id,kind,source,target) VALUES(?1,?2,?3,?4)",
                )?
                .execute(args)?;
            } else {
                ensure!(db.prepare_cached(
                    "SELECT 1 FROM relations WHERE id=?1 AND kind=?2 AND source=?3 AND target=?4"
                )?.exists(args)?, "cannot rebind relation {}",r.id);
            }
        }
        Change::RemovedRelation(r) => {
            let removed = db
                .prepare_cached(
                    "DELETE FROM relations WHERE id=?1 AND kind=?2 AND source=?3 AND target=?4",
                )?
                .execute(params![
                    r.id.as_bytes(),
                    relation_kind(r.kind),
                    r.source.as_bytes(),
                    r.target.as_bytes()
                ])?;
            let object = db
                .prepare_cached(
                    "DELETE FROM objects WHERE id=?1 AND kind='relation' AND home=?2 AND rev=?3",
                )?
                .execute(params![
                    r.id.as_bytes(),
                    r.home.as_bytes(),
                    i64::try_from(r.rev)?
                ])?;
            ensure!(removed == 1 && object == 1, "missing or changed relation");
        }
        Change::Resource(r) => {
            object(db, r.id, "resource", Some(r.home), r.rev)?;
            let hash = hex::decode(&r.hash)?;
            let args = params![
                r.id.as_bytes(),
                r.revision.as_bytes(),
                hash,
                i64::try_from(r.len)?,
                r.media
            ];
            let rows = db.prepare_cached(
                "INSERT INTO resource_revisions(id,revision,hash,len,media) VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(revision) DO NOTHING"
            )?.execute(args)?;
            // Moving an object keeps its content revision, including its original bytes.
            if rows == 0 {
                ensure!(db.prepare_cached(
                    "SELECT 1 FROM resource_revisions WHERE id=?1 AND revision=?2 AND hash=?3 AND len=?4 AND media=?5"
                )?.exists(args)?, "cannot replace resource revision {}",r.revision);
            }
            db.prepare_cached(
                "INSERT INTO resources(id,revision) VALUES(?1,?2)
                 ON CONFLICT(id) DO UPDATE SET revision=?2",
            )?
            .execute(params![r.id.as_bytes(), r.revision.as_bytes()])?;
        }
        Change::Event(e) => {
            db.prepare_cached(
                "INSERT INTO events(id,item,home,rev,before_status,status,seq,ordinal,at_micros)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )?
            .execute(params![
                e.id.as_bytes(),
                e.item.as_bytes(),
                e.home.as_bytes(),
                i64::try_from(e.rev)?,
                e.before_status.as_str(),
                e.status.as_str(),
                i64::try_from(e.seq)?,
                i64::try_from(e.ordinal)?,
                e.at_micros
            ])?;
        }
    }
    Ok(())
}

// Compare ordered rows directly with the independent replay. Reading typed
// columns here never depends on the serialized change payload in the database.
fn matches_rows<T>(
    db: &Connection,
    table: &str,
    sql: &str,
    expected: impl IntoIterator<Item = T>,
    matches: impl Fn(&Row<'_>, T) -> Result<bool>,
) -> Result<()> {
    let mut stmt = db.prepare_cached(sql)?;
    let mut rows = stmt.query([])?;
    for (index, value) in expected.into_iter().enumerate() {
        let row = rows
            .next()?
            .with_context(|| format!("missing {table} row {index}"))?;
        ensure!(
            matches(row, value)?,
            "{table} row {index} differs from committed history"
        );
    }
    ensure!(rows.next()?.is_none(), "unexpected {table} rows");
    Ok(())
}

fn uuid(row: &Row<'_>, col: usize) -> rusqlite::Result<Id> {
    Ok(Id::from_bytes(row.get(col)?))
}

fn header(row: &Row<'_>, id: Id, kind: &str, home: Option<Id>, rev: u64) -> Result<bool> {
    Ok(uuid(row, 0)? == id
        && row.get_ref(1)?.as_str()? == kind
        && row.get::<_, Option<[u8; 16]>>(2)?.map(Id::from_bytes) == home
        && row.get::<_, i64>(3)? == i64::try_from(rev)?)
}

pub(super) fn verify(
    db: &Connection,
    snapshot: &Snapshot,
    revisions: &BTreeMap<Id, Resource>,
) -> Result<()> {
    matches_rows(
        db,
        "users",
        "SELECT id,name FROM users ORDER BY id",
        &snapshot.users,
        |row, u| Ok(uuid(row, 0)? == u.id && row.get_ref(1)?.as_str()? == u.name),
    )?;
    matches_rows(
        db,
        "sessions",
        "SELECT id,user,scope,verifier,closed,management FROM sessions ORDER BY id",
        &snapshot.sessions,
        |row, s| {
            Ok(uuid(row, 0)? == s.id
                && uuid(row, 1)? == s.user
                && uuid(row, 2)? == s.scope
                && hex::encode(row.get::<_, [u8; 32]>(3)?) == s.verifier
                && row.get::<_, i64>(4)? == i64::from(s.closed)
                && row.get::<_, bool>(5)? == s.management)
        },
    )?;
    matches_rows(
        db,
        "grants",
        "SELECT id,issuer,user,scope,rights,parent,revoked,team FROM grants ORDER BY id",
        &snapshot.grants,
        |row, g| {
            Ok(uuid(row, 0)? == g.id
                && uuid(row, 1)? == g.issuer
                && match g.subject {
                    access::Subject::User(id) => {
                        uuid(row, 2)? == id && row.get_ref(7)? == rusqlite::types::ValueRef::Null
                    }
                    access::Subject::Team(id) => {
                        uuid(row, 7)? == id && row.get_ref(2)? == rusqlite::types::ValueRef::Null
                    }
                }
                && uuid(row, 3)? == g.scope
                && row.get_ref(4)?.as_str()? == serde_json::to_string(&g.rights)?
                && row.get::<_, Option<[u8; 16]>>(5)?.map(Id::from_bytes) == g.parent
                && row.get::<_, i64>(6)? == i64::from(g.revoked))
        },
    )?;
    matches_rows(
        db,
        "day_plans",
        "SELECT id,seq,payload FROM day_plans ORDER BY id",
        &snapshot.proposals,
        |row, p| {
            Ok(row.get::<_, Vec<u8>>(0)? == p.plan.id.as_bytes()
                && row.get::<_, i64>(1)? == i64::try_from(p.seq)?
                && row.get::<_, Vec<u8>>(2)? == serde_json::to_vec(p)?)
        },
    )?;
    let count: i64 = db
        .prepare_cached("SELECT count(*) FROM objects")?
        .query_row([], |row| row.get(0))?;
    ensure!(
        usize::try_from(count)?
            == snapshot.scopes.len()
                + snapshot.items.len()
                + snapshot.relations.len()
                + snapshot.resources.len(),
        "object count differs from committed history"
    );

    matches_rows(
        db,
        "scopes",
        "SELECT s.id,o.kind,o.home,o.rev,s.name,s.project,s.active_start,s.active_through,s.due
         FROM scopes s JOIN objects o ON s.id=o.id ORDER BY s.id",
        &snapshot.scopes,
        |row, s| {
            let [start, through, due] = project_dates(s);
            Ok(header(row, s.id, "scope", s.home, s.rev)?
                && row.get_ref(4)?.as_str()? == s.name
                && row.get::<_, i64>(5)? == i64::from(s.project.is_some())
                && row.get::<_, Option<String>>(6)? == start
                && row.get::<_, Option<String>>(7)? == through
                && row.get::<_, Option<String>>(8)? == due)
        },
    )?;
    matches_rows(
        db,
        "work_items",
        "SELECT w.id,o.kind,o.home,o.rev,w.title,w.status,w.inbox,w.due,w.block_start,w.block_end
         FROM work_items w JOIN objects o ON w.id=o.id ORDER BY w.id",
        &snapshot.items,
        |row, w| {
            let (due, start, end) = calendar(w);
            Ok(header(row, w.id, "work", Some(w.home), w.rev)?
                && row.get_ref(4)?.as_str()? == w.title
                && row.get_ref(5)?.as_str()? == w.status.as_str()
                && row.get::<_, i64>(6)? == i64::from(w.inbox)
                && row.get::<_, Option<String>>(7)? == due
                && row.get::<_, Option<String>>(8)? == start
                && row.get::<_, Option<String>>(9)? == end)
        },
    )?;
    let users: std::collections::BTreeSet<_> = snapshot.users.iter().map(|u| u.id).collect();
    matches_rows(
        db,
        "local_binding",
        "SELECT user FROM local_binding",
        snapshot.local_user.iter(),
        |row, id| Ok(uuid(row, 0)? == *id),
    )?;
    matches_rows(
        db,
        "roster",
        "SELECT scope,user FROM roster ORDER BY scope,user",
        snapshot.members.iter().filter(|m| users.contains(&m.item)),
        |row, m| Ok(uuid(row, 0)? == m.scope && uuid(row, 1)? == m.item),
    )?;
    matches_rows(
        db,
        "members",
        "SELECT scope,item FROM members ORDER BY scope,item",
        snapshot.members.iter().filter(|m| !users.contains(&m.item)),
        |row, m| Ok(uuid(row, 0)? == m.scope && uuid(row, 1)? == m.item),
    )?;
    matches_rows(
        db,
        "relations",
        "SELECT r.id,o.kind,o.home,o.rev,r.kind,r.source,r.target
         FROM relations r JOIN objects o ON r.id=o.id ORDER BY r.id",
        &snapshot.relations,
        |row, r| {
            Ok(header(row, r.id, "relation", Some(r.home), r.rev)?
                && row.get_ref(4)?.as_str()? == relation_kind(r.kind)
                && uuid(row, 5)? == r.source
                && uuid(row, 6)? == r.target)
        },
    )?;
    matches_rows(
        db,
        "resources",
        "SELECT r.id,o.kind,o.home,o.rev,r.revision
         FROM resources r JOIN objects o ON r.id=o.id ORDER BY r.id",
        &snapshot.resources,
        |row, r| {
            Ok(header(row, r.id, "resource", Some(r.home), r.rev)?
                && uuid(row, 4)? == r.revision
                && revisions.get(&r.revision).is_some_and(|original| {
                    original.id == r.id
                        && original.hash == r.hash
                        && original.len == r.len
                        && original.media == r.media
                }))
        },
    )?;
    matches_rows(
        db,
        "resource_revisions",
        "SELECT revision,id,hash,len,media FROM resource_revisions ORDER BY revision",
        revisions,
        |row, (revision, r)| {
            Ok(uuid(row, 0)? == *revision
                && *revision == r.revision
                && uuid(row, 1)? == r.id
                && hex::encode(row.get::<_, [u8; 32]>(2)?) == r.hash
                && row.get::<_, i64>(3)? == i64::try_from(r.len)?
                && row.get_ref(4)?.as_str()? == r.media)
        },
    )?;
    matches_rows(
        db,
        "events",
        "SELECT id,item,home,rev,before_status,status,seq,ordinal,at_micros FROM events ORDER BY seq,ordinal",
        &snapshot.events,
        |row, e| {
            Ok(uuid(row, 0)? == e.id
                && uuid(row, 1)? == e.item
                && uuid(row, 2)? == e.home
                && row.get::<_, i64>(3)? == i64::try_from(e.rev)?
                && row.get_ref(4)?.as_str()? == e.before_status.as_str()
                && row.get_ref(5)?.as_str()? == e.status.as_str()
                && row.get::<_, i64>(6)? == i64::try_from(e.seq)?
                && row.get::<_, i64>(7)? == i64::try_from(e.ordinal)?
                && row.get::<_, i64>(8)? == e.at_micros)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::WorkItemStatus;

    fn store() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; CREATE TABLE commits(seq INTEGER PRIMARY KEY) STRICT;",
        )?;
        db.execute_batch(SCHEMA)?;
        Ok(db)
    }

    fn scope(n: u128, home: Option<Id>) -> Scope {
        Scope {
            id: Id::from_u128(n),
            home,
            rev: 1,
            name: format!("scope {n}"),
            project: None,
        }
    }

    #[test]
    fn delegation_must_reference_the_issuers_grant_in_the_same_scope() -> Result<()> {
        use access::{Grant, Right, User};
        let db = store()?;
        let root = scope(1, None);
        let child = scope(2, Some(root.id));
        let [owner, pat, lee] = [3, 4, 5].map(Id::from_u128);
        write(&db, &Change::Scope(root.clone()))?;
        write(&db, &Change::Scope(child.clone()))?;
        let user = |id| {
            Change::User(User {
                id,

                name: format!("User {id}"),
            })
        };
        write(&db, &user(owner))?;

        write(&db, &user(pat))?;
        write(&db, &user(lee))?;
        let grant = Grant {
            id: Id::from_u128(6),
            issuer: owner,
            subject: access::Subject::User(pat),
            scope: root.id,
            rights: [Right::Read, Right::Delegate].into(),
            parent: None,
            revoked: false,
        };
        write(&db, &Change::Grant(grant.clone()))?;
        let delegate = |issuer, scope, revoked| {
            Change::Grant(Grant {
                id: Id::from_u128(7),
                issuer,
                subject: access::Subject::User(lee),
                scope,
                rights: [Right::Read].into(),
                parent: Some(grant.id),
                revoked,
            })
        };
        assert!(write(&db, &delegate(owner, root.id, false)).is_err());
        assert!(write(&db, &delegate(pat, child.id, false)).is_err());
        write(&db, &delegate(pat, root.id, false))?;
        assert!(write(&db, &delegate(pat, child.id, true)).is_err());
        write(&db, &delegate(pat, root.id, true))?;
        assert!(write(&db, &delegate(pat, root.id, false)).is_err());
        Ok(())
    }

    #[test]
    fn home_can_be_written_after_children_but_a_second_root_is_refused() -> Result<()> {
        let mut db = store()?;
        let root = scope(1, None);
        let child = scope(2, Some(root.id));
        let tx = db.transaction()?;
        write(&tx, &Change::Scope(child))?;
        write(&tx, &Change::Scope(root))?;
        tx.commit()?;
        assert!(write(&db, &Change::Scope(scope(3, None))).is_err());
        let tx = db.transaction()?;
        write(&tx, &Change::Scope(scope(4, Some(Id::from_u128(3)))))?;
        assert!(tx.commit().is_err());
        Ok(())
    }

    #[test]
    fn replay_detects_tampering_even_when_foreign_keys_still_hold() -> Result<()> {
        let mut db = store()?;
        let root = Id::from_u128(1);
        let first = WorkItem {
            execution: Default::default(),
            id: Id::from_u128(2),
            home: root,
            rev: 1,
            title: "first".into(),
            status: WorkItemStatus::Todo,
            inbox: false,
            due: None,
            block: None,
        };
        let next = WorkItem {
            id: Id::from_u128(3),
            title: "next".into(),
            ..first.clone()
        };
        let mut facts = Facts::default();
        let tx = db.transaction()?;
        tx.execute("INSERT INTO commits VALUES(1)", [])?;
        for change in [
            Change::Scope(scope(1, None)),
            Change::Membership {
                member: Member {
                    scope: root,
                    item: next.id,
                },
                present: true,
            },
            Change::Relation(Relation {
                id: Id::from_u128(4),
                home: root,
                rev: 1,
                kind: RelationKind::Requires,
                source: next.id,
                target: first.id,
            }),
            Change::Event(Event {
                id: Id::from_u128(5),
                item: first.id,
                home: root,
                rev: 2,
                before_status: first.status,
                status: WorkItemStatus::Completed,
                seq: 1,
                ordinal: 0,
                at_micros: 123,
            }),
            Change::Item(next),
            Change::Item(first.clone()),
            Change::Item(WorkItem {
                rev: 2,
                status: WorkItemStatus::Completed,
                ..first
            }),
        ] {
            write(&tx, &change)?;
            facts.apply(&change);
        }
        tx.commit()?;
        let snapshot = facts.snapshot(Cursor {
            root,
            epoch: Id::from_u128(6),
            seq: 1,
            digest: "ab".repeat(32),
        });
        verify(&db, &snapshot, &BTreeMap::new())?;
        for (table, mutation) in [
            ("scopes", "UPDATE scopes SET project=1"),
            ("work_items", "UPDATE objects SET rev=17 WHERE kind='work'"),
            ("work_items", "UPDATE work_items SET title='altered'"),
            ("work_items", "UPDATE work_items SET due='2026-07-01'"),
            (
                "work_items",
                "UPDATE work_items SET inbox=1 WHERE status='todo'",
            ),
            (
                "work_items",
                "UPDATE work_items SET block_start='a',block_end='b'",
            ),
            ("members", "DELETE FROM members"),
            ("relations", "UPDATE relations SET kind='describes'"),
            ("events", "UPDATE events SET before_status='waiting_review'"),
            ("events", "UPDATE events SET at_micros=124"),
        ] {
            let tx = db.transaction()?;
            tx.execute(mutation, [])?;
            let error = verify(&tx, &snapshot, &BTreeMap::new()).unwrap_err();
            assert!(error.to_string().contains(table), "{error}");
            tx.rollback()?;
        }
        Ok(())
    }

    #[test]
    fn moving_a_resource_preserves_revisions_and_tampering_with_old_bytes_is_detected() -> Result<()>
    {
        let mut db = store()?;
        let root = scope(1, None);
        let other = scope(2, Some(root.id));
        let first = Resource {
            id: Id::from_u128(3),
            home: root.id,
            rev: 1,
            revision: Id::from_u128(4),
            hash: "ab".repeat(32),
            len: 5,
            media: "text/markdown".into(),
        };
        let mut latest = first.clone();
        latest.home = other.id;
        latest.rev = 2;
        let tx = db.transaction()?;
        write(&tx, &Change::Resource(first.clone()))?;
        write(&tx, &Change::Scope(root.clone()))?;
        write(&tx, &Change::Scope(other.clone()))?;
        tx.commit()?;
        let tx = db.transaction()?;
        write(&tx, &Change::Resource(latest.clone()))?;
        tx.commit()?;
        latest.rev += 1;
        latest.hash = "cd".repeat(32);
        let tx = db.transaction()?;
        let error = write(&tx, &Change::Resource(latest.clone())).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot replace resource revision")
        );
        tx.rollback()?;
        latest.revision = Id::from_u128(5);
        let tx = db.transaction()?;
        write(&tx, &Change::Resource(latest.clone()))?;
        tx.commit()?;

        let snapshot = Snapshot {
            local_user: None,
            users: vec![],
            sessions: vec![],
            grants: vec![],
            proposals: vec![],
            cursor: Cursor {
                root: root.id,
                epoch: Id::from_u128(6),
                seq: 2,
                digest: "cd".repeat(32),
            },
            scopes: vec![root, other],
            resources: vec![latest.clone()],
            items: vec![],
            members: vec![],
            relations: vec![],
            events: vec![],
        };
        let revisions =
            BTreeMap::from([(first.revision, first.clone()), (latest.revision, latest)]);
        verify(&db, &snapshot, &revisions)?;
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE resources SET revision=?1",
            [first.revision.as_bytes()],
        )?;
        let error = verify(&tx, &snapshot, &revisions).unwrap_err();
        assert!(error.to_string().contains("resources"));
        tx.rollback()?;
        db.execute(
            "UPDATE resource_revisions SET hash=zeroblob(32) WHERE revision=?1",
            [first.revision.as_bytes()],
        )?;
        let error = verify(&db, &snapshot, &revisions).unwrap_err();
        assert!(error.to_string().contains("resource_revisions"));
        Ok(())
    }
}
