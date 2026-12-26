//! Both shapes use the same object identity, revision and home. Only the
//! local shape has a target foreign key. A citation owns no remote object.
use super::*;

fn local_kind(kind: RelationKind) -> Result<&'static str> {
    match kind {
        RelationKind::Requires => Ok("requires"),
        RelationKind::Describes => Ok("describes"),
        RelationKind::Cites => anyhow::bail!("citation without a binding"),
    }
}

fn target_kind(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Resource => "resource",
        TargetKind::WorkItem => "work_item",
        TargetKind::Scope => "scope",
    }
}

pub(super) fn write(db: &Connection, r: &Relation, remove: bool) -> Result<()> {
    if !remove {
        object(db, r.id, "relation", Some(r.home), r.rev)?;
    }
    // A move can update home and revision only. Even a pin-only replacement
    // must remove the exact old row and introduce a fresh relation identity.
    let insert = !remove && r.rev == 1;
    let matched = if let Some(b) = &r.binding {
        ensure!(r.kind == RelationKind::Cites, "unexpected relation binding");
        let args = params![
            r.id.as_bytes(),
            r.source.as_bytes(),
            b.vault.as_bytes(),
            b.epoch.as_bytes(),
            target_kind(b.kind),
            r.target.as_bytes(),
            b.pin
        ];
        if insert {
            db.prepare_cached(
                "INSERT INTO citations(id,source,vault,epoch,target_kind,target,pin)
                VALUES(?1,?2,?3,?4,?5,?6,?7)",
            )?
            .execute(args)?
                == 1
        } else if remove {
            db.prepare_cached(
                "DELETE FROM citations WHERE id=?1 AND source=?2 AND vault=?3
                AND epoch=?4 AND target_kind=?5 AND target=?6 AND pin IS ?7",
            )?
            .execute(args)?
                == 1
        } else {
            db.prepare_cached(
                "SELECT 1 FROM citations WHERE id=?1 AND source=?2 AND vault=?3
                AND epoch=?4 AND target_kind=?5 AND target=?6 AND pin IS ?7",
            )?
            .exists(args)?
        }
    } else {
        let args = params![
            r.id.as_bytes(),
            local_kind(r.kind)?,
            r.source.as_bytes(),
            r.target.as_bytes()
        ];
        if insert {
            db.prepare_cached("INSERT INTO relations(id,kind,source,target) VALUES(?1,?2,?3,?4)")?
                .execute(args)?
                == 1
        } else if remove {
            db.prepare_cached(
                "DELETE FROM relations WHERE id=?1 AND kind=?2 AND source=?3 AND target=?4",
            )?
            .execute(args)?
                == 1
        } else {
            db.prepare_cached(
                "SELECT 1 FROM relations WHERE id=?1 AND kind=?2 AND source=?3 AND target=?4",
            )?
            .exists(args)?
        }
    };
    ensure!(matched, "missing or changed relation {}", r.id);
    if remove {
        let deleted = db
            .prepare_cached(
                "DELETE FROM objects WHERE id=?1 AND kind='relation' AND home=?2 AND rev=?3",
            )?
            .execute(params![
                r.id.as_bytes(),
                r.home.as_bytes(),
                i64::try_from(r.rev)?
            ])?;
        ensure!(deleted == 1, "missing or changed relation header");
    }
    Ok(())
}

pub(super) fn verify(db: &Connection, relations: &[Relation]) -> Result<()> {
    matches_rows(
        db,
        "relations",
        "SELECT r.id,o.kind,o.home,o.rev,r.kind,r.source,r.target
         FROM relations r JOIN objects o ON r.id=o.id ORDER BY r.id",
        relations.iter().filter(|r| r.binding.is_none()),
        |row, r| {
            Ok(header(row, r.id, "relation", Some(r.home), r.rev)?
                && row.get_ref(4)?.as_str()? == local_kind(r.kind)?
                && uuid(row, 5)? == r.source
                && uuid(row, 6)? == r.target)
        },
    )?;
    matches_rows(
        db,
        "citations",
        "SELECT c.id,o.kind,o.home,o.rev,c.source,c.vault,c.epoch,c.target_kind,c.target,c.pin
         FROM citations c JOIN objects o ON c.id=o.id ORDER BY c.id",
        relations
            .iter()
            .filter_map(|r| Some((r, r.binding.as_ref()?))),
        |row, (r, b)| {
            Ok(header(row, r.id, "relation", Some(r.home), r.rev)?
                && r.kind == RelationKind::Cites
                && uuid(row, 4)? == r.source
                && uuid(row, 5)? == b.vault
                && uuid(row, 6)? == b.epoch
                && row.get_ref(7)?.as_str()? == target_kind(b.kind)
                && uuid(row, 8)? == r.target
                && row.get::<_, Option<String>>(9)? == b.pin)
        },
    )
}
