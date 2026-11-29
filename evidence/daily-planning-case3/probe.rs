//! Compiled in the archived daemon's runtime module to use its test clock.
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, TimeDelta};
use mcbtodo_domain::{
    Availability, CalendarEvent, CalendarKind, Id, Occurrence,
    scheduling::{
        AvailabilityQuery, CandidateBlock, ConflictCheckOptions, OccupancySource,
        RevisionExpectation, ScheduleSnapshot, ScheduledCalendarEvent, SchedulingSource,
        SlotRequest, WorkSchedule, WorkWindow,
    },
    time::DateTimeSpan,
};
use mcbtodo_ports::process::LaunchedWorker;
use mcbtodo_storage_sqlite::run_store::RunStore;
use serde_json::Value;

use super::*;

const NY: chrono_tz::Tz = chrono_tz::America::New_York;

struct NoProcess;

impl ProcessLauncher for NoProcess {
    fn launch_worker(&self, _: &Path, _: &Path) -> std::io::Result<LaunchedWorker> {
        Err(std::io::Error::other(
            "Case 3 clock graph has only a host report action",
        ))
    }
}

fn start(home: &Path, clock: &Arc<Mutex<DateTime<Utc>>>) -> Result<Runtime> {
    let paths = WorkspacePaths::from_home(home.to_owned());
    let store = RunStore::open(&paths.workflow_database_path())?;
    let mut runtime = Runtime::new(&paths.state_dir(), paths.clone(), store, NoProcess, 1)?;
    let clock = clock.clone();
    runtime.scheduler = Scheduler::with_clock(move || *clock.lock().unwrap());
    Ok(runtime)
}

fn text(value: &Value) -> &str {
    value.as_str().expect("fixture string")
}

fn row_dates(rows: &[RunSummary]) -> Vec<DateTime<Utc>> {
    let mut dates = rows
        .iter()
        .map(|run| run.due_at.unwrap())
        .collect::<Vec<_>>();
    dates.sort_unstable();
    dates
}

fn clock_probe(root: &Path, fixture: &Value, name: &str) -> Result<Value> {
    let home = root.join(name);
    let first: DateTime<Utc> = match name {
        "catch" => text(&fixture["offline"]["consumed"]),
        _ => text(&fixture[name][0]),
    }
    .parse()?;
    let clock = Arc::new(Mutex::new(first - TimeDelta::seconds(1)));
    let mut runtime = start(&home, &clock)?;
    let revision = fs::read_to_string(home.join("revision"))?.trim().to_owned();
    let id = text(&fixture["scheduleId"]).parse::<Uuid>()?;
    let response = runtime.handle(WorkflowRequest::AddSchedule {
        id,
        revision,
        trigger: serde_json::from_value(json!({
            "kind": "cron",
            "expression": fixture["cron"],
            "timezone": fixture["timezone"],
            "fold": fixture["fold"]
        }))?,
        missed: serde_json::from_value(json!({"policy": fixture["missed"]}))?,
        overlap: Overlap::Queue,
    });
    let Response::Workflow(WorkflowResponse::Schedule(registered)) = response else {
        anyhow::bail!("schedule was not registered: {response:?}");
    };
    assert_eq!(registered.next_at, Some(first));
    runtime.tick()?;
    assert!(runtime.store.list(None)?.0.is_empty());
    *clock.lock().unwrap() = first;
    runtime.tick()?;
    runtime.tick()?;
    let (rows, _) = runtime.store.list(None)?;
    assert_eq!(row_dates(&rows), [first]);
    let first_id = rows[0].id;

    let second: DateTime<Utc> = if name == "catch" {
        *clock.lock().unwrap() = text(&fixture["offline"]["stoppedAt"]).parse()?;
        runtime.tick()?;
        assert_eq!(row_dates(&runtime.store.list(None)?.0), [first]);
        drop(runtime);
        *clock.lock().unwrap() = text(&fixture["offline"]["reopenedAt"]).parse()?;
        runtime = start(&home, &clock)?;
        assert_eq!(row_dates(&runtime.store.list(None)?.0), [first]);
        text(&fixture["asOf"]).parse()?
    } else {
        let due: DateTime<Utc> = text(&fixture[name][1]).parse()?;
        *clock.lock().unwrap() = due - TimeDelta::seconds(1);
        runtime.tick()?;
        assert_eq!(row_dates(&runtime.store.list(None)?.0), [first]);
        *clock.lock().unwrap() = due;
        due
    };
    runtime.tick()?;
    runtime.tick()?;
    let (before, _) = runtime.store.list(None)?;
    assert_eq!(row_dates(&before), [first, second]);
    assert!(
        before
            .iter()
            .any(|row| row.id == first_id && row.due_at == Some(first))
    );
    assert!(
        before
            .iter()
            .all(|row| row.schedule_id == Some(id) && row.state == RunState::Succeeded)
    );
    let Response::Workflow(WorkflowResponse::Schedule(summary)) =
        runtime.handle(WorkflowRequest::InspectSchedule { id })
    else {
        anyhow::bail!("missing persisted schedule");
    };
    if name == "catch" {
        assert_eq!(summary.missed_occurrences, 2);
        assert_eq!(
            summary.next_at,
            Some(text(&fixture["offline"]["nextAt"]).parse()?)
        );
    } else {
        assert_eq!(summary.missed_occurrences, 0);
    }
    drop(runtime);
    let mut reopened = start(&home, &clock)?;
    reopened.tick()?;
    reopened.tick()?;
    assert_eq!(reopened.store.list(None)?.0, before);
    println!(
        "CASE3_RAW_RUNS {} {}",
        name,
        serde_json::to_string(&before)?
    );
    Ok(json!({
        "dueAt": row_dates(&before),
        "missed": summary.missed_occurrences,
        "nextAt": summary.next_at,
        "sameIdsAfterRestart": true,
        "noneBeforeBoundary": true,
    }))
}

fn span(pair: &Value) -> Result<DateTimeSpan> {
    Ok(DateTimeSpan::new(
        text(&pair[0]).parse()?,
        text(&pair[1]).parse()?,
        NY,
    )?)
}

fn snapshot(vault: &Vault) -> Result<ScheduleSnapshot> {
    let work = WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(9, 0, 11, 0)?])?;
    let mut snapshot = ScheduleSnapshot::new(work);
    // Case 3 has only non-recurring timed events and no existing TimeBlocks or planned_time.
    for row in vault.calendar() {
        assert_eq!(row.kind, CalendarKind::Event);
        let Occurrence::Span(when) = row.occurrence else {
            anyhow::bail!("fixture event has no span");
        };
        snapshot = snapshot.with_calendar_event(ScheduledCalendarEvent::from(&CalendarEvent {
            id: row.id,
            when,
            recurrence: None,
            availability: if row.busy {
                Availability::Busy
            } else {
                Availability::Free
            },
            tags: vec![],
        }));
    }
    Ok(snapshot)
}

fn planning_probe(root: &Path, fixture: &Value) -> Result<Value> {
    let read = |home| Vault::load(&root.join(home).join(".mcbtodo/vault"), NY);
    let base = read("spring")?;
    let target = text(&fixture["targetId"]).parse::<Id>()?;
    let busy = text(&fixture["busyEventId"]).parse::<Id>()?;
    let conflict = text(&fixture["conflictEventId"]).parse::<Id>()?;
    let block = text(&fixture["candidateBlockId"]).parse::<Id>()?;
    let minutes = base
        .work_item(target)
        .unwrap()
        .data
        .estimated_minutes
        .unwrap()
        .get();
    assert_eq!(u64::from(minutes), fixture["minutes"].as_u64().unwrap());
    let base_snapshot = snapshot(&base)?;
    let query = AvailabilityQuery::new(span(&fixture["working"])?)?;
    let availability = base_snapshot.availability(&query)?;
    let slot = span(&fixture["slot"])?;
    assert_eq!(availability.working_windows, [span(&fixture["working"])?]);
    assert_eq!(availability.available_slots, [slot]);
    assert_eq!(availability.total_available_minutes(), i64::from(minutes));
    assert_eq!(availability.busy_intervals.len(), 1);
    assert_eq!(availability.busy_intervals[0].span, span(&fixture["busy"])?);
    assert!(matches!(&availability.busy_intervals[0].sources[..],
        [OccupancySource::CalendarEvent { event_id, .. }] if *event_id == busy));
    let slots = base_snapshot.find_slots(&SlotRequest::try_from_minutes(query, minutes)?)?;
    assert_eq!(slots, [slot]);
    let candidate =
        CandidateBlock::busy(block, Some(target), slots[0], SchedulingSource::Scheduler);
    let revision = base.revision(target).unwrap().digest();
    let expected = [RevisionExpectation {
        document_id: target,
        expected_revision: revision.clone(),
    }];
    let options = ConflictCheckOptions {
        require_within_work_schedule: true,
        ..Default::default()
    };
    let verify = |vault: &Vault| -> Result<_> {
        let current = BTreeMap::from([(target, vault.revision(target).unwrap().digest())]);
        Ok(snapshot(vault)?.verify_commit_under_lock(
            &expected,
            &current,
            &[candidate],
            &options,
        )?)
    };
    let clear = verify(&base)?;
    let stale = verify(&read("stale")?)?;
    let occupied = verify(&read("occupied")?)?;
    assert!(clear.is_approved());
    assert!(!stale.is_approved() && stale.conflicts.is_clear());
    assert_eq!(stale.stale_revisions.len(), 1);
    assert_eq!(stale.stale_revisions[0].document_id, target);
    assert!(!occupied.is_approved() && occupied.stale_revisions.is_empty());
    assert_eq!(occupied.conflicts.occupancy_conflicts.len(), 1);
    assert!(matches!(occupied.conflicts.occupancy_conflicts[0].existing,
        OccupancySource::CalendarEvent { event_id, .. } if event_id == conflict));
    Ok(json!({
        "availability": availability, "candidate": candidate, "revision": revision,
        "verification": { "clear": clear, "stale": stale, "occupied": occupied },
    }))
}

#[test]
fn case3_fixture_probe() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("CASE3_ROOT").context("CASE3_ROOT")?);
    let fixture: Value = serde_json::from_slice(&fs::read(root.join("case.json"))?)?;
    println!(
        "CASE3_OBSERVATIONS {}",
        json!({
            "clock": {
                "spring": clock_probe(&root, &fixture, "spring")?,
                "fall": clock_probe(&root, &fixture, "fall")?,
                "catch": clock_probe(&root, &fixture, "catch")?,
            },
            "planning": planning_probe(&root, &fixture)?,
        })
    );
    Ok(())
}
