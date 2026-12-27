#![cfg(target_os = "linux")]

use std::{os::unix::net::UnixListener, thread};

use anyhow::Result;
use chrono::NaiveDate;
use chrono_tz::UTC;
use mcbtodo_client::daemon_client::{ViewCache, views};
use mcbtodo_domain::{Id, WorkUnitGraphNode, time::DateSpan};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, Response, ViewRow, wire};

fn node(index: usize, blocked: bool) -> ViewRow {
    ViewRow::Graph {
        index,
        item: WorkUnitGraphNode {
            status: Default::default(),
            id: Id::from_u128(index as u128 + 1),
            title: "x".repeat(36_000),
            blocked,
            prerequisites: vec![],
            dependents: vec![],
        },
    }
}

#[test]
fn a_disconnected_patch_keeps_the_last_complete_version_for_retry() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let listener = UnixListener::bind(paths.socket_path())?;
    let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    let window = DateSpan::new(day, day)?;
    let first = Id::from_u128(10);
    let next = Id::from_u128(11);
    let peer = thread::spawn(move || -> Result<()> {
        let receive = |base| -> Result<_> {
            let (mut stream, _) = listener.accept()?;
            assert_eq!(
                wire::read::<Request>(&mut stream)?,
                Request::Views {
                    timezone: UTC.name().into(),
                    start: day,
                    through: day,
                    base,
                }
            );
            Ok(stream)
        };
        wire::write_views(
            &mut receive(None)?,
            None,
            first,
            vec![node(0, false), node(1, false), ViewRow::CalendarClear],
        )?;
        let remove = ViewRow::GraphRemove {
            index: 0,
            id: Id::from_u128(1),
        };
        wire::write(
            &mut receive(Some(first))?,
            &Response::Views {
                base: Some(first),
                version: next,
                rows: vec![remove.clone()],
                more: true,
            },
        )?;
        let ViewRow::Graph {
            item: first_node, ..
        } = node(0, true)
        else {
            unreachable!()
        };
        let ViewRow::Graph {
            item: second_node, ..
        } = node(1, false)
        else {
            unreachable!()
        };
        wire::write_views(
            &mut receive(Some(first))?,
            Some(first),
            next,
            vec![
                remove,
                ViewRow::GraphInsert {
                    index: 1,
                    item: first_node,
                },
                ViewRow::Graph {
                    index: 0,
                    item: second_node,
                },
            ],
        )?;
        wire::write_views(&mut receive(Some(next))?, Some(next), next, vec![])?;
        Ok(())
    });
    let mut cache = ViewCache::default();
    views(&paths, window, UTC, &mut cache)?;
    assert_eq!(cache.graph().len(), 2);
    assert!(views(&paths, window, UTC, &mut cache).is_err());
    assert_eq!(cache.version(), Some(first));
    assert_eq!(cache.graph()[0].id, Id::from_u128(1));
    assert!(!cache.graph()[1].blocked);
    views(&paths, window, UTC, &mut cache)?;
    views(&paths, window, UTC, &mut cache)?;
    assert_eq!(cache.version(), Some(next));
    assert_eq!(cache.graph()[0].id, Id::from_u128(2));
    assert_eq!(cache.graph()[1].id, Id::from_u128(1));
    assert!(!cache.graph()[0].blocked && cache.graph()[1].blocked);
    peer.join().unwrap()
}

#[test]
fn malformed_plan_row_is_an_invalid_read_or_an_unconfirmed_write() -> Result<()> {
    use mcbtodo_client::{
        ClientError, PlanIssueReason,
        daemon_client::{self, TransportFailure},
    };
    use mcbtodo_domain::planning::{DayPlan, PlanRequest, PlanResponse, PlanStatus};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let listener = UnixListener::bind(paths.socket_path())?;
    let id = Id::new_v4();
    let show = PlanRequest::Show { id };
    let apply = PlanRequest::Apply {
        id,
        proof: "seen".into(),
    };
    let expected = [
        (show.clone(), PlanStatus::Draft),
        (apply.clone(), PlanStatus::Applied),
    ];
    let peer = thread::spawn(move || -> Result<()> {
        for (action, status) in expected {
            let (mut stream, _) = listener.accept()?;
            assert_eq!(
                wire::read::<Request>(&mut stream)?,
                Request::Planning { action }
            );
            let day = DayPlan {
                id,
                source: "private plan".into(),
                status,
                proof: "seen".into(),
                basis: None,
                rows: vec![],
                conflicts: vec![],
                issues: vec![PlanIssueReason::Invalid.at(1)],
            };
            wire::write(
                &mut stream,
                &Response::Planning(PlanResponse::Plan(Box::new(day))),
            )?;
        }
        Ok(())
    });
    for (request, write) in [(show, false), (apply, true)] {
        let error = daemon_client::plan(&paths, request).unwrap_err();
        assert_eq!(
            error.downcast_ref::<ClientError>(),
            Some(&ClientError::InvalidResponse)
        );
        assert_eq!(
            matches!(
                daemon_client::transport_failure(&error),
                Some(TransportFailure::OutcomeUnknown(_))
            ),
            write
        );
        assert!(!format!("{error:#}").contains("private plan"));
    }
    peer.join().unwrap()
}
