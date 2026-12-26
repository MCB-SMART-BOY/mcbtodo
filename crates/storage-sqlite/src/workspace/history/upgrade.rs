//! Direct offline import of released workspace contracts. Only touch an
//! unpublished private copy. Normal recovery never accepts the old format.
#[cfg(test)]
mod tests;
use super::*;
use mcbtodo_platform::workspace::manifest::{
    CITATIONS_SOURCE, LOCAL_RELATIONS_SOURCE, PERSONAL_SOURCE, PRIVATE_CITATIONS_SOURCE,
    ROSTER_SOURCE, SINGLE_SOURCE, TEAM_SOURCE, supports_backup_upgrade,
};
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Seek},
};

// SHA-256 of the released sqlite_schema.sql entries in lexical order, joined by LF.
const CITATIONS_DDL: &str = "6607f75fd9c68e2c858aad345cc0614287a883e78c2ca967aa8cc878f04880c6";
const LOCAL_RELATIONS_DDL: &str =
    "61724962e62a88bf52fced62ebbeddcbeef53de78f546663e87c722c578efab1";
const ROSTER_DDL: &str = "edec4bf13390965ee3b124a580af7a64334f2954d4bfcf03d06096799460a039";
const SINGLE_DDL: &str = "5c375139a07affd41ad31828709d460e0fef419b2f0a269ed336b6a835548dd0";
const TEAM_DDL: &str = "2f4f911da210d613e7bdadcea2cc9b06baf359265eea7ece7c6f0128383f916c";
const PERSONAL_DDL: &str = "2090153f25d5ac9e12140e7f96265378dc253d3c48562ceea03ab8e0c5cd059a";
const SOURCE_DDL: &str = "364fc84eb0d298accf3f600dc813a996b595edffefcb8322c20dc279acf20058";

fn legacy_team(root: Id) -> Id {
    Id::new_v5(&root, b"mcbtodo/root-managers")
}

// These sources already had the same grant graph and management tickets.
fn current_authority(source: &str) -> bool {
    matches!(
        source,
        CITATIONS_SOURCE | PRIVATE_CITATIONS_SOURCE | LOCAL_RELATIONS_SOURCE
    )
}

fn has_citations(source: &str) -> bool {
    matches!(source, CITATIONS_SOURCE | PRIVATE_CITATIONS_SOURCE)
}

// The 0.10 and Phase 2–4 writers shared the same manifest and DDL. Their
// distinguishing facts can occur only in old changes or undo receipts, even
// if every current item has just one interval. The Vault preview's DDL is
// identical to the private citation preview's, but only one issued grants.
fn check_source_features(source: &str, receipt: &Receipt, changes: &[Change]) -> Result<()> {
    let phase = source == LOCAL_RELATIONS_SOURCE;
    ensure!(
        phase
            || !matches!(
                receipt.effect,
                Some(access::Effect::Direct {
                    previous: Previous::Segments(_),
                    ..
                })
            ),
        "unexpected segment receipt in source"
    );
    for change in changes {
        match change {
            Change::Grant(grant) if source != CITATIONS_SOURCE => ensure!(
                !grant.rights.contains(&access::Right::Citations),
                "unexpected citation grant in source"
            ),
            Change::Relation(row) | Change::RemovedRelation(row) if !has_citations(source) => {
                ensure!(
                    row.kind != RelationKind::Cites && row.binding.is_none(),
                    "unexpected citation in local-only source"
                )
            }
            Change::Item(row) | Change::RemovedItem(row) if !phase => ensure!(
                row.extra_blocks.is_empty()
                    && row
                        .execution
                        .runs
                        .iter()
                        .all(|run| run.agent_delivery.is_none()),
                "unexpected Phase work item in source"
            ),
            Change::Proposal(proposal) if !phase => ensure!(
                proposal.plan.basis.is_none()
                    && !proposal
                        .undo
                        .iter()
                        .any(|action| matches!(action, Action::Segments { .. })),
                "unexpected Phase plan in source"
            ),
            _ => (),
        }
    }
    Ok(())
}

// These two spellings exist only while verifying the former singleton
// format. Authenticate the original receipt and bytes before translating.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Handoff {
    from: Id,
    to: Id,
    session: Id,
}
#[derive(Serialize, Deserialize)]
struct LegacyChange {
    transfer: Handoff,
}
#[derive(Serialize, Deserialize)]
struct LegacyEffect {
    transferred: Handoff,
}
#[derive(Serialize, Deserialize)]
struct HandoffReceipt {
    effect: LegacyEffect,
    #[serde(flatten)]
    body: Receipt,
}

fn convert_handoff(
    result: &[u8],
    payload: &[u8],
    hash: &str,
    prev: &str,
    root: Id,
) -> Result<(Receipt, access::RosterEdit)> {
    let mut old: HandoffReceipt = serde_json::from_slice(result)?;
    let row: [LegacyChange; 1] = serde_json::from_slice(payload)?;
    ensure!(
        serde_json::to_vec(&row)? == payload
            && row[0].transfer == old.effect.transferred
            && serde_json::to_vec(&old)? == result,
        "inconsistent source handoff"
    );
    let expected = std::mem::take(&mut old.body.cursor.digest);
    let actual = digest(&serde_json::to_vec(&(
        "workspace.commit",
        SINGLE_SOURCE,
        prev,
        hash,
        &old,
        digest(payload),
    ))?);
    ensure!(actual == expected, "invalid source handoff digest");
    old.body.cursor.digest = actual;
    let t = old.effect.transferred;
    let edit = access::RosterEdit {
        team: legacy_team(root),
        remove: Some(t.from),
        add: Some(t.to),
        session: Some(t.session),
    };
    old.body.effect = Some(access::Effect::Roster(edit));
    Ok((old.body, edit))
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Input {
    User { user: LegacyUser },
    Scope { scope: InputScope },
    Other(Change),
}

#[derive(Deserialize, Serialize)]
struct LegacyUser {
    id: Id,
    name: String,
    owner: bool,
}
#[derive(Deserialize, Serialize)]
struct InputScope {
    id: Id,
    home: Option<Id>,
    rev: u64,
    name: String,
    project: bool,
}

fn convert(bytes: &[u8], source: &str, genesis: bool) -> Result<Vec<Change>> {
    ensure!(
        bytes.len() <= CHANGE_BATCH_BYTES,
        "oversized source payload"
    );
    if current_authority(source) {
        let changes: Vec<Change> = serde_json::from_slice(bytes)?;
        ensure!(
            serde_json::to_vec(&changes)? == bytes,
            "noncanonical source payload"
        );
        return Ok(changes);
    }
    let changes: Vec<Input> = serde_json::from_slice(bytes)?;
    ensure!(
        serde_json::to_vec(&changes)? == bytes,
        "noncanonical source payload"
    );
    changes
        .into_iter()
        .map(|change| {
            Ok(match change {
                Input::User { user: u } => {
                    ensure!(
                        !matches!(source, SINGLE_SOURCE | ROSTER_SOURCE) && u.owner == genesis,
                        "invalid original manager"
                    );
                    Change::User(access::User {
                        id: u.id,
                        name: u.name,
                    })
                }
                Input::Scope { .. } if source != UPGRADE_SOURCE => {
                    anyhow::bail!("unexpected boolean project")
                }
                Input::Scope { scope: s } => Change::Scope(Scope {
                    id: s.id,
                    home: s.home,
                    rev: s.rev,
                    name: s.name,
                    project: s.project.then(Project::default),
                }),
                Input::Other(Change::User(_))
                    if !matches!(source, SINGLE_SOURCE | ROSTER_SOURCE) =>
                {
                    anyhow::bail!("unexpected access change")
                }
                Input::Other(
                    Change::Scope(_) | Change::RemovedItem(_) | Change::Restored { .. },
                ) if source == UPGRADE_SOURCE => anyhow::bail!("unexpected change in source"),
                Input::Other(Change::Roster(e))
                    if source != ROSTER_SOURCE
                        && (e.session.is_some()
                            || !matches!(source, TEAM_SOURCE | SINGLE_SOURCE)) =>
                {
                    anyhow::bail!("unexpected roster")
                }
                Input::Other(Change::Session(ref s)) if s.management => {
                    anyhow::bail!("unexpected source management ticket")
                }
                Input::Other(Change::Grant(ref g))
                    if g.rights.contains(&access::Right::Manage)
                        || (!matches!(source, SINGLE_SOURCE | ROSTER_SOURCE)
                            && matches!(g.subject, access::Subject::Team(_))
                            && (source != TEAM_SOURCE
                                || g.rights.contains(&access::Right::Delegate))) =>
                {
                    anyhow::bail!("unexpected source grant")
                }
                Input::Other(c) => c,
            })
        })
        .collect()
}

#[derive(Default)]
struct Authority {
    facts: Facts,
    founder: Option<Id>,
    tickets: std::collections::BTreeSet<Id>,
}

impl Authority {
    // Reconstruct each ticket's original mode and the actor's actual grant
    // at the time of the old decision. Looking at the final roster would
    // silently promote unrelated tickets or rewrite attribution on departure.
    fn translate(
        &mut self,
        source: &str,
        root: Id,
        actor: Option<&mut access::Attribution>,
        changes: &mut Vec<Change>,
        genesis: bool,
    ) -> Result<()> {
        if genesis {
            let [Change::Scope(_), Change::User(user)] = changes.as_slice() else {
                anyhow::bail!("invalid source genesis");
            };
            self.founder = Some(user.id);
            if matches!(source, ROSTER_SOURCE | SINGLE_SOURCE) {
                changes.extend(initial_team(root, user.id, legacy_team(root)));
            }
        }
        if let Some(actor) = actor
            && actor.grant.is_none()
        {
            let grant = self
                .facts
                .management_grant(actor.user)
                .context("unknown source manager")?;
            actor.grant = Some(grant.id);
        }
        // Only management facts are needed for this translation. Full
        // verification, including ordinary grants, follows on independent reopen.
        for change in changes {
            match change {
                Change::Session(s) => {
                    // Previously a ticket opened for a current manager had
                    // to be an explicit management ticket at the root.
                    if !s.closed && self.facts.management_grant(s.user).is_some() {
                        ensure!(
                            source == ROSTER_SOURCE && s.scope == root,
                            "invalid source manager session"
                        );
                        self.tickets.insert(s.id);
                    }
                    s.management = self.tickets.contains(&s.id);
                }
                Change::Roster(e) if !genesis => {
                    if !matches!(source, SINGLE_SOURCE | ROSTER_SOURCE)
                        || e.team != legacy_team(root)
                    {
                        ensure!(e.session.is_none(), "unexpected roster ticket");
                        continue;
                    }
                    ensure!(
                        e.session.is_some() == e.add.is_some(),
                        "invalid source ticket selection"
                    );
                    if let Some(id) = e.session {
                        self.tickets.insert(id);
                    }
                }
                Change::Restored { local, .. } => {
                    *local = Some(self.facts.recovery_user(*local)?);
                }
                Change::User(_) => (),
                Change::Scope(_) | Change::Roster(_) | Change::Grant(_) if genesis => (),
                _ => continue,
            }
            self.facts.apply(change);
        }
        Ok(())
    }
}

struct Rebound {
    position: u64,
    hash: String,
    seal: String,
    authority: Authority,
}

// Verify every old digest against the original bytes before re-encoding.
// Retain request hashes (intents), UUIDs, events and ordering, including
// decisions with no change payload and therefore no increment in sequence.
fn rebind(
    db: &Connection,
    old: &Cursor,
    expected: &str,
    source: &str,
    mut confirmed: Option<Confirmation>,
    control: &Path,
    owner: &OwnerLock,
) -> Result<Rebound> {
    let mut authority = Authority::default();
    let mut prior_seal = String::new();
    let mut bound = None;
    let mut read = db.prepare(
        "SELECT r.request_hash,r.result,c.parent_hash,c.digest,d.payload
         FROM receipts r LEFT JOIN commits c ON c.commit_id=r.commit_id
         LEFT JOIN changes d ON d.seq=c.seq WHERE r.position=?1",
    )?;
    let (mut prev, mut seal) = (String::new(), String::new());
    let (mut parent, mut digest) = (String::new(), String::new());
    let n: i64 = db.query_row("SELECT count(*) FROM receipts", [], |r| r.get(0))?;
    for pos in 1..=n {
        // Finish each read before updating its source tables.
        let (hash, result, before, after, bytes) = read.query_row([pos], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<Vec<u8>>>(4)?,
            ))
        })?;
        let (mut receipt, handoff) = if source == SINGLE_SOURCE
            && bytes
                .as_deref()
                .is_some_and(|b| b.starts_with(br#"[{"transfer":"#))
        {
            let (r, e) = convert_handoff(
                &result,
                bytes.as_deref().context("missing transfer")?,
                &hash,
                &prev,
                old.root,
            )?;
            bound = e.session;
            (r, Some(e))
        } else {
            (serde_json::from_slice::<Receipt>(&result)?, None)
        };
        let mut new_hash = None;
        if source == UPGRADE_SOURCE {
            ensure!(receipt.cursor.epoch == old.epoch, "unexpected source epoch");
        }
        let mut changes = if let Some(bytes) = bytes {
            ensure!(
                before.as_ref() == Some(&prev) && after.as_ref() == Some(&receipt.cursor.digest),
                "source commit mismatch at {pos}"
            );
            let changes = if let Some(edit) = handoff {
                vec![Change::Roster(edit)]
            } else {
                let converted = convert(&bytes, source, pos == 1)?;
                check_source_features(source, &receipt, &converted)
                    .with_context(|| format!("unsupported source history at receipt {pos}"))?;
                ensure!(
                    source != SINGLE_SOURCE
                        || !converted.iter().any(
                            |c| matches!(c,Change::Roster(e) if e.team==legacy_team(old.root))
                        ),
                    "unexpected reserved roster"
                );
                converted
            };
            if let [Change::Restored { from, local }] = changes.as_slice() {
                ensure!(
                    source == ROSTER_SOURCE || current_authority(source) || local.is_none(),
                    "unexpected recovery binding"
                );
                bound = None;
                let mut base = receipt.cursor.clone();
                base.seq = base.seq.checked_sub(1).context("restore at genesis")?;
                base.epoch = *from;
                base.digest = prev.clone();
                ensure!(
                    hash == restore_hash(&base, &seal, receipt.cursor.epoch)?,
                    "invalid source restore"
                );
                base.digest = parent.clone();
                new_hash = Some(restore_hash(&base, &digest, receipt.cursor.epoch)?);
            }
            if handoff.is_none() {
                bind_commit(source, &prev, &hash, &mut receipt, &bytes)?;
            }
            prev.clone_from(&receipt.cursor.digest);
            changes
        } else {
            ensure!(
                receipt.commit.is_none() && receipt.cursor.digest == prev,
                "source no-op mismatch"
            );
            Vec::new()
        };
        ensure!(
            handoff.is_some() || serde_json::to_vec(&receipt)? == result,
            "source digest mismatch at {pos}"
        );
        prior_seal = seal;
        seal = decision_seal(&prior_seal, &hash, &result)?;
        let hash = new_hash.unwrap_or(hash);
        if !current_authority(source) {
            authority.translate(
                source,
                old.root,
                receipt.actor.as_mut(),
                &mut changes,
                pos == 1,
            )?;
        }
        receipt.cursor.digest.clone_from(&parent);
        let new = Decision::encode(&digest, &parent, &hash, &mut receipt, &changes)?;
        if let Some(id) = receipt.commit {
            ensure!(
                db.prepare_cached(
                    "UPDATE commits SET parent_hash=?1,digest=?2 WHERE commit_id=?3"
                )?
                .execute(params![parent, receipt.cursor.digest, id.as_bytes()])?
                    == 1,
                "missing source commit"
            );
            ensure!(
                db.prepare_cached("UPDATE changes SET payload=?1 WHERE seq=?2")?
                    .execute(params![new.payload, i64::try_from(receipt.cursor.seq)?])?
                    == 1,
                "missing source changes"
            );
        }
        db.prepare_cached("UPDATE receipts SET result=?1,request_hash=?3 WHERE position=?2")?
            .execute(params![new.result, pos, hash])?;
        digest = new.seal;
        parent = receipt.cursor.digest;
    }
    ensure!(
        prev == old.digest && seal == expected,
        "source head or decision mismatch"
    );
    if let Some(ref mut guard) = confirmed {
        guard.recover(control, owner, u64::try_from(n)?, &prior_seal, &seal)?;
    }
    if source == SINGLE_SOURCE {
        let (scope, ticket) = db.query_row("SELECT scope,session FROM root_managers", [], |r| {
            Ok((r.get::<_, [u8; 16]>(0)?, r.get::<_, Option<[u8; 16]>>(1)?))
        })?;
        ensure!(
            scope == *legacy_team(old.root).as_bytes() && ticket.map(Id::from_bytes) == bound,
            "source manager binding mismatch"
        );
    }
    Ok(Rebound {
        position: u64::try_from(n)?,
        hash: parent,
        seal: digest,
        authority,
    })
}

// SQLite can discard a damaged frame and open an internally consistent
// older prefix. Compare the original index, when present, against one rebuilt
// exclusively from the copied database and WAL. Never install the old index.
// WalIndexHdr stores two 48-byte copies. Bytes 12..40 describe the committed
// tail (including frame count, frame checksum and salt). The change counter
// and header checksum are local to a connection and do not survive rebuilds.
fn wal_tail(mut file: &File) -> Result<[u8; 28]> {
    let mut header = [0; 96];
    file.rewind()?;
    file.read_exact(&mut header)?;
    ensure!(
        header[..48] == header[48..] && header[12] == 1,
        "unstable source WAL index"
    );
    Ok(header[12..40].try_into()?)
}

impl Store {
    /// Only for a freshly staged database and WAL pair, never a published
    /// workspace. Copy the original confirmation where required. Re-open through
    /// the ordinary reader to verify every typed row before publication.
    pub fn upgrade_copy(
        control: &Path,
        owner: &OwnerLock,
        index: Option<&File>,
        source: &str,
    ) -> Result<Cursor> {
        Ok(Self::convert_copy(control, owner, index, source, None)?.0)
    }

    /// A verified previous-release backup uses its exact cursor and decision
    /// seal in place of the live owner's confirmation file. Only a private,
    /// unpublished standalone copy may be converted.
    pub fn upgrade_backup(
        control: &Path,
        owner: &OwnerLock,
        source: &str,
        cursor: &Cursor,
        seal: &str,
    ) -> Result<(Cursor, String)> {
        ensure!(
            supports_backup_upgrade(source),
            "unsupported backup contract"
        );
        let (head, digest, converted) =
            Self::convert_copy(control, owner, None, source, Some((cursor, seal)))?;
        Ok((Cursor { digest, ..head }, converted))
    }

    fn convert_copy(
        control: &Path,
        owner: &OwnerLock,
        index: Option<&File>,
        source: &str,
        backup: Option<(&Cursor, &str)>,
    ) -> Result<(Cursor, String, String)> {
        let expected_ddl = match source {
            CITATIONS_SOURCE | PRIVATE_CITATIONS_SOURCE => CITATIONS_DDL,
            LOCAL_RELATIONS_SOURCE => LOCAL_RELATIONS_DDL,
            ROSTER_SOURCE => ROSTER_DDL,
            SINGLE_SOURCE => SINGLE_DDL,
            TEAM_SOURCE => TEAM_DDL,
            PERSONAL_SOURCE => PERSONAL_DDL,
            UPGRADE_SOURCE => SOURCE_DDL,
            _ => anyhow::bail!("unsupported source contract"),
        };
        let personal = source != UPGRADE_SOURCE;
        let confirmed = personal && backup.is_none();
        owner.check(control)?;
        ensure!(
            !control.join("manifest.toml").try_exists()?
                && control.join("confirmed").try_exists()? == confirmed,
            "expected unpublished conversion directory"
        );
        ensure!(
            !control.join("workspace.sqlite3-shm").try_exists()?,
            "expected no staged WAL index"
        );
        let guard = confirmed.then(|| Confirmation::read(control)).transpose()?;
        if backup.is_some() {
            let path = control.join("workspace.sqlite3");
            identity(&path)?;
            crate::standalone::check_standalone(&path)?;
        }
        let (mut db, path, _) = connect(control, backup.is_some())?;
        let (busy, frames): (i64, i64) =
            db.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let page = u64::from(db.pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0))?);
        let len = fs::metadata(path.with_extension("sqlite3-wal"))?.len();
        if let Some(original) = index {
            let rebuilt = File::open(path.with_extension("sqlite3-shm"))?;
            ensure!(
                wal_tail(original)? == wal_tail(&rebuilt)?,
                "source WAL and its recorded tail differ"
            );
        }
        // After a checkpoint SQLite may have reused only the front of a
        // longer WAL. Accept unused space only if the original index agrees.
        ensure!(
            busy == 0
                && (personal && frames == 0 && len == 0
                    || frames > 0
                        && len >= 32
                        && (len - 32).is_multiple_of(page + 24)
                        && (index.is_some() || (len - 32) / (page + 24) == u64::try_from(frames)?)),
            "incomplete or ambiguous source WAL, preserve the original files"
        );
        db.pragma_update(None, "foreign_keys", false)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            digest(schema(&tx)?.join("\n").as_bytes()) == expected_ddl,
            "unexpected upgrade source schema"
        );

        let (old, seal) = inspect_head(&tx, source)?;
        if let Some((expected, decision)) = backup {
            ensure!(
                &old == expected && seal == decision,
                "backup cursor or decision mismatch"
            );
        }
        let Rebound {
            position,
            hash,
            seal: converted,
            authority,
        } = rebind(&tx, &old, &seal, source, guard, control, owner)?;
        if !has_citations(source) {
            create_table(&tx, "CREATE TABLE citations(")?;
        }
        if !current_authority(source) {
            translate_authority(&tx, source, old.root, authority)?;
        }
        tx.execute(
            "UPDATE vault SET contract=?1, head_hash=?2, seal=?3",
            params![contract(), hash, converted],
        )?;
        tx.commit()?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
        db.close().map_err(|(_, e)| e)?;
        if confirmed {
            fs::remove_file(control.join("confirmed"))?;
        }
        Confirmation::install(control, owner, position, &converted)?;
        Ok((old, hash, converted))
    }
}

fn create_table(db: &Connection, prefix: &str) -> Result<()> {
    let ddl = rows::SCHEMA
        .split(';')
        .map(str::trim)
        .find(|s| s.starts_with(prefix))
        .context("missing workspace DDL")?;
    db.execute_batch(ddl)?;
    Ok(())
}

fn translate_authority(
    tx: &Connection,
    source: &str,
    root: Id,
    authority: Authority,
) -> Result<()> {
    let personal = source != UPGRADE_SOURCE;
    let roster = source == ROSTER_SOURCE;
    let single = source == SINGLE_SOURCE;
    let team = source == TEAM_SOURCE || single || roster;
    let founder = authority.founder.context("missing source genesis")?;
    if !personal {
        tx.execute_batch("CREATE TEMP TABLE original AS SELECT * FROM scopes; DROP TABLE scopes;")?;
        create_table(tx, "CREATE TABLE scopes(")?;
        tx.execute_batch("INSERT INTO scopes(id,name,project) SELECT id,name,project FROM original; DROP TABLE original;")?;
    }
    let create = |prefix: &str| create_table(tx, prefix);
    if team {
        tx.execute_batch(
            "CREATE TEMP TABLE old_roster AS SELECT * FROM roster; DROP TABLE roster;",
        )?;
    }
    create("CREATE TABLE roster(")?;
    create("CREATE TABLE local_binding(")?;
    if roster {
        ensure!(
            !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM old_roster WHERE local=1 AND scope<>?1)",
                [legacy_team(root).as_bytes()],
                |r| r.get::<_, bool>(0),
            )?,
            "invalid source local binding"
        );
        tx.execute_batch("INSERT INTO local_binding SELECT 1,user FROM old_roster WHERE local=1;")?;
    } else if single {
        tx.execute_batch(
            "INSERT INTO roster SELECT scope,member FROM root_managers;
                 INSERT INTO local_binding SELECT 1,member FROM root_managers WHERE session IS NULL;
                 DROP TABLE root_managers;",
        )?;
    } else {
        tx.execute_batch(
            "CREATE TEMP TABLE old_grants AS SELECT * FROM grants; DROP TABLE grants;
                CREATE TEMP TABLE prior_users AS SELECT * FROM users; DROP TABLE users;",
        )?;
        create("CREATE TABLE users(")?;
        create("CREATE TABLE grants(")?;
        tx.execute_batch("INSERT INTO users SELECT id,name FROM prior_users;")?;
        let inserted = tx.execute(
            "INSERT INTO local_binding SELECT 1,id FROM prior_users WHERE owner=1",
            [],
        )?;
        ensure!(inserted == 1, "missing manager");
        if team {
            tx.execute_batch("INSERT INTO grants SELECT * FROM old_grants;")?;
        } else {
            tx.execute_batch(
                "INSERT INTO grants(id,issuer,user,scope,rights,parent,revoked)
                    SELECT id,issuer,user,scope,rights,parent,revoked FROM old_grants;",
            )?;
        }
        tx.execute_batch("DROP TABLE old_grants; DROP TABLE prior_users;")?;
    }
    if team {
        tx.execute_batch(
            "INSERT INTO roster SELECT scope,user FROM old_roster; DROP TABLE old_roster;",
        )?;
    }
    tx.execute_batch(
        "CREATE TEMP TABLE old_sessions AS SELECT * FROM sessions; DROP TABLE sessions;",
    )?;
    create("CREATE TABLE sessions(")?;
    tx.execute_batch(
        "INSERT INTO sessions SELECT *,0 FROM old_sessions; DROP TABLE old_sessions;",
    )?;
    for id in authority.tickets {
        ensure!(
            tx.prepare_cached("UPDATE sessions SET management=1 WHERE id=?1")?
                .execute([id.as_bytes()])?
                == 1,
            "missing source management session"
        );
    }
    rows::write(tx, &Change::Grant(access::bootstrap(root, founder)))?;
    if roster || single {
        let [scope, _, team_grant, retirement] = initial_team(root, founder, legacy_team(root));
        // Current roster rows came from the original head, not genesis.
        for change in [scope, team_grant, retirement] {
            rows::write(tx, &change)?;
        }
    }
    Ok(())
}

#[test]
fn converted_admission_preserves_exact_selected_ticket_and_actor_at_each_decision() -> Result<()> {
    use access::{Attribution, RosterEdit, Session, Subject, User};
    let [root, founder, next, ordinary, selected, extra] = [1, 2, 3, 4, 5, 6].map(Id::from_u128);
    let team = legacy_team(root);
    let user = |id| {
        Change::User(User {
            id,
            name: format!("User {id}"),
        })
    };
    let ticket = |id: Id| {
        Change::Session(Session {
            id,
            user: next,
            scope: root,
            verifier: digest(id.as_bytes()),
            management: false,
            closed: false,
        })
    };
    let mut source = Authority::default();
    let mut genesis = vec![Change::Scope(Facts::root(root, "Test")?), user(founder)];
    source.translate(ROSTER_SOURCE, root, None, &mut genesis, true)?;
    let mut replay = Facts::default();
    for change in &genesis {
        replay.apply(change);
    }
    let grant = replay.management_grant(founder).unwrap();
    assert_eq!(grant.subject, Subject::Team(team));
    let grant = grant.id;
    let changes = [
        user(next),
        ticket(ordinary),
        ticket(selected),
        Change::Roster(RosterEdit {
            team,
            remove: None,
            add: Some(next),
            session: Some(selected),
        }),
        ticket(extra),
        Change::Roster(RosterEdit {
            team,
            remove: Some(founder),
            add: None,
            session: None,
        }),
    ];
    for change in changes {
        let successor = replay.management_grant(next).is_some();
        let mut actor = Attribution {
            user: if successor { next } else { founder },
            session: successor.then_some(selected),
            scope: root,
            grant: None,
            input: "cli".into(),
        };
        let mut batch = vec![change];
        source.translate(ROSTER_SOURCE, root, Some(&mut actor), &mut batch, false)?;
        assert_eq!(actor.grant, Some(grant));
        replay.access_effect(&batch[0], Some(&actor))?;
        replay.apply(&batch[0]);
    }
    let state = replay.into_state(root)?;
    assert!(state.local_user().is_none());
    assert!(state.is_manager(next));
    assert!(!state.is_manager(founder));
    assert!(state.session(ordinary).unwrap().closed);
    assert!(!state.session(ordinary).unwrap().management);
    for id in [selected, extra] {
        let s = state.session(id).unwrap();
        assert!(s.management && !s.closed);
    }
    assert_eq!(source.tickets, [selected, extra].into());
    Ok(())
}
