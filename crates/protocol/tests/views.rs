use chrono::NaiveDate;
use mcbtodo_domain::{
    CalendarItem, CalendarKind, Occurrence, OutlineItem, WorkUnitGraphNode,
    time::{DateSpan, Deadline},
};
use mcbtodo_protocol::{ProtocolError, Request, Response, ViewCache, ViewRow, view_patch, wire};
use uuid::Uuid;

const FIRST: Uuid = Uuid::from_u128(10);
const NEXT: Uuid = Uuid::from_u128(11);
const ID: Uuid = Uuid::from_u128(1);

fn window() -> DateSpan {
    let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    DateSpan::new(day, day).unwrap()
}

fn graph(index: usize, id: Uuid) -> ViewRow {
    ViewRow::Graph {
        index,
        item: WorkUnitGraphNode {
            status: Default::default(),
            id,
            title: "A".into(),
            prerequisites: vec![],
            dependents: vec![],
            blocked: false,
        },
    }
}

fn outline(index: usize, revision: &str) -> ViewRow {
    ViewRow::Outline {
        index,
        item: OutlineItem {
            work_item: None,
            id: ID,
            title: "A".into(),
            source_path: "a.md".into(),
            depth: 2,
            project_id: Some(Uuid::from_u128(2)),
            task_id: Some(Uuid::from_u128(3)),
            blocked: false,
            revision: revision.into(),
        },
    }
}

fn calendar(title: String) -> ViewRow {
    ViewRow::Calendar(CalendarItem {
        occurrence_key: None,
        id: ID,
        title,
        busy: false,
        kind: CalendarKind::Deadline,
        occurrence: Occurrence::Deadline(Deadline::Date {
            value: window().start(),
        }),
    })
}

fn reply(base: Option<Uuid>, version: Uuid, rows: Vec<ViewRow>) -> Response {
    Response::Views {
        base,
        version,
        rows,
        more: false,
    }
}

fn populated() -> ViewCache {
    let mut cache = ViewCache::default();
    let request = cache.request("UTC", window());
    assert!(matches!(request, Request::Views { base: None, .. }));
    let rows = vec![
        graph(0, ID),
        outline(0, "first"),
        ViewRow::CalendarClear,
        calendar("A".into()),
    ];
    let mut bytes = vec![];
    wire::write_views(&mut bytes, None, FIRST, rows.clone()).unwrap();
    let response = wire::read_views(&mut bytes.as_slice()).unwrap();
    assert_eq!(response, reply(None, FIRST, rows));
    cache.apply(&request, response).unwrap();
    cache
}

#[test]
fn a_noop_and_a_revision_only_patch_preserve_existing_rows() {
    let mut cache = populated();
    let old = cache.clone();
    let request = cache.request("UTC", window());
    assert!(matches!(
        request,
        Request::Views {
            base: Some(FIRST),
            ..
        }
    ));
    cache
        .apply(&request, reply(Some(FIRST), FIRST, vec![]))
        .unwrap();
    assert_eq!(cache, old);
    cache
        .apply(
            &request,
            reply(Some(FIRST), NEXT, vec![outline(0, "second")]),
        )
        .unwrap();
    assert_eq!(cache.version(), Some(NEXT));
    assert_eq!(cache.graph_version(), Some(FIRST));
    assert_eq!(cache.graph(), old.graph());
    assert_eq!(cache.calendar(), old.calendar());
    assert_eq!(cache.outline()[0].revision, "second");

    let newer = cache.clone();
    assert!(
        cache
            .apply(&request, reply(None, FIRST, vec![ViewRow::CalendarClear]))
            .is_err()
    );
    assert_eq!(cache, newer);
    let request = cache.request("UTC", window());
    cache
        .apply(
            &request,
            reply(
                Some(NEXT),
                Uuid::from_u128(12),
                vec![ViewRow::CalendarClear],
            ),
        )
        .unwrap();
    assert!(cache.calendar().is_empty());
    assert_eq!(cache.outline(), newer.outline());
}

#[test]
fn changed_window_or_timezone_requests_a_reset_and_the_server_can_always_reset() {
    let mut cache = populated();
    let changed = DateSpan::new(window().start(), window().through().succ_opt().unwrap()).unwrap();
    for request in [
        cache.request("Asia/Shanghai", window()),
        cache.request("UTC", changed),
    ] {
        assert!(matches!(request, Request::Views { base: None, .. }));
        assert!(
            cache
                .apply(&request, reply(Some(FIRST), NEXT, vec![]))
                .is_err()
        );
        assert_eq!(cache.version(), Some(FIRST));
    }
    let reset = reply(None, NEXT, vec![ViewRow::CalendarClear]);
    cache.apply(&cache.request("UTC", window()), reset).unwrap();
    assert_eq!(cache.version(), Some(NEXT));
    assert!(cache.calendar().is_empty() && cache.graph().is_empty() && cache.outline().is_empty());
}

#[test]
fn rejects_invalid_indices_identity_and_replacements_before_applying_any_rows() {
    use ViewRow::CalendarClear as Clear;
    let mut cache = populated();
    let original = cache.clone();
    let request = cache.request("UTC", window());
    let patch = |rows| reply(Some(FIRST), NEXT, rows);
    let reset = |rows| reply(None, NEXT, rows);
    for invalid in [
        patch(vec![Clear, outline(0, "second"), graph(usize::MAX, ID)]),
        patch(vec![Clear, graph(0, Uuid::nil())]),
        patch(vec![outline(0, "second"), outline(0, "third")]),
        patch(vec![graph(0, ID), graph(0, ID)]),
        patch(vec![outline(1, "second")]),
        patch(vec![Clear, Clear]),
        patch(vec![calendar("A".into())]),
        reset(vec![Clear, graph(1, ID)]),
        reset(vec![Clear, outline(0, "second"), outline(1, "third")]),
        reset(vec![graph(0, ID)]),
        reply(Some(NEXT), FIRST, vec![]),
        reply(Some(FIRST), FIRST, vec![Clear]),
        Response::Views {
            base: Some(FIRST),
            version: NEXT,
            rows: vec![Clear],
            more: true,
        },
    ] {
        assert!(matches!(
            cache.apply(&request, invalid),
            Err(ProtocolError::InvalidViews(_))
        ));
        assert_eq!(cache, original);
    }
}

#[test]
fn blocked_flags_round_trip_without_copying_adjacency_or_publishing_partial_edits() {
    let mut cache = ViewCache::default();
    let mut wide = graph(0, ID);
    let ViewRow::Graph { item, .. } = &mut wide else {
        unreachable!()
    };
    item.prerequisites = (100..1100).map(Uuid::from_u128).collect();
    item.dependents = (1100..1600).map(Uuid::from_u128).collect();
    let other = Uuid::from_u128(2);
    let reset = vec![
        wide,
        graph(1, other),
        outline(0, "first"),
        ViewRow::CalendarClear,
    ];
    cache
        .apply(&cache.request("UTC", window()), reply(None, FIRST, reset))
        .unwrap();
    let request = cache.request("UTC", window());
    let old = cache.clone();
    let before = (
        cache.graph()[0].prerequisites.as_ptr(),
        cache.graph()[0].dependents.as_ptr(),
    );
    let change = |index, id| ViewRow::GraphState {
        status: Default::default(),
        index,
        id,
        blocked: true,
    };
    let patch = |rows| reply(Some(FIRST), NEXT, rows);
    for invalid in [
        patch(vec![change(0, ID), change(1, ID)]),
        patch(vec![change(0, ID), change(usize::MAX, other)]),
        patch(vec![change(0, ID), change(0, ID)]),
        patch(vec![change(1, other), change(0, ID)]),
        patch(vec![change(0, ID), graph(1, other)]),
        patch(vec![
            change(0, ID),
            ViewRow::GraphRemove {
                index: 1,
                id: other,
            },
        ]),
        patch(vec![change(0, ID), outline(9, "missing")]),
        reply(None, NEXT, vec![ViewRow::CalendarClear, change(0, ID)]),
    ] {
        assert!(matches!(
            cache.apply(&request, invalid),
            Err(ProtocolError::InvalidViews(_))
        ));
        assert_eq!(cache, old);
    }
    let rows = view_patch(
        (
            vec![],
            vec![],
            vec![],
            vec![
                (0, ID, Default::default(), true),
                (1, other, Default::default(), true),
            ],
        ),
        Default::default(),
        None,
        vec![],
    )
    .unwrap();
    let mut bytes = vec![];
    wire::write_views(&mut bytes, Some(FIRST), NEXT, rows).unwrap();
    assert!(bytes.len() < 512);
    cache
        .apply(&request, wire::read_views(&mut bytes.as_slice()).unwrap())
        .unwrap();
    assert_eq!(cache.graph_version(), Some(NEXT));
    assert_eq!(cache.version(), Some(NEXT));
    assert!(cache.graph().iter().all(|node| node.blocked));
    assert_eq!(cache.graph()[0].prerequisites.as_ptr(), before.0);
    assert_eq!(cache.graph()[0].dependents.as_ptr(), before.1);
}

#[test]
fn mixed_moves_removals_insertions_and_replacements_have_distinct_index_spaces() {
    let mut cache = populated();
    let day = window();
    let mut node = cache.graph()[0].clone();
    let mut add = |n| {
        node.id = Uuid::from_u128(n);
        node.clone()
    };
    let request = cache.request("UTC", day);
    let inserts = (2..=6).map(|n| (n - 1, add(n as u128))).collect();
    let rows = view_patch(
        (inserts, vec![], (1..=5).collect(), vec![]),
        Default::default(),
        None,
        vec![],
    )
    .unwrap();
    cache
        .apply(&request, reply(Some(FIRST), NEXT, rows))
        .unwrap();
    let old = cache.shared_outline();
    let mut new = old[0].clone();
    new.id = Uuid::from_u128(7);
    let mut changed = add(4);
    changed.title = "Updated".into();
    // [1, 2, 3, 4, 5, 6] -> [6, 1, 7, 4, 5]. The old position of 4 is
    // determined after accounting for the two removals before it.
    let rows = view_patch(
        (
            vec![(3, changed), (2, add(7)), (0, add(6)), (1, add(1))],
            vec![
                (5, Uuid::from_u128(6)),
                (1, Uuid::from_u128(2)),
                (2, Uuid::from_u128(3)),
            ],
            vec![2, 0],
            vec![],
        ),
        (vec![(0, new), (1, old[0].clone())], vec![], vec![0]),
        None,
        vec![],
    )
    .unwrap();
    let version = Uuid::from_u128(12);
    let mut bytes = vec![];
    wire::write_views(&mut bytes, Some(NEXT), version, rows).unwrap();
    let request = cache.request("UTC", day);
    cache
        .apply(&request, wire::read_views(&mut bytes.as_slice()).unwrap())
        .unwrap();
    assert_eq!(cache.graph_version(), Some(version));
    assert_eq!(
        cache
            .graph()
            .iter()
            .map(|node| node.id.as_u128())
            .collect::<Vec<_>>(),
        [6, 1, 7, 4, 5]
    );
    assert_eq!(cache.graph()[3].title, "Updated");
    assert_eq!(old.len(), 1);
    assert_eq!(cache.outline()[1], old[0]);
    assert_eq!(cache.outline()[0].id, Uuid::from_u128(7));
    assert_eq!(cache.calendar().len(), 1);
    // Remove a suffix, then insert a previously deleted UUID, without a reset.
    let request = cache.request("UTC", day);
    let rows = view_patch(
        (
            vec![(1, add(2))],
            vec![(3, Uuid::from_u128(4)), (4, Uuid::from_u128(5))],
            vec![1],
            vec![],
        ),
        (vec![], vec![(0, Uuid::from_u128(7))], vec![]),
        None,
        vec![],
    )
    .unwrap();
    cache
        .apply(&request, reply(Some(version), Uuid::from_u128(13), rows))
        .unwrap();
    assert_eq!(
        cache
            .graph()
            .iter()
            .map(|node| node.id.as_u128())
            .collect::<Vec<_>>(),
        [6, 2, 1, 7]
    );
    assert_eq!(cache.outline(), old.as_slice());
}

#[test]
fn a_single_move_in_either_direction_preserves_the_order_of_all_other_rows() {
    let mut initial = ViewCache::default();
    let mut rows = (0..5)
        .map(|i| graph(i, Uuid::from_u128(i as u128 + 1)))
        .collect::<Vec<_>>();
    rows.push(ViewRow::CalendarClear);
    initial
        .apply(&initial.request("UTC", window()), reply(None, FIRST, rows))
        .unwrap();
    let request = initial.request("UTC", window());
    for from in 0..5 {
        for to in 0..5 {
            let mut cache = initial.clone();
            let mut expected = initial.graph().to_vec();
            let mut item = expected.remove(from);
            item.title = "Changed".into();
            expected.insert(to, item.clone());
            let rows = vec![
                ViewRow::GraphRemove {
                    index: from,
                    id: item.id,
                },
                ViewRow::GraphInsert { index: to, item },
            ];
            cache
                .apply(&request, reply(Some(FIRST), NEXT, rows))
                .unwrap();
            assert_eq!(cache.graph(), expected, "{from} -> {to}");
        }
    }
}

#[test]
fn malformed_structure_cannot_publish_any_view_or_change_the_base() {
    let mut cache = populated();
    let old = cache.clone();
    let request = cache.request("UTC", window());
    let insert = |index, n| {
        let mut item = old.graph()[0].clone();
        item.id = Uuid::from_u128(n);
        ViewRow::GraphInsert { index, item }
    };
    let remove = ViewRow::GraphRemove { index: 0, id: ID };
    let patch = |rows| reply(Some(FIRST), NEXT, rows);
    for invalid in [
        patch(vec![ViewRow::GraphRemove { index: 0, id: NEXT }]),
        patch(vec![ViewRow::GraphRemove {
            index: usize::MAX,
            id: ID,
        }]),
        patch(vec![remove.clone(), remove.clone()]),
        patch(vec![insert(0, 1)]),
        patch(vec![insert(0, 2), insert(1, 2)]),
        patch(vec![insert(0, 2), insert(0, 3)]),
        patch(vec![insert(usize::MAX, 2)]),
        patch(vec![insert(0, 2), graph(0, ID)]),
        patch(vec![insert(0, 2), graph(1, NEXT)]),
        patch(vec![remove.clone(), graph(0, ID)]),
        patch(vec![
            remove.clone(),
            ViewRow::CalendarClear,
            ViewRow::OutlineRemove { index: 0, id: NEXT },
        ]),
        reply(None, NEXT, vec![ViewRow::CalendarClear, insert(0, 2)]),
        reply(None, FIRST, vec![ViewRow::CalendarClear]),
        reply(Some(FIRST), FIRST, vec![remove]),
    ] {
        assert!(matches!(
            cache.apply(&request, invalid),
            Err(ProtocolError::InvalidViews(_))
        ));
        assert_eq!(cache, old);
    }
    let unchanged = vec![
        graph(0, ID),
        outline(0, "first"),
        ViewRow::CalendarClear,
        calendar("A".into()),
    ];
    cache
        .apply(&request, reply(None, FIRST, unchanged))
        .unwrap();
    assert_eq!(cache, old);
    for missing in [vec![1], vec![0, 0]] {
        assert!(
            view_patch(
                (vec![(0, old.graph()[0].clone())], vec![], missing, vec![]),
                Default::default(),
                None,
                vec![]
            )
            .is_err()
        );
    }
}

#[test]
fn frames_must_agree_on_both_versions_and_reach_the_last_page() {
    let mut bytes = vec![];
    wire::write(
        &mut bytes,
        &Response::Views {
            base: Some(FIRST),
            version: NEXT,
            rows: vec![ViewRow::CalendarClear],
            more: true,
        },
    )
    .unwrap();
    assert!(matches!(
        wire::read_views(&mut bytes.as_slice()),
        Err(ProtocolError::Io(_))
    ));
    for (base, version) in [(None, NEXT), (Some(FIRST), FIRST)] {
        let mut mixed = bytes.clone();
        wire::write_views(&mut mixed, base, version, vec![calendar("A".into())]).unwrap();
        assert!(matches!(
            wire::read_views(&mut mixed.as_slice()),
            Err(ProtocolError::InvalidViews(_))
        ));
    }
}

#[test]
fn oversized_graph_rows_share_the_view_version_and_require_all_frames() {
    let mut wide = graph(0, ID);
    if let ViewRow::Graph { item, .. } = &mut wide {
        item.dependents = (10..4106).map(Uuid::from_u128).collect();
    }
    for rows in [
        vec![wide.clone()],
        vec![graph(1, NEXT), wide, outline(0, "r")],
    ] {
        let mut bytes = vec![];
        wire::write_views(&mut bytes, None, FIRST, rows.clone()).unwrap();
        assert!(wire::read_views(&mut &bytes[..bytes.len() - 1]).is_err());
        assert_eq!(
            wire::read_views(&mut bytes.as_slice()).unwrap(),
            reply(None, FIRST, rows)
        );
    }
}

#[test]
fn an_oversized_row_after_a_valid_page_discards_partial_results() {
    let large = calendar("a".repeat(36_000));
    let oversized = calendar("x".repeat(wire::MAX_FRAME_BYTES as usize));
    let mut bytes = vec![];
    wire::write_views(
        &mut bytes,
        Some(FIRST),
        NEXT,
        vec![ViewRow::CalendarClear, large.clone(), large, oversized],
    )
    .unwrap();
    assert!(matches!(
        wire::read::<Response>(&mut bytes.as_slice()),
        Ok(Response::Views { more: true, .. })
    ));
    assert!(matches!(
        wire::read_views(&mut bytes.as_slice()),
        Ok(Response::Error { .. })
    ));
}

#[test]
fn calendar_replacements_are_atomic_and_require_the_matching_slot_and_base() {
    let mut cache = populated();
    let prior = cache.clone();
    let request = cache.request("UTC", window());
    let ViewRow::Calendar(mut item) = calendar("Edited".into()) else {
        unreachable!()
    };
    let patch = |index, item| ViewRow::CalendarReplace { index, item };
    let valid = patch(0, item.clone());
    let rows = view_patch(
        Default::default(),
        Default::default(),
        None,
        vec![(0, item.clone())],
    )
    .unwrap();
    assert_eq!(rows, vec![valid.clone()]);
    assert!(
        view_patch(
            Default::default(),
            Default::default(),
            Some(vec![]),
            vec![(0, item.clone())]
        )
        .is_err()
    );
    item.id = NEXT;
    for response in [
        reply(None, NEXT, vec![valid.clone()]),
        reply(Some(FIRST), NEXT, vec![valid.clone(), valid.clone()]),
        reply(
            Some(FIRST),
            NEXT,
            vec![valid.clone(), ViewRow::CalendarClear],
        ),
        reply(Some(FIRST), NEXT, vec![ViewRow::CalendarClear, valid]),
        reply(
            Some(FIRST),
            NEXT,
            vec![outline(0, "changed"), patch(0, item)],
        ),
        reply(
            Some(FIRST),
            NEXT,
            vec![patch(1, prior.calendar()[0].clone())],
        ),
    ] {
        assert!(cache.apply(&request, response).is_err());
        assert_eq!(cache, prior);
    }
    let mut bytes = Vec::new();
    wire::write_views(&mut bytes, Some(FIRST), NEXT, rows).unwrap();
    cache
        .apply(&request, wire::read_views(&mut bytes.as_slice()).unwrap())
        .unwrap();
    assert_eq!(cache.calendar()[0].title, "Edited");
    assert_eq!(cache.graph_version(), prior.graph_version());
    assert!(std::sync::Arc::ptr_eq(
        &cache.shared_outline(),
        &prior.shared_outline()
    ));
}

#[test]
fn view_page_uses_the_actual_envelope_with_or_without_a_base() {
    for base in [None, Some(FIRST)] {
        let mut bytes = vec![];
        wire::write(
            &mut bytes,
            &reply(base, NEXT, vec![calendar(String::new())]),
        )
        .unwrap();
        let available = wire::MAX_FRAME_BYTES as usize + 4 - bytes.len();
        let rows = vec![calendar("a".repeat(available))];
        bytes.clear();
        wire::write_views(&mut bytes, base, NEXT, rows.clone()).unwrap();
        assert_eq!(bytes.len(), wire::MAX_FRAME_BYTES as usize + 4);
        assert_eq!(
            wire::read_views(&mut bytes.as_slice()).unwrap(),
            reply(base, NEXT, rows)
        );
        bytes.clear();
        wire::write_views(
            &mut bytes,
            base,
            NEXT,
            vec![calendar("a".repeat(available + 1))],
        )
        .unwrap();
        assert!(matches!(
            wire::read_views(&mut bytes.as_slice()),
            Ok(Response::Error { .. })
        ));
    }
}
