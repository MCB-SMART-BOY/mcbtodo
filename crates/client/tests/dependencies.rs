#![cfg(target_os = "linux")]

use std::{os::unix::net::UnixListener, thread};

use anyhow::Result;
use mcbtodo_client::daemon_client::dependency_details;
use mcbtodo_domain::{DailyPage, DailyQuery, DailyResult, Id, WorkSummary, WorkUnitStatus};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, wire};

#[test]
fn inspection_pins_the_observation_and_rejects_partially_updated_edges() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let listener = UnixListener::bind(paths.socket_path())?;
    let id = Id::from_u128(1);
    let version = Id::from_u128(10);
    let peer = thread::spawn(move || -> Result<()> {
        let summary = |index, status| WorkSummary {
            id: Id::from_u128(index),
            title: "one".into(),
            project: "P".into(),
            task: "T".into(),
            deadline: None,
            status,
            blocked: index == 1,
        };
        for changed in [false, true] {
            for offset in [0, 1] {
                let (mut stream, _) = listener.accept()?;
                assert_eq!(
                    wire::read::<Request>(&mut stream)?,
                    Request::Daily {
                        query: DailyQuery::Show {
                            target: id.to_string()
                        },
                        limit: 100,
                        offset,
                        version: (offset == 1).then_some(version),
                    }
                );
                let row = if offset == 0 {
                    summary(2, WorkUnitStatus::Completed)
                } else {
                    summary(3, WorkUnitStatus::Cancelled)
                };
                wire::write_daily(
                    &mut stream,
                    Box::new(DailyPage {
                        version: if changed && offset == 1 {
                            Id::from_u128(11)
                        } else {
                            version
                        },
                        timezone: "UTC".into(),
                        next_offset: (offset == 0).then_some(1),
                        total: 2,
                        data: DailyResult::Show {
                            item: summary(1, WorkUnitStatus::Todo),
                            revision: "one".into(),
                            blocks: vec![],
                            prerequisites: vec![row],
                            dependents: vec![],
                        },
                    }),
                )?;
            }
        }
        Ok(())
    });
    let details = dependency_details(&paths, id)?;
    assert_eq!(details.blockers(), 1);
    assert_eq!(details.prerequisites[0].status, WorkUnitStatus::Cancelled);
    assert_eq!(details.prerequisites[1].status, WorkUnitStatus::Completed);
    assert!(
        dependency_details(&paths, id)
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    peer.join().unwrap()?;
    Ok(())
}
