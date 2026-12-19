//! Capture/patch costs for the same source cursor with and without a live month.
//! Count each observation once even if it publishes to another subscriber.
use super::workloads::support::Partition;
use anyhow::{Result, ensure};
use chrono::NaiveDate;
use chrono_tz::UTC;
use mcbtodo_application::{
    MerosWorkUnitGraph,
    meros_graph::{CommandUpdate, DailyRequest},
};
use mcbtodo_domain::{DailyQuery, DailyResult, Edit, Id, time::DateSpan};
use mcbtodo_vault::{CaptureMode, Vault, VaultSession, WatchChange};
use serde_json::json;
use std::{fs, time::Instant};

pub(super) fn run() -> Result<()> {
    for units in [128, 1024, 8192] {
        for managed in [false, true] {
            for subscribed in [false, true] {
                measure(units, managed, subscribed)?;
            }
        }
    }
    Ok(())
}

fn measure(units: usize, managed: bool, subscribed: bool) -> Result<()> {
    let mut p = Partition::fixture(0, units, MerosWorkUnitGraph::new()?)?;
    let root = p.dir.path();
    let path = root.join("projects/test/units/1.md");
    let day: NaiveDate = "2027-02-05".parse()?;
    let month = DateSpan::new("2027-02-01".parse()?, "2027-02-28".parse()?)?;
    let source = fs::read_to_string(&path)?.replace(
        "deadline: null",
        "deadline: {kind: date, value: 2027-02-05}",
    );
    fs::write(&path, &source)?;
    // Keep a dense month while a day page has just one result. Force
    // the response cost to reveal accidental copies of unrelated rows.
    if subscribed {
        for i in 2..=units {
            let other = root.join(format!("projects/test/units/{i}.md"));
            fs::write(
                &other,
                fs::read_to_string(&other)?.replace(
                    "deadline: null",
                    "deadline: {kind: date, value: 2027-02-20}",
                ),
            )?;
        }
    }
    p.watcher = mcbtodo_vault::VaultWatcher::new(root)?;
    let session = if managed {
        VaultSession::managed()
    } else {
        VaultSession::local_incremental()
    };
    p.graph = MerosWorkUnitGraph::start_live(session.with_watcher(Some(p.watcher.clone())))?;
    let first = p.graph.reminders(root, UTC, CaptureMode::Verify)?;
    let mut active = if subscribed {
        Some((
            month,
            p.graph
                .views(root, UTC, month, None, CaptureMode::Incremental)?
                .version,
        ))
    } else {
        None
    };
    let mut published = first.source_revision;
    let mut title = format!("Unit 0/{}", Id::from_u128(1));
    println!(
        "{}",
        json!({"units":units,"managed":managed,"active":subscribed,"case":"open","capture":first.capture})
    );
    for sample in 0..=3 {
        for case in [
            "warm", "commit", "external", "midnight", "return", "dropped", "rescan",
        ] {
            let date = if case == "midnight" {
                day.succ_opt().unwrap()
            } else {
                day
            };
            if case == "commit" {
                title = format!("Local {sample}");
                let start = Instant::now();
                let receipt = p
                    .graph
                    .submit_edit(
                        root,
                        UTC,
                        active,
                        Edit::Rename {
                            target: Id::from_u128(1).to_string(),
                            revision: None,
                            title: title.clone(),
                        },
                    )?
                    .wait()??;
                let elapsed = start.elapsed().as_nanos();
                ensure!(receipt.feedback.title == title);
                let (capture, view, sent) = match receipt
                    .update
                    .as_ref()
                    .map_err(|e| anyhow::anyhow!("{e}"))?
                {
                    CommandUpdate::Views(view) => {
                        active = Some((month, view.version));
                        published = view.timings.source_revision;
                        ensure!(
                            view.calendar.is_none()
                                && matches!(view.calendar_rows.as_slice(), [(0, row)] if row.title == title)
                        );
                        (
                            &view.timings.vault,
                            Some(&view.timings),
                            view.calendar_rows.len(),
                        )
                    }
                    CommandUpdate::Reminders(r) => {
                        published = r.source_revision;
                        (&r.capture, None, 0)
                    }
                    _ => anyhow::bail!("write lacked a publication"),
                };
                println!(
                    "{}",
                    json!({"units":units,"managed":managed,"active":subscribed,"sample":sample,"case":"write","source":published,"ns":elapsed,"write_ns":receipt.write_ns,"writes":receipt.writes,"capture":capture,"view":view,"sent_calendar_rows":sent})
                );
            } else if matches!(case, "external" | "dropped" | "rescan") {
                let text = fs::read_to_string(&path)?;
                ensure!(text.contains(&title));
                let next = format!("{case} {sample}");
                fs::write(&path, text.replace(&title, &next))?;
                title = next;
            }
            for calendar in [sample % 2 == 0, sample % 2 != 0] {
                let first = calendar == (sample % 2 == 0);
                let start = Instant::now();
                let mode = match (case, first) {
                    ("dropped", true) => {
                        ensure!(p.watcher.drain_changes()?.is_some());
                        CaptureMode::Incremental
                    }
                    ("rescan", true) => CaptureMode::Watch(WatchChange::Rescan),
                    _ => CaptureMode::Incremental,
                };
                let hint_ns = start.elapsed().as_nanos();
                let mut reply = if calendar {
                    let span = DateSpan::new(date, date)?;
                    p.graph
                        .submit_read(root, UTC, mode, Some(published), active, move |mut read| {
                            read.calendar(span, UTC)
                        })?
                        .wait()??
                } else {
                    let request = DailyRequest {
                        query: DailyQuery::Today { date: Some(date) },
                        version: None,
                        offset: 0,
                        limit: 20,
                    };
                    let result = p
                        .graph
                        .submit_daily(root, UTC, mode, request, Some(published), active)?
                        .wait()??;
                    let DailyResult::Today { items, .. } = result.page?.data else {
                        anyhow::bail!("wrong day")
                    };
                    mcbtodo_application::meros_graph::ReadUpdate {
                        page: Ok(items),
                        subscribers: result.subscribers,
                        source_revision: result.source_revision,
                        capture: result.capture,
                        capture_ns: result.capture_ns,
                        query_ns: result.query_ns,
                        calendar_work: result.calendar_work,
                    }
                };
                let ns = start.elapsed().as_nanos();
                let items = reply.page?;
                ensure!(
                    if date == day {
                        items.len() == 1 && items[0].title == title
                    } else {
                        items.is_empty()
                    },
                    "stale {case} {title}"
                );
                let changed = matches!(case, "external" | "dropped" | "rescan") && first;
                ensure!(
                    (published != reply.source_revision) == changed
                        && reply.subscribers.is_some() == changed
                );
                published = reply.source_revision;
                let mut subscriber = None;
                let mut sent = 0;
                if let Some(CommandUpdate::Views(view)) = reply.subscribers.take() {
                    ensure!(subscribed && view.base == active.map(|a| a.1));
                    ensure!(
                        view.calendar.is_none()
                            && matches!(view.calendar_rows.as_slice(), [(0, row)] if row.title == title)
                    );
                    sent = view.calendar_rows.len();
                    active = Some((month, view.version));
                    subscriber = Some(view.timings);
                }
                ensure!(subscriber.is_some() == (subscribed && changed));
                let query = if calendar { "calendar" } else { "today" };
                println!(
                    "{}",
                    json!({"units":units,"managed":managed,"active":subscribed,"sample":sample,"case":case,"first":first,"query":query,"source":published,"ns":ns,"hint_ns":hint_ns,"capture_ns":reply.capture_ns,"capture":reply.capture,"query_ns":reply.query_ns,"calendar_work":reply.calendar_work,"view":subscriber,"sent_calendar_rows":sent})
                );
            }
        }
        let rebuilt = Vault::load(root, UTC)?;
        let full = mcbtodo_application::project_calendar(&rebuilt, month)?;
        ensure!(full.len() == if subscribed { units } else { 1 } && full[0].title == title);
    }
    Ok(())
}
