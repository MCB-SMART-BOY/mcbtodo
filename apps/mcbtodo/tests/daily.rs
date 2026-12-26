use std::{
    path::Path,
    process::{Command, Output},
};

const CORE: &str = env!("CARGO_BIN_EXE_mcbtodo");

fn command(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(CORE);
    cmd.env("HOME", home).env("USERPROFILE", home).args(args);
    cmd
}

fn invoke(home: &Path, args: &[&str]) -> Output {
    command(home, args).output().unwrap()
}

fn text(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stderr.is_empty());
    assert!(!result.stdout.contains(&0x1b));
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn build_info_reports_the_contract_without_opening_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let banner = text(invoke(tmp.path(), &["--version"]));
    assert_eq!(
        banner.trim(),
        format!("mcbtodo {}", env!("CARGO_PKG_VERSION"))
    );
    let info = text(invoke(tmp.path(), &["--build-info"]));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&info).unwrap(),
        serde_json::json!({
            "program": "mcbtodo",
            "version": env!("CARGO_PKG_VERSION"),
            "workspace_contract": mcbtodo_protocol::wire::WORKSPACE_CONTRACT,
            "workspace_ipc": mcbtodo_protocol::wire::PROTOCOL_VERSION
        })
    );
    for args in [
        &["--build-info", "init"][..],
        &["--build-info", "--vault", "other"],
    ] {
        assert!(!invoke(tmp.path(), args).status.success());
    }
    assert!(tmp.path().read_dir().unwrap().next().is_none());
}

#[test]
fn progressive_help_never_opens_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let brief = text(invoke(tmp.path(), &[]));
    assert_eq!(text(invoke(tmp.path(), &["--help"])), brief);
    assert!(brief.contains("Usage: mcbtodo ") && brief.contains("mcbtodo help all"));
    assert!(!brief.contains("workflow"));
    assert!(text(invoke(tmp.path(), &["help", "all"])).contains("workflow"));
    for action in [
        "add",
        "inbox",
        "due",
        "schedule",
        "move",
        "today",
        "next",
        "show",
        "why",
        "done",
        "review",
        "workbench",
        "plan",
        "edit",
        "unschedule",
        "reopen",
        "undo",
        "depend",
        "undepend",
    ] {
        assert!(brief.contains(action));
        let page = text(invoke(tmp.path(), &["help", action]));
        assert!(page.contains("--json") && page.contains("--ids"));
        assert!(!page.contains("--vault"));
    }
    assert!(tmp.path().read_dir().unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn argv_zero_cannot_select_a_different_cli() {
    use std::os::unix::process::CommandExt;
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["--version"][..],
        &["--build-info"],
        &["--help"],
        &["help", "all"],
        &["help", "today"],
        &["--not-a-command"],
    ] {
        let normal = invoke(tmp.path(), args);
        let renamed = command(tmp.path(), args).arg0("mcb").output().unwrap();
        assert_eq!(renamed, normal, "{args:?}");
    }
    assert!(tmp.path().read_dir().unwrap().next().is_none());
}

#[test]
fn invalid_queries_are_rejected_before_connecting() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["--vault", "elsewhere", "next"][..],
        &["show", "Test", "--timezone", "UTC"],
        &["today", "--ids", "--json"],
        &["why", "Test", "--plain", "--json"],
        &["next", "--ids", "--plain"],
        &["--no-input", "show"],
        &["today", "--date", "2027-02-29"],
        &["next", "--limit", "101"],
        &["workbench", "--date", "2026-02-29"],
        &["plan", "draft"],
        &["plan", "apply", "30000000-0000-4000-8000-000000000001"],
        &["tui", "--review", "--workbench"],
        &["next", "--limit", "0"],
        &["why", "Test", "--offset", "2"],
        &["why"],
        &["why", "Test", "--stdin"],
        &["show", "Test", "--stdin"],
        &["show", "--stdin", "--summary", "--limit", "1"],
        &["why", "--stdin", "--summary"],
        &["add"],
        &["add", ""],
        &["add", "Title", "--after", ""],
        &["add", "Title", "--ids", "--json"],
        &["inbox", "file"],
        &["inbox", "--ids", "file"],
        &["inbox", "capture", "file", "target"],
        &["inbox", "--ids", "file", "target", "--json"],
        &["inbox", "file", "Title", "--revision", "short"],
        &["inbox", "Title", "--json", "--plain"],
        &["due", "Title"],
        &["due", "Title", "2026-02-29"],
        &["due", "Title", "2026-12-19", "--clear"],
        &["due", "Title", "--clear", "--revision", "short"],
        &["schedule", "Title", "2026-12-18T11:00"],
        &[
            "schedule",
            "Title",
            "2026-12-18T11:00",
            "12:00",
            "--from",
            "11:00",
        ],
        &[
            "move",
            "Title",
            "2026-12-18T11:00",
            "12:00",
            "--revision",
            "short",
        ],
    ] {
        let output = invoke(tmp.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn done_rejects_invalid_revisions_paging_and_workspace_overrides_locally() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["done"][..],
        &["done", ""],
        &["done", "Title", "--revision", "short"],
        &["done", "Title", "--revision", &"g".repeat(64)],
        &["done", "--stdin", "--revision", &"f".repeat(64)],
        &["done", "Title", "--stdin"],
        &["done", "--stdin", "--limit", "3"],
        &["done", "--stdin", "--json", "--ids"],
        &["done", "Title", "--ids", "--json"],
        &["done", "Title", "--plain", "--ids"],
        &["done", "Title", "--limit", "3"],
        &["done", "Title", "--vault", "elsewhere"],
        &["--timezone", "UTC", "done", "Title"],
    ] {
        let output = invoke(tmp.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(tmp.path().read_dir().unwrap().next().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn daily_commands_never_fall_back_to_a_local_vault() {
    let tmp = tempfile::tempdir().unwrap();
    text(invoke(tmp.path(), &["init"]));
    for args in [
        &["next"][..],
        &["plan", "list"],
        &["workbench"],
        &["today", "--json"],
        &["show", "--", "-title"],
        &["why", "title", "--ids"],
        &["done", "title", "--ids"],
        &["add", "title"],
        &["inbox"],
        &["inbox", "title"],
        &["inbox", "file", "title"],
        &["due", "title", "--clear"],
        &["schedule", "title", "2026-12-18T11:00", "12:00"],
        &["move", "title", "2026-12-18T11:00", "12:00"],
    ] {
        let output = invoke(tmp.path(), args);
        assert_eq!(output.status.code(), Some(6), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("mcbtodo serve"));
    }
}

#[cfg(target_os = "linux")]
mod socket {
    mod batch;
    mod done;
    mod edit;
    mod plan;

    use super::*;
    use mcbtodo_domain::{
        Availability, CalendarEntry, Id, TimeBlock, WorkUnitStatus, time::DateTimeSpan,
    };
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_protocol::{
        DailyPage, DailyQuery, DailyResult, ErrorCode, Request, Response, WorkSummary, wire,
    };
    use std::{
        fs,
        io::Write,
        os::unix::net::UnixListener,
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    fn query(
        args: &[&str],
        responses: impl IntoIterator<Item = Response>,
    ) -> (Output, Vec<Request>) {
        query_input(args, &[], responses)
    }

    fn query_input(
        args: &[&str],
        input: &[u8],
        responses: impl IntoIterator<Item = Response>,
    ) -> (Output, Vec<Request>) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(tmp.path().to_owned());
        fs::create_dir_all(paths.state_dir()).unwrap();
        let listener = UnixListener::bind(paths.socket_path()).unwrap();
        listener.set_nonblocking(true).unwrap();
        let responses: Vec<_> = responses.into_iter().collect();
        let server = thread::spawn(move || {
            let requests = responses
                .into_iter()
                .map(|reply| {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                assert!(Instant::now() < deadline, "missing CLI request");
                                thread::sleep(Duration::from_millis(1));
                            }
                            Err(error) => panic!("accept: {error}"),
                        }
                    };
                    let request = wire::read(&mut stream).unwrap();
                    match reply {
                        Response::Done(receipt) => {
                            wire::write_done(&mut stream, receipt).unwrap();
                        }
                        Response::DoneBatch(receipt) => {
                            wire::write_done_batch(&mut stream, receipt).unwrap();
                        }
                        _ => wire::write(&mut stream, &reply).unwrap(),
                    }
                    request
                })
                .collect();
            (listener, requests)
        });
        let mut child = command(tmp.path(), args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        let (listener, requests) = server.join().unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "unexpected extra request"
        );
        (output, requests)
    }

    fn row(n: u128) -> WorkSummary {
        WorkSummary {
            id: Id::from_u128(n),
            title: "验证\u{1b}[31m\n测试".into(),
            project: "项目".into(),
            task: "任务".into(),
            status: WorkUnitStatus::Todo,
            blocked: false,
            deadline: None,
        }
    }

    fn page(total: u32, next_offset: Option<u32>, data: DailyResult) -> Response {
        Response::Daily(Box::new(DailyPage {
            version: Id::from_u128(7),
            timezone: "UTC".into(),
            next_offset,
            total,
            data,
        }))
    }

    fn next(n: u32) -> Response {
        page(
            2,
            (n == 1).then_some(1),
            DailyResult::Next {
                items: vec![row(n.into())],
            },
        )
    }

    fn ready_id(n: u32) -> Response {
        page(
            2,
            (n == 1).then_some(1),
            DailyResult::NextIds {
                ids: vec![row(n.into()).id],
            },
        )
    }

    #[test]
    fn default_calendar_and_export_share_the_stream_with_the_requested_timezone() {
        let first = "2026-11-20".parse().unwrap();
        let second = "2026-11-21".parse().unwrap();
        let id = row(1).id;
        for (args, through, expected) in [
            (
                &["--date", "2026-11-20", "--json"][..],
                first,
                "\"title\": \"Daily\"",
            ),
            (
                &[
                    "export-ical",
                    "--from",
                    "2026-11-20",
                    "--through",
                    "2026-11-21",
                ],
                second,
                "SUMMARY:Daily",
            ),
        ] {
            let mut command = vec!["--timezone", "Asia/Shanghai", "calendar"];
            command.extend_from_slice(args);
            let (out, requests) = query(
                &command,
                [Response::CalendarChunk {
                    items: vec![CalendarEntry::task_occurrence(id, "Daily", first).into()],
                    more: false,
                }],
            );
            assert!(text(out).contains(expected));
            assert_eq!(
                requests,
                [Request::CalendarStream {
                    start: first,
                    through,
                    timezone: "Asia/Shanghai".into(),
                }]
            );
        }
    }

    #[test]
    fn today_ids_pin_the_daemon_date_and_deduplicate_across_pages() {
        let date = "2026-11-20".parse().unwrap();
        let id = row(1).id;
        let occurrence = || DailyResult::Today {
            date,
            items: vec![CalendarEntry::task_occurrence(id, "Daily", date).into()],
        };
        let (out, requests) = query(
            &["today", "--ids"],
            [page(2, Some(1), occurrence()), page(2, None, occurrence())],
        );
        assert_eq!(text(out), format!("{id}\n"));
        assert!(matches!(
            requests[0],
            Request::Daily {
                query: DailyQuery::Today { date: None },
                ..
            }
        ));
        assert!(
            matches!(requests[1], Request::Daily { query:DailyQuery::Today{date:Some(actual)}, .. } if actual == date)
        );
    }

    #[test]
    fn show_counts_time_blocks_before_links() {
        let when = DateTimeSpan::new(
            "2026-11-20T01:00:00Z".parse().unwrap(),
            "2026-11-20T03:00:00Z".parse().unwrap(),
            chrono_tz::UTC,
        )
        .unwrap();
        let first = DailyResult::Show {
            item: row(2),
            revision: "r".into(),
            blocks: vec![TimeBlock {
                when,
                availability: Availability::Busy,
            }],
            prerequisites: vec![],
            dependents: vec![],
        };
        let (out, _) = query(
            &["show", "title", "--limit", "1"],
            [page(3, Some(1), first)],
        );
        let body = text(out);
        assert!(body.contains("2026-11-20 01:00"));
        assert!(body.contains("--offset 1 --version "));
    }

    #[test]
    fn show_returns_the_target_id_while_why_returns_only_direct_blockers() {
        let item = WorkSummary {
            blocked: true,
            ..row(2)
        };
        let show = DailyResult::Summary { item: item.clone() };
        let (out, requests) = query(&["show", "copy title", "--ids"], [page(1, None, show)]);
        assert!(matches!(
            requests[0],
            Request::Daily {
                query: DailyQuery::Summary { .. },
                ..
            }
        ));
        assert_eq!(text(out), format!("{}\n", item.id));
        let why = DailyResult::WhyIds {
            target: item.id,
            ids: vec![row(1).id],
        };
        let (out, _) = query(&["why", "copy title", "--ids"], [page(1, None, why)]);
        assert_eq!(text(out), format!("{}\n", row(1).id));
        let ready = DailyResult::WhyIds {
            target: row(1).id,
            ids: vec![],
        };
        let (out, _) = query(
            &["why", &row(1).id.to_string(), "--ids"],
            [page(0, None, ready)],
        );
        assert!(text(out).is_empty());
    }

    #[test]
    fn page_metadata_and_machine_outputs_are_unambiguous() {
        let (out, _) = query(&["--no-input", "next", "--json", "--limit", "1"], [next(1)]);
        let doc: serde_json::Value = serde_json::from_str(&text(out)).unwrap();
        assert_eq!(doc["schema"], "mcb.daily/v1");
        assert_eq!(doc["data"]["action"], "next");
        assert_eq!(doc["next_offset"], 1);
        assert_eq!(doc["data"]["items"][0]["title"], row(1).title);
        let (out, requests) = query(&["next", "--ids"], [ready_id(1), ready_id(2)]);
        assert_eq!(text(out), format!("{}\n{}\n", row(1).id, row(2).id));
        assert_eq!(
            requests[1],
            Request::Daily {
                query: DailyQuery::NextIds,
                limit: 1500,
                offset: 1,
                version: Some(Id::from_u128(7))
            }
        );
        let (out, _) = query(&["next", "--plain"], [next(1)]);
        let body = text(out);
        assert!(body.contains("验证 [31m 测试"));
        assert!(body.contains("--offset 1 --version "));
    }

    #[test]
    fn stale_second_page_and_remote_failures_leave_stdout_empty() {
        for (code, exit) in [
            (ErrorCode::Conflict, 3),
            (ErrorCode::NotFound, 3),
            (ErrorCode::StaleRevision, 4),
            (ErrorCode::PermissionDenied, 5),
            (ErrorCode::ServiceUnavailable, 6),
            (ErrorCode::UnsupportedVersion, 6),
            (ErrorCode::Internal, 1),
        ] {
            let failure = Response::Error {
                code,
                message: "query failed".into(),
            };
            let responses = if exit == 4 {
                vec![ready_id(1), failure]
            } else {
                vec![failure]
            };
            let (output, _) = query(&["next", "--ids"], responses);
            assert_eq!(output.status.code(), Some(exit));
            assert!(output.stdout.is_empty());
        }
    }
}
