use super::*;
use mcbtodo_domain::DailyBatchKind;

#[test]
fn next_ids_uses_two_frames_for_2051_rows_and_honors_an_explicit_limit() {
    let ids: Vec<_> = (1..=2051).map(Id::from_u128).collect();
    let response = |ids: &[Id], next| page(2051, next, DailyResult::NextIds { ids: ids.to_vec() });
    let (out, requests) = query(
        &["next", "--ids"],
        [
            response(&ids[..1500], Some(1500)),
            response(&ids[1500..], None),
        ],
    );
    assert_eq!(
        text(out)
            .lines()
            .map(|s| s.parse::<Id>().unwrap())
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[1],
        Request::Daily {
            query: DailyQuery::NextIds,
            limit: 1500,
            offset: 1500,
            version: Some(Id::from_u128(7)),
        }
    );
    let (out, requests) = query(
        &["next", "--ids", "--limit", "10"],
        [response(&ids[..10], Some(10))],
    );
    assert_eq!(text(out).lines().count(), 10);
    assert!(matches!(requests[0], Request::Daily { limit: 10, .. }));
}

fn item(id: u128) -> WorkSummary {
    WorkSummary {
        title: format!("Unit {id}"),
        ..row(id)
    }
}

fn entry(data: DailyResult) -> DailyPage {
    DailyPage {
        version: Id::from_u128(7),
        timezone: "UTC".into(),
        total: data.rows() as u32,
        next_offset: None,
        data,
    }
}

fn summary(id: u128) -> DailyPage {
    entry(DailyResult::Summary { item: item(id) })
}

fn batch(pages: Vec<DailyPage>) -> Response {
    page(pages.len() as u32, None, DailyResult::Batch { pages })
}

#[test]
fn show_preserves_titles_uuids_order_and_repeats_in_one_roundtrip() {
    let input = format!("Unit 2\r\n\n  \n{}\nUnit 2", item(1).id);
    let show = |n| {
        entry(DailyResult::Show {
            item: item(n),
            revision: "rev".into(),
            blocks: vec![],
            prerequisites: vec![item(n + 1)],
            dependents: vec![],
        })
    };
    let (out, requests) = query_input(
        &["show", "--stdin", "--json", "--limit", "1"],
        input.as_bytes(),
        [batch(vec![show(2), show(1), show(2)])],
    );
    assert_eq!(
        requests,
        [Request::Daily {
            query: DailyQuery::Batch {
                kind: DailyBatchKind::Show,
                targets: vec!["Unit 2".into(), item(1).id.to_string(), "Unit 2".into()],
                offset: 0,
                limit: 1,
            },
            offset: 0,
            limit: 3,
            version: None,
        }]
    );
    let result = text(out);
    assert_eq!(result.lines().count(), 3);
    for (line, n) in result.lines().zip([2, 1, 2]) {
        let doc: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(doc["data"]["action"], "show");
        assert_eq!(doc["data"]["item"]["title"], item(n).title);
        assert_eq!(doc["data"]["revision"], "rev");
        assert_eq!(doc["data"]["prerequisites"][0]["title"], item(n + 1).title);
        assert_eq!(doc["schema"], "mcb.daily/v1");
        assert_eq!(doc["offset"], 0);
    }
    let (out, _) = query_input(
        &["show", "--stdin", "--ids"],
        input.as_bytes(),
        [batch(vec![summary(2), summary(1), summary(2)])],
    );
    assert_eq!(
        text(out),
        format!("{}\n{}\n{}\n", item(2).id, item(1).id, item(2).id)
    );
}

#[test]
fn why_ids_resolves_title_once_and_pins_the_uuid_across_broad_pages() {
    let id = Id::from_u128(3000);
    let ids: Vec<_> = (1..=2048).map(Id::from_u128).collect();
    let response = |ids: &[Id], next| {
        page(
            2048,
            next,
            DailyResult::WhyIds {
                target: id,
                ids: ids.to_vec(),
            },
        )
    };
    let (out, requests) = query(
        &["why", "Join", "--ids"],
        [
            response(&ids[..1500], Some(1500)),
            response(&ids[1500..], None),
        ],
    );
    assert_eq!(
        text(out)
            .lines()
            .map(|s| s.parse::<Id>().unwrap())
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(
        requests,
        [
            Request::Daily {
                query: DailyQuery::WhyIds {
                    target: "Join".into()
                },
                limit: 1500,
                offset: 0,
                version: None
            },
            Request::Daily {
                query: DailyQuery::WhyIds {
                    target: id.to_string()
                },
                limit: 1500,
                offset: 1500,
                version: Some(Id::from_u128(7))
            },
        ]
    );
    let (out, requests) = query(
        &["why", "Join", "--ids", "--limit", "2"],
        [response(&ids[..2], Some(2))],
    );
    assert_eq!(text(out).lines().count(), 2);
    assert!(matches!(requests[0], Request::Daily { limit: 2, .. }));
    let (out, _) = query(
        &["why", &item(3).id.to_string(), "--ids", "--limit", "2"],
        [response(&ids[..2], Some(2))],
    );
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
}

#[test]
fn why_all_ids_follows_each_inner_cursor_before_the_next_target() {
    let why = |n, blocker| DailyResult::Why {
        item: item(n),
        blockers: vec![item(blocker)],
    };
    let mut first = entry(why(9, 1));
    first.total = 2;
    first.next_offset = Some(1);
    let (out, requests) = query_input(
        &["why", "--stdin", "--ids"],
        b"Unit 9\nUnit 8\n",
        [
            batch(vec![first, entry(why(8, 1))]),
            page(
                2,
                None,
                DailyResult::WhyIds {
                    target: item(9).id,
                    ids: vec![item(2).id],
                },
            ),
        ],
    );
    assert_eq!(
        text(out),
        format!("{}\n{}\n{}\n", item(1).id, item(2).id, item(1).id)
    );
    assert_eq!(
        requests[1],
        Request::Daily {
            query: DailyQuery::WhyIds {
                target: item(9).id.to_string()
            },
            limit: 1500,
            offset: 1,
            version: Some(Id::from_u128(7)),
        }
    );
}

#[test]
fn explicit_offsets_apply_to_each_target_without_skipping_input() {
    let version = Id::from_u128(7);
    let part = |n| DailyPage {
        total: 4,
        next_offset: Some(3),
        ..entry(DailyResult::Why {
            item: item(n),
            blockers: vec![item(n + 10)],
        })
    };
    let (out, requests) = query_input(
        &[
            "why",
            "--stdin",
            "--ids",
            "--offset",
            "2",
            "--limit",
            "1",
            "--version",
            &version.to_string(),
        ],
        b"Unit 1\nUnit 2",
        [batch(vec![part(1), part(2)])],
    );
    assert_eq!(text(out), format!("{}\n{}\n", item(11).id, item(12).id));
    assert_eq!(
        requests,
        [Request::Daily {
            query: DailyQuery::Batch {
                kind: DailyBatchKind::Why,
                targets: vec!["Unit 1".into(), "Unit 2".into()],
                offset: 2,
                limit: 1
            },
            offset: 0,
            limit: 2,
            version: Some(version),
        }]
    );
}

#[test]
fn the_outer_cursor_and_next_chunk_share_one_version() {
    let input = "Unit 1\n".repeat(101);
    let (out, requests) = query_input(
        &["show", "--stdin", "--summary", "--plain"],
        input.as_bytes(),
        [
            page(
                100,
                Some(33),
                DailyResult::Batch {
                    pages: vec![summary(1); 33],
                },
            ),
            page(
                100,
                None,
                DailyResult::Batch {
                    pages: vec![summary(1); 67],
                },
            ),
            batch(vec![summary(1)]),
        ],
    );
    assert_eq!(text(out).matches("Unit 1").count(), 101);
    for (request, (size, offset, version)) in requests.iter().zip([
        (100, 0, None),
        (100, 33, Some(Id::from_u128(7))),
        (1, 0, Some(Id::from_u128(7))),
    ]) {
        assert_eq!(
            request,
            &Request::Daily {
                query: DailyQuery::Batch {
                    kind: DailyBatchKind::Summary,
                    targets: vec!["Unit 1".into(); size],
                    offset: 0,
                    limit: 50
                },
                limit: size as u16,
                offset,
                version,
            }
        );
    }
}

#[test]
fn stale_or_inconsistent_results_never_publish_a_prefix() {
    let (out, _) = query(
        &["next", "--ids"],
        [
            page(
                2,
                Some(1),
                DailyResult::NextIds {
                    ids: vec![item(2).id],
                },
            ),
            page(
                2,
                None,
                DailyResult::NextIds {
                    ids: vec![item(1).id],
                },
            ),
        ],
    );
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
    let input = "Unit 1\n".repeat(101);
    let mut foreign = summary(1);
    foreign.version = Id::new_v4();
    for (second, code) in [
        (
            Response::Error {
                code: ErrorCode::StaleRevision,
                message: "changed".into(),
            },
            4,
        ),
        (
            Response::Error {
                code: ErrorCode::NotFound,
                message: "missing".into(),
            },
            3,
        ),
        (batch(vec![foreign]), 6),
        (batch(vec![summary(2)]), 6),
    ] {
        let (out, _) = query_input(
            &["show", "--stdin", "--summary", "--json"],
            input.as_bytes(),
            [batch(vec![summary(1); 100]), second],
        );
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("input target 101"));
    }
}

#[test]
fn empty_or_invalid_input_needs_no_connection() {
    let (out, requests) = query_input(&["show", "--stdin"], b"\n \r\n", []);
    assert!(text(out).is_empty() && requests.is_empty());
    for input in [vec![0xff], vec![b'"'; 33_000]] {
        let (out, requests) = query_input(&["show", "--stdin"], &input, []);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty() && requests.is_empty());
    }
}
