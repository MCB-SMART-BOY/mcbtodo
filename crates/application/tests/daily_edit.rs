#![cfg(feature = "meros-graph")]

use anyhow::Result;
use chrono_tz::Asia::Shanghai;
use mcbtodo_application::{MerosWorkUnitGraph, meros_graph::DailyRequest};
use mcbtodo_domain::{
    DailyQuery, DailyResult, Edit, EditReceipt, Id, WorkUnitStatus,
    time::{DateSpan, DateTimeSpan},
};
use mcbtodo_vault::{CaptureMode, Vault, WriteError};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

struct Day {
    home: TempDir,
    service: MerosWorkUnitGraph,
}
impl Day {
    fn new() -> Result<Self> {
        Ok(Self {
            home: tempdir()?,
            service: MerosWorkUnitGraph::local_incremental()?,
        })
    }
    fn root(&self) -> &Path {
        self.home.path()
    }
    fn vault(&self) -> Result<Vault> {
        Vault::load(self.root(), Shanghai)
    }
    fn edit(&self, op: Edit) -> Result<EditReceipt> {
        let command = self
            .service
            .submit_edit(self.root(), Shanghai, None, op)?
            .wait()??;
        assert!(
            command.update.is_ok(),
            "{:?}",
            command.update.as_ref().err()
        );
        Ok(command.feedback.clone())
    }
    fn at(
        &self,
        work: &EditReceipt,
        from: Option<DateTimeSpan>,
        start: &str,
        end: &str,
        preview: bool,
    ) -> Result<EditReceipt> {
        self.edit(Edit::Schedule {
            target: work.id.to_string(),
            revision: Some(work.revision.clone()),
            replace: from,
            start: format!("2026-12-18 {start}"),
            end: end.into(),
            preview,
        })
    }
    fn first(&self) -> Result<Id> {
        let day = "2026-12-18".parse()?;
        let query = DailyRequest {
            query: DailyQuery::Today { date: Some(day) },
            offset: 0,
            limit: 1,
            version: None,
        };
        let result = self
            .service
            .submit_daily(
                self.root(),
                Shanghai,
                CaptureMode::Verify,
                query,
                None,
                None,
            )?
            .wait()??;
        let DailyResult::Today { items, .. } = result.page?.data else {
            unreachable!()
        };
        Ok(items[0].id)
    }
}
fn add(title: &str, after: &[&str]) -> Edit {
    Edit::Add {
        title: title.into(),
        to: None,
        after: after.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn empty_vault_to_unlocked_work_in_one_shared_view() -> Result<()> {
    let d = Day::new()?;
    let day = "2026-12-18".parse()?;
    let window = DateSpan::new(day, day)?;
    let view = d
        .service
        .views(d.root(), Shanghai, window, None, CaptureMode::Verify)?;
    assert!(view.graph.is_empty());
    assert!(d.edit(add("ghost", &["missing"])).is_err());
    assert!(!d.root().join("projects").exists());
    let added = d
        .service
        .submit_edit(
            d.root(),
            Shanghai,
            Some((window, view.version)),
            add("draft", &[]),
        )?
        .wait()??;
    let active = added.views().unwrap().unwrap();
    assert_eq!(active.timings.publications, 1);
    assert_eq!(active.timings.committed, 3);
    assert_eq!(active.graph.len(), 1);
    let first = &added.feedback;
    let second = d
        .service
        .submit_edit(
            d.root(),
            Shanghai,
            Some((window, active.version)),
            add("review", &["draft", "draft"]),
        )?
        .wait()??;
    let update = second.views().unwrap().unwrap();
    assert_eq!(update.timings.vault.graph_splices, 1);
    assert_eq!(update.timings.vault.parsed, 0);
    assert!(
        update
            .graph
            .iter()
            .any(|(_, node)| node.id == second.feedback.id && node.blocked)
    );
    assert_eq!(d.vault()?.tasks().count(), 1);
    assert!(matches!(
        d.service
            .submit_done(d.root(), Shanghai, None, "review".into(), None, Id::max())?
            .wait()?,
        Err(WriteError::Blocked { .. })
    ));
    let done = d
        .service
        .submit_done(
            d.root(),
            Shanghai,
            Some((window, update.version)),
            "draft".into(),
            Some(first.revision.clone()),
            Id::max(),
        )?
        .wait()??;
    assert_eq!(done.feedback.unlocked[0].id, second.feedback.id);
    assert_eq!(
        done.views().unwrap().unwrap().graph_state,
        [
            (0, first.id, WorkUnitStatus::Completed, false),
            (1, second.feedback.id, WorkUnitStatus::Todo, false)
        ]
    );
    assert!(d.at(first, None, "19:00", "20:00", false).is_err());
    Ok(())
}

#[test]
fn preview_move_and_resort_across_pages_with_stale_guard() -> Result<()> {
    let d = Day::new()?;
    let a = d.edit(add("材料", &[]))?;
    let b = d.edit(add("送审", &["材料"]))?;
    let date = Some("2026-12-19".parse()?);
    let a = d.edit(Edit::Due {
        target: "材料".into(),
        revision: Some(a.revision),
        date,
    })?;
    let a = d.at(&a, None, "08:00", "09:00", false)?;
    let b = d.at(&b, None, "10:00", "11:00", false)?;
    assert_eq!(d.first()?, a.id);
    let before = d.vault()?;
    let preview = d.at(&a, a.after, "09:30", "10:30", true)?;
    assert!(!preview.changed && preview.preview);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].id, b.id);
    assert_eq!(preview.conflicts[0].title, "送审");
    assert_eq!(preview.revision, a.revision);
    assert!(before.has_same_documents(&d.vault()?));
    let moved = d.at(&a, a.after, "11:00", "12:00", false)?;
    assert!(moved.conflicts.is_empty());
    assert_eq!(d.first()?, b.id);
    assert!(d.at(&a, a.after, "12:00", "13:00", false).is_err());
    assert!(d.at(&moved, a.after, "12:00", "13:00", false).is_err());
    assert!(d.at(&moved, None, "11:00", "12:00", false).is_err());
    let same = d.at(&moved, moved.after, "11:00", "12:00", false)?;
    assert!(!same.changed);
    let second = d.at(&moved, None, "13:00", "14:00", false)?;
    let later = d.at(&second, second.after, "15:00", "16:00", false)?;
    let now = d.vault()?;
    let work = &now.work_unit(a.id).unwrap().data;
    assert_eq!(work.time_blocks.len(), 2);
    assert_eq!(Some(work.time_blocks[0].when), moved.after);
    assert_eq!(Some(work.time_blocks[1].when), later.after);
    assert_eq!(
        work.deadline,
        date.map(|value| mcbtodo_domain::time::Deadline::Date { value })
    );
    let path = now.source(a.id).unwrap();
    let external = format!("{}\n外部编辑\n", fs::read_to_string(path)?);
    fs::write(path, &external)?;
    assert!(d.at(&later, later.after, "16:00", "17:00", false).is_err());
    assert_eq!(fs::read_to_string(path)?, external);
    let cleared = d.edit(Edit::Due {
        target: "材料".into(),
        revision: None,
        date: None,
    })?;
    assert!(cleared.changed && d.vault()?.deadline(a.id) == Some(None));
    assert!(fs::read_to_string(path)?.ends_with("外部编辑\n"));
    Ok(())
}

#[test]
fn preview_is_not_a_reservation_and_fresh_conflicts_reach_the_writer() -> Result<()> {
    let d = Day::new()?;
    let a = d.edit(add("a", &[]))?;
    let b = d.edit(add("b", &[]))?;
    let plan = d.at(&a, None, "09:00", "10:00", true)?;
    assert!(plan.preview && plan.conflicts.is_empty());
    let other = d.at(&b, None, "09:30", "10:30", false)?;
    assert!(other.changed);
    let result = d.at(&plan, None, "09:00", "10:00", false)?;
    assert!(result.changed);
    assert_eq!(result.conflicts[0].id, other.id);
    assert_eq!(result.conflicts.len(), 1);
    let second = d.edit(Edit::Add {
        title: "a".into(),
        to: Some("日常".into()),
        after: vec![],
    })?;
    assert_ne!(second.id, a.id);
    assert!(
        d.edit(Edit::Due {
            target: "a".into(),
            date: Some("2026-12-19".parse()?),
            revision: None
        })
        .is_err()
    );
    assert!(d.vault()?.work_units().all(|d| d.data.deadline.is_none()));
    Ok(())
}

#[test]
fn filing_recovers_a_published_leaf_without_creating_a_second_work_item() -> Result<()> {
    let mut d = Day::new()?;
    let note = d.edit(Edit::Capture {
        title: "书目".into(),
    })?;
    let source = d.vault()?.source(note.id).unwrap().to_owned();
    let original = format!("{}\n参考资料\n", fs::read_to_string(&source)?);
    fs::write(&source, &original)?;
    let file = || Edit::File {
        target: note.id.to_string(),
        revision: None,
    };
    assert!(
        d.edit(Edit::File {
            target: note.id.to_string(),
            revision: Some(note.revision)
        })
        .is_err()
    );
    let work = d.edit(file())?;
    assert!(work.changed);
    assert!(!d.edit(file())?.changed);
    let path = d.vault()?.source(work.id).unwrap().to_owned();
    let published = fs::read_to_string(&path)?;
    assert!(published.contains("参考资料"));
    // Crash after durable destination, before assigning the inbox source.
    fs::write(&source, &original)?;
    d.service = MerosWorkUnitGraph::local_incremental()?;
    fs::write(&path, format!("{published}unrelated"))?;
    assert!(d.edit(file()).is_err());
    assert_eq!(fs::read_to_string(&source)?, original);
    fs::write(&path, &published)?;
    let recovered = d.edit(file())?;
    assert_eq!(recovered.id, work.id);
    assert_eq!(d.vault()?.work_units().count(), 1);
    assert!(fs::read_to_string(&source)?.contains("参考资料"));
    let report = serde_json::to_value(Vault::rehearse_work_item_migration(
        d.root(),
        Shanghai,
        None,
    )?)?;
    assert_eq!(report["verified"]["inbox_targets"], 1, "{report}");
    Ok(())
}

// All clients read from this same owner. The selected date changes the
// reasons even when no document changes and the observation is reused.
impl Day {
    fn review(&self, date: &str) -> Result<Vec<mcbtodo_domain::ReviewItem>> {
        let request = DailyRequest {
            query: DailyQuery::Review {
                date: Some(date.parse()?),
            },
            version: None,
            offset: 0,
            limit: 100,
        };
        let page = self
            .service
            .submit_daily(
                self.root(),
                Shanghai,
                CaptureMode::Verify,
                request,
                None,
                None,
            )?
            .wait()??
            .page?;
        let DailyResult::Review { items, .. } = page.data else {
            unreachable!()
        };
        Ok(items)
    }
    fn rename(&self, id: Id, title: &str) -> Result<EditReceipt> {
        self.edit(Edit::Rename {
            target: id.to_string(),
            title: title.to_owned(),
            revision: None,
        })
    }
    fn edge(&self, id: Id, prerequisite: Id, add: bool) -> Result<EditReceipt> {
        self.edit(Edit::Dependency {
            target: id.to_string(),
            prerequisite: prerequisite.to_string(),
            revision: None,
            add,
        })
    }
    fn restore(&self, edited: &EditReceipt, proof: Option<String>) -> Result<EditReceipt> {
        self.edit(Edit::Undo {
            target: edited.id.to_string(),
            revision: Some(edited.revision.clone()),
            proof,
        })
    }
}

#[test]
fn yesterday_counts_once_and_tracks_midnight_future_blocks_and_relocking() -> Result<()> {
    let d = Day::new()?;
    let a = d.edit(add("write", &[]))?;
    let b = d.edit(add("check", &["write"]))?;
    let overnight = d.edit(add("night", &[]))?;
    d.at(&overnight, None, "22:00", "2026-12-19 01:00", false)?;
    let due = d.edit(Edit::Due {
        target: a.id.to_string(),
        date: Some("2026-12-18".parse()?),
        revision: None,
    })?;
    let early = d.at(&due, None, "08:00", "09:00", false)?;
    let last = d.at(&early, None, "23:00", "2026-12-19 00:00", false)?;
    assert_eq!(d.review("2026-12-18")?.len(), 1);
    let rows = d.review("2026-12-19")?;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].overdue && rows[0].unscheduled && rows[0].yesterday);
    assert_eq!(rows[0].previous, last.after);
    assert_eq!(rows[1].item.id, b.id);
    assert!(rows[1].item.blocked);
    d.edit(Edit::Schedule {
        target: a.id.to_string(),
        revision: Some(last.revision),
        start: "2026-12-20 09:00".into(),
        end: "10:00".into(),
        replace: None,
        preview: false,
    })?;
    let rows = d.review("2026-12-19")?;
    assert!(rows[0].yesterday && !rows[0].unscheduled);
    let done = || {
        d.service
            .submit_done(d.root(), Shanghai, None, a.id.to_string(), None, Id::max())
            .unwrap()
            .wait()
            .unwrap()
            .unwrap()
    };
    let completed = done();
    assert_eq!(completed.feedback.unlocked[0].id, b.id);
    assert!(!d.review("2026-12-19")?[0].item.blocked);
    let reopen = d.edit(Edit::Reopen {
        target: a.id.to_string(),
        revision: Some(completed.feedback.revision.clone()),
    })?;
    assert!(d.review("2026-12-19")?[1].item.blocked);
    d.restore(&reopen, None)?;
    assert!(!d.review("2026-12-19")?[0].item.blocked);
    assert!(!done().feedback.completed);
    let events = || mcbtodo_vault::VaultStore::new(d.root(), Shanghai).work_unit_completed_events();
    assert_eq!(events()?.len(), 1);
    d.edit(Edit::Reopen {
        target: a.id.to_string(),
        revision: None,
    })?;
    let again = done();
    assert_ne!(again.feedback.event_id, completed.feedback.event_id);
    let restored = d.edit(Edit::Undo {
        target: a.id.to_string(),
        revision: Some(again.feedback.revision.clone()),
        proof: None,
    })?;
    assert_eq!(events()?.len(), 2);
    assert!(d.review("2026-12-19")?[1].item.blocked);
    assert!(d.restore(&restored, None).is_err());
    Ok(())
}

#[test]
fn removed_last_edge_and_undo_both_validate_the_actual_dag() -> Result<()> {
    let d = Day::new()?;
    let a = d.edit(add("A", &[]))?;
    let b = d.edit(add("B", &["A"]))?;
    let removed = d.edge(b.id, a.id, false)?;
    assert!(removed.changed);
    assert!(!d.edge(b.id, a.id, false)?.changed);
    assert!(!d.vault()?.task_graph().blocked(b.id));
    let reverse = d.edge(a.id, b.id, true)?;
    assert!(d.edge(b.id, a.id, true).is_err());
    assert!(d.restore(&removed, None).is_err());
    assert!(
        d.edit(Edit::PreviewUndo {
            target: b.id.to_string(),
            revision: None
        })
        .is_err()
    );
    d.restore(&reverse, None)?;
    d.restore(&removed, None)?;
    assert!(d.vault()?.task_graph().blocked(b.id));
    assert_eq!(d.vault()?.revision(b.id).unwrap().digest(), b.revision);
    Ok(())
}

#[test]
fn restart_undo_proof_prevents_switching_the_restore_target_and_external_writes_win() -> Result<()>
{
    let state = tempdir()?;
    let service = || {
        MerosWorkUnitGraph::start_live(
            mcbtodo_vault::VaultSession::default().with_history(state.path().to_owned()),
        )
    };
    let mut d = Day {
        home: tempdir()?,
        service: service()?,
    };
    let a = d.edit(add("A", &[]))?;
    let b = d.rename(a.id, "B")?;
    let preview = || Edit::PreviewUndo {
        target: b.id.to_string(),
        revision: Some(b.revision.clone()),
    };
    let plan = d.edit(preview())?;
    assert!(!plan.changed && plan.preview);
    let proof = plan.undo.unwrap().proof;
    d.rename(a.id, "C")?;
    assert_eq!(d.rename(a.id, "B")?.revision, b.revision);
    d.service = service()?;
    assert!(d.restore(&b, Some(proof)).is_err());
    let plan = d.edit(preview())?.undo.unwrap();
    assert_eq!(
        plan.proof,
        d.restore(&b, Some(plan.proof.clone()))?.revision
    );
    let again = d.rename(a.id, "D")?;
    let v = d.vault()?;
    let file = v.source(a.id).unwrap();
    let external = format!("{}\nNever discard this note\n", fs::read_to_string(file)?);
    fs::write(file, &external)?;
    assert!(d.restore(&again, None).is_err());
    assert!(
        d.edit(Edit::Undo {
            target: "D".into(),
            revision: None,
            proof: None
        })
        .is_err()
    );
    assert_eq!(external, fs::read_to_string(file)?);
    let record = fs::read_dir(state.path().join("daily-undo"))?
        .next()
        .unwrap()?
        .path();
    fs::write(record, "broken")?;
    assert!(
        d.edit(Edit::Undo {
            target: "D".into(),
            revision: None,
            proof: None
        })
        .is_err()
    );
    assert_eq!(external, fs::read_to_string(file)?);
    Ok(())
}

#[test]
fn timezone_change_moves_a_fixed_block_across_midnight_without_editing_its_file() -> Result<()> {
    let d = Day::new()?;
    let added = d.edit(add("Midnight", &[]))?;
    let scheduled = d.at(&added, None, "00:15", "00:45", false)?;
    let original = d.vault()?.revision(added.id).unwrap().clone();
    let agenda = |zone, day: &str| -> Result<Vec<Id>> {
        let date = day.parse()?;
        let query = DailyRequest {
            query: DailyQuery::Today { date: Some(date) },
            offset: 0,
            limit: 10,
            version: None,
        };
        let result = d
            .service
            .submit_daily(d.root(), zone, CaptureMode::Verify, query, None, None)?
            .wait()??;
        let DailyResult::Today {
            date: returned,
            items,
        } = result.page?.data
        else {
            unreachable!()
        };
        assert_eq!(returned, date);
        Ok(items.into_iter().map(|item| item.id).collect())
    };
    let utc = chrono_tz::UTC;
    for (zone, day, expected) in [
        (Shanghai, "2026-12-18", vec![added.id]),
        (utc, "2026-12-18", vec![]),
        (utc, "2026-12-17", vec![added.id]),
        (Shanghai, "2026-12-17", vec![]),
        (Shanghai, "2026-12-18", vec![added.id]),
    ] {
        assert_eq!(agenda(zone, day)?, expected, "{zone} {day}");
    }
    assert_eq!(scheduled.revision, original.digest());
    assert_eq!(*d.vault()?.revision(added.id).unwrap(), original);
    Ok(())
}
