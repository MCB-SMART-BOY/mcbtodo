use std::{collections::BTreeMap, num::NonZeroU16};

use chrono::{DateTime, FixedOffset, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Availability, CalendarEvent, Id, TimeBlock as EmbeddedTimeBlock,
    recurrence::{
        CalendarRecurrence, DstPolicy, FoldPolicy, Frequency, GapPolicy, RecurrenceError,
    },
    scheduling::{
        AvailabilityQuery, CandidateBlock, ConflictCheckOptions, ExceptionApplication,
        ExclusionSet, LocalDayTime, NonBusyTemporalMarker, OccupancySource, OccurrenceKey,
        OccurrenceSlot, RecurrenceException, RevisionExpectation, ScheduleSnapshot,
        ScheduledCalendarEvent, SchedulingError, SchedulingService, SchedulingSource, SlotRequest,
        StandaloneTimeBlock, TimeBlockIdentity, TimeBlockStatus, Weekday, WorkSchedule, WorkWindow,
    },
    time::{DateSpan, DateTimeSpan, Deadline, Span, TimeError, ZonedMoment},
};

const NY: Tz = chrono_tz::America::New_York;

fn id(suffix: u16) -> Id {
    Id::parse_str(&format!("71000000-0000-4000-8000-{suffix:012x}")).unwrap()
}

fn date(value: &str) -> NaiveDate {
    value.parse().unwrap()
}

fn dt(value: &str) -> DateTime<FixedOffset> {
    value.parse().unwrap()
}

fn span(start: &str, end: &str, zone: Tz) -> DateTimeSpan {
    DateTimeSpan::new(dt(start), dt(end), zone).unwrap()
}

fn ny_span(start: &str, end: &str) -> DateTimeSpan {
    span(start, end, NY)
}

fn ny_standard_schedule() -> WorkSchedule {
    WorkSchedule::uniform(
        NY,
        vec![
            WorkWindow::from_hm(9, 0, 12, 0).unwrap(),
            WorkWindow::from_hm(13, 0, 17, 0).unwrap(),
        ],
    )
    .unwrap()
}

#[test]
fn standalone_time_blocks_preserve_identity_target_source_and_cancel_semantics() {
    let work_item = id(0x0005);
    let block_1 = id(0x0101);
    let block_2 = id(0x0102);

    let b1 = StandaloneTimeBlock::new(
        block_1,
        Some(work_item),
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );
    let mut b2 = StandaloneTimeBlock::new(
        block_2,
        Some(work_item),
        ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Scheduler,
    );

    let day_window = ny_span("2026-11-10T00:00:00-05:00", "2026-11-11T00:00:00-05:00");
    assert_eq!(b1.expand_in_window(day_window).unwrap().len(), 1);
    assert_eq!(b2.expand_in_window(day_window).unwrap().len(), 1);

    // Move 0102 to 13:00-14:00: ID, target, and source remain stable; 0101 is untouched.
    let moved_span = ny_span("2026-11-10T13:00:00-05:00", "2026-11-10T14:00:00-05:00");
    let before_move = ScheduleSnapshot::new(ny_standard_schedule())
        .with_standalone_block(b1.clone())
        .with_standalone_block(b2.clone());
    let move_check = before_move
        .check_candidate_conflicts(
            CandidateBlock::busy(block_2, Some(work_item), moved_span, b2.source()),
            &ConflictCheckOptions {
                exclusions: ExclusionSet::excluding_block(block_2),
                require_within_work_schedule: true,
                display_timezone: Some(NY),
            },
        )
        .unwrap();
    assert!(move_check.is_clear());

    b2.reschedule(moved_span).unwrap();
    assert_eq!(b2.id(), block_2);
    assert_eq!(b2.target(), Some(work_item));
    assert_eq!(b2.source(), SchedulingSource::Scheduler);
    assert_eq!(b2.span(), moved_span);
    assert_eq!(
        b1.span(),
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00")
    );

    // Re-moving 0102 with a stale revision fails under locked verification.
    let after_move = ScheduleSnapshot::new(ny_standard_schedule())
        .with_standalone_block(b1.clone())
        .with_standalone_block(b2.clone());
    let current_revisions = BTreeMap::from([
        (block_1, "rev-0101-v1".to_owned()),
        (block_2, "rev-0102-v2".to_owned()),
    ]);
    let stale = after_move
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: block_2,
                expected_revision: "rev-0102-v1".to_owned(),
            }],
            &current_revisions,
            &[CandidateBlock::busy(
                block_2,
                Some(work_item),
                ny_span("2026-11-10T15:00:00-05:00", "2026-11-10T16:00:00-05:00"),
                b2.source(),
            )],
            &ConflictCheckOptions {
                exclusions: ExclusionSet::excluding_block(block_2),
                require_within_work_schedule: true,
                display_timezone: Some(NY),
            },
        )
        .unwrap();
    assert!(!stale.is_approved());
    assert_eq!(stale.stale_revisions.len(), 1);
    assert_eq!(stale.stale_revisions[0].document_id, block_2);
    assert_eq!(
        stale.stale_revisions[0].current_revision.as_deref(),
        Some("rev-0102-v2")
    );

    // Cancelling 0102 removes it from active expansion and busy sets while keeping 0101.
    assert!(b2.cancel());
    assert!(!b2.cancel());
    assert_eq!(b2.status(), TimeBlockStatus::Cancelled);
    assert!(b2.expand_in_window(day_window).unwrap().is_empty());

    let after_cancel = ScheduleSnapshot::new(ny_standard_schedule())
        .with_standalone_block(b1.clone())
        .with_standalone_block(b2.clone());
    let query = AvailabilityQuery::new(ny_span(
        "2026-11-10T09:00:00-05:00",
        "2026-11-10T17:00:00-05:00",
    ))
    .unwrap();
    let report = after_cancel.availability(&query).unwrap();
    assert_eq!(report.busy_intervals.len(), 1);
    assert_eq!(report.busy_intervals[0].span, b1.span());
    assert_eq!(
        report.busy_intervals[0].sources,
        vec![OccupancySource::StandaloneTimeBlock {
            identity: TimeBlockIdentity::Single { block_id: block_1 },
            target: Some(work_item),
            source: SchedulingSource::Manual,
        }]
    );
    assert_eq!(
        report.available_slots,
        vec![
            ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            ny_span("2026-11-10T13:00:00-05:00", "2026-11-10T17:00:00-05:00"),
        ]
    );
}

#[test]
fn work_schedule_minus_busy_matches_phase4_preflight_sample_270_minutes() {
    let busy_event_id = id(0x0010);
    let free_event_id = id(0x0011);
    let legacy_unit_id = id(0x0003);
    let native_item_id = id(0x0005);
    let standalone_block_id = id(0x0103);
    let project_id = id(0x0001);

    let busy_event = CalendarEvent {
        id: busy_event_id,
        when: Span::DateTimeSpan(ny_span(
            "2026-11-10T10:00:00-05:00",
            "2026-11-10T11:00:00-05:00",
        )),
        recurrence: None,
        availability: Availability::Busy,
        tags: Vec::new(),
    };
    let free_event = CalendarEvent {
        id: free_event_id,
        when: Span::DateTimeSpan(ny_span(
            "2026-11-10T10:30:00-05:00",
            "2026-11-10T11:30:00-05:00",
        )),
        recurrence: None,
        availability: Availability::Free,
        tags: Vec::new(),
    };

    let snapshot = ScheduleSnapshot::new(ny_standard_schedule())
        .with_calendar_event(ScheduledCalendarEvent::from(&busy_event))
        .with_calendar_event(ScheduledCalendarEvent::from(&free_event))
        .with_embedded_block(
            legacy_unit_id,
            0,
            EmbeddedTimeBlock {
                when: ny_span("2026-11-10T13:00:00-05:00", "2026-11-10T13:30:00-05:00"),
                availability: Availability::Busy,
            },
        )
        .with_embedded_block(
            legacy_unit_id,
            1,
            EmbeddedTimeBlock {
                when: ny_span("2026-11-10T13:30:00-05:00", "2026-11-10T14:00:00-05:00"),
                availability: Availability::Free,
            },
        )
        .with_planned_time(
            native_item_id,
            ny_span("2026-11-10T13:00:00-05:00", "2026-11-10T13:30:00-05:00"),
        )
        .with_standalone_block(StandaloneTimeBlock::new(
            standalone_block_id,
            Some(native_item_id),
            ny_span("2026-11-10T14:00:00-05:00", "2026-11-10T15:00:00-05:00"),
            Availability::Busy,
            SchedulingSource::Manual,
        ))
        .with_non_busy_marker(NonBusyTemporalMarker::ActivePeriod {
            owner_id: project_id,
            span: Span::DateSpan(DateSpan::new(date("2026-10-01"), date("2026-12-31")).unwrap()),
        })
        .with_non_busy_marker(NonBusyTemporalMarker::Deadline {
            owner_id: native_item_id,
            deadline: Deadline::Date {
                value: date("2026-11-10"),
            },
        })
        .with_non_busy_marker(NonBusyTemporalMarker::Deadline {
            owner_id: legacy_unit_id,
            deadline: Deadline::DateTime(
                ZonedMoment::new(dt("2026-11-10T14:00:00-05:00"), NY).unwrap(),
            ),
        })
        .with_non_busy_marker(NonBusyTemporalMarker::ScheduledDate {
            owner_id: native_item_id,
            date: date("2026-11-10"),
        })
        .with_non_busy_marker(NonBusyTemporalMarker::ScheduledStart {
            owner_id: native_item_id,
            start: ZonedMoment::new(dt("2026-11-10T09:30:00-05:00"), NY).unwrap(),
        });

    assert_eq!(snapshot.non_busy_markers().len(), 5);

    let full_query = AvailabilityQuery::new(ny_span(
        "2026-11-10T09:00:00-05:00",
        "2026-11-10T17:00:00-05:00",
    ))
    .unwrap();
    let report = SchedulingService::availability(&snapshot, &full_query).unwrap();

    assert_eq!(
        report.available_slots,
        vec![
            ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            ny_span("2026-11-10T13:30:00-05:00", "2026-11-10T14:00:00-05:00"),
            ny_span("2026-11-10T15:00:00-05:00", "2026-11-10T17:00:00-05:00"),
        ]
    );
    assert_eq!(report.total_available_minutes(), 270);

    // Overlapping legacy embedded busy + native planned_time are merged and deducted once,
    // retaining both contributing sources.
    assert_eq!(report.busy_intervals.len(), 3);
    assert_eq!(
        report.busy_intervals[1].span,
        ny_span("2026-11-10T13:00:00-05:00", "2026-11-10T13:30:00-05:00")
    );
    assert_eq!(
        report.busy_intervals[1].sources,
        vec![
            OccupancySource::LegacyEmbeddedTimeBlock {
                owner_id: legacy_unit_id,
                index: 0,
            },
            OccupancySource::WorkItemPlannedTime {
                work_item_id: native_item_id,
            },
        ]
    );

    // Partial query [10:30, 13:45)
    let partial_query = AvailabilityQuery::new(ny_span(
        "2026-11-10T10:30:00-05:00",
        "2026-11-10T13:45:00-05:00",
    ))
    .unwrap();
    let partial = snapshot.availability(&partial_query).unwrap();
    assert_eq!(
        partial.available_slots,
        vec![
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            ny_span("2026-11-10T13:30:00-05:00", "2026-11-10T13:45:00-05:00"),
        ]
    );
    assert_eq!(partial.total_available_minutes(), 75);

    // Half-open adjacency is allowed; 1-minute overlap conflicts with the Busy Event.
    let opts = ConflictCheckOptions {
        require_within_work_schedule: true,
        display_timezone: Some(NY),
        ..Default::default()
    };
    assert!(
        snapshot
            .check_candidate_conflicts(
                CandidateBlock::busy(
                    id(0x0190),
                    Some(native_item_id),
                    ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
                    SchedulingSource::Scheduler,
                ),
                &opts,
            )
            .unwrap()
            .is_clear()
    );
    assert!(
        snapshot
            .check_candidate_conflicts(
                CandidateBlock::busy(
                    id(0x0191),
                    Some(native_item_id),
                    ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
                    SchedulingSource::Scheduler,
                ),
                &opts,
            )
            .unwrap()
            .is_clear()
    );
    let overlap = snapshot
        .check_candidate_conflicts(
            CandidateBlock::busy(
                id(0x0192),
                Some(native_item_id),
                ny_span("2026-11-10T09:59:00-05:00", "2026-11-10T10:01:00-05:00"),
                SchedulingSource::Scheduler,
            ),
            &opts,
        )
        .unwrap();
    assert!(overlap.has_conflicts());
    assert_eq!(overlap.occupancy_conflicts.len(), 1);
    assert_eq!(
        overlap.occupancy_conflicts[0].existing,
        OccupancySource::CalendarEvent {
            event_id: busy_event_id,
            occurrence: None,
        }
    );
    assert_eq!(
        overlap.occupancy_conflicts[0].overlap,
        ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T10:01:00-05:00")
    );

    // Slot filtering by minimum duration.
    let slots_60 = snapshot
        .find_slots(&SlotRequest::try_from_minutes(full_query, 60).unwrap())
        .unwrap();
    assert_eq!(
        slots_60,
        vec![
            ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            ny_span("2026-11-10T15:00:00-05:00", "2026-11-10T17:00:00-05:00"),
        ]
    );
    let narrow_query = AvailabilityQuery::new(ny_span(
        "2026-11-10T09:00:00-05:00",
        "2026-11-10T09:45:00-05:00",
    ))
    .unwrap();
    assert!(
        snapshot
            .find_slots(&SlotRequest::try_from_minutes(narrow_query, 60).unwrap())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn ny_dst_spring_gap_rejects_direct_endpoint_and_applies_skip_vs_next_valid() {
    // Direct gap endpoints are rejected.
    let gap_est = DateTimeSpan::new(
        dt("2026-03-08T02:30:00-05:00"),
        dt("2026-03-08T04:00:00-04:00"),
        NY,
    );
    assert!(matches!(gap_est, Err(TimeError::Offset { .. })));
    let gap_edt = DateTimeSpan::new(
        dt("2026-03-08T02:30:00-04:00"),
        dt("2026-03-08T04:00:00-04:00"),
        NY,
    );
    assert!(matches!(gap_edt, Err(TimeError::Offset { .. })));

    let anchor_span = ny_span("2026-03-07T02:30:00-05:00", "2026-03-07T03:30:00-05:00");
    let schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(0, 0, 5, 0).unwrap()]).unwrap();
    // 2026-03-08 00:00-05:00 (05:00Z) to 05:00-04:00 (09:00Z) is 240 real minutes.
    let spring_query = AvailabilityQuery::new(ny_span(
        "2026-03-08T00:00:00-05:00",
        "2026-03-08T05:00:00-04:00",
    ))
    .unwrap();

    // GapPolicy::Skip -> no occurrence, 0 minutes deducted.
    let skip_rule = CalendarRecurrence::new(
        date("2026-03-07"),
        Some(date("2026-03-09")),
        Frequency::Daily,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let skip_block = StandaloneTimeBlock::new_recurring(
        id(0x0120),
        None,
        anchor_span,
        Availability::Busy,
        SchedulingSource::Manual,
        skip_rule,
        Vec::new(),
    )
    .unwrap();
    assert!(
        skip_block
            .expand_in_window(spring_query.window())
            .unwrap()
            .is_empty()
    );
    let skip_report = ScheduleSnapshot::new(schedule.clone())
        .with_standalone_block(skip_block)
        .availability(&spring_query)
        .unwrap();
    assert_eq!(skip_report.total_available_minutes(), 240);
    assert!(skip_report.busy_intervals.is_empty());

    // GapPolicy::NextValid -> shifted to [03:00-04:00, 04:00-04:00) == [07:00Z, 08:00Z), 60 minutes deducted.
    let next_valid_rule = CalendarRecurrence::new(
        date("2026-03-07"),
        Some(date("2026-03-09")),
        Frequency::Daily,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::NextValid,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let next_valid_block = StandaloneTimeBlock::new_recurring(
        id(0x0121),
        None,
        anchor_span,
        Availability::Busy,
        SchedulingSource::Manual,
        next_valid_rule,
        Vec::new(),
    )
    .unwrap();
    let expanded = next_valid_block
        .expand_in_window(spring_query.window())
        .unwrap();
    assert_eq!(expanded.len(), 1);
    assert_eq!(
        expanded[0].span,
        ny_span("2026-03-08T03:00:00-04:00", "2026-03-08T04:00:00-04:00")
    );
    assert_eq!(
        expanded[0].span.start_utc(),
        "2026-03-08T07:00:00Z"
            .parse::<DateTime<chrono::Utc>>()
            .unwrap()
    );
    assert_eq!(
        expanded[0].span.end_utc(),
        "2026-03-08T08:00:00Z"
            .parse::<DateTime<chrono::Utc>>()
            .unwrap()
    );

    let next_valid_report = ScheduleSnapshot::new(schedule)
        .with_standalone_block(next_valid_block)
        .availability(&spring_query)
        .unwrap();
    assert_eq!(next_valid_report.total_available_minutes(), 180);
    assert_eq!(
        next_valid_report.available_slots,
        vec![
            ny_span("2026-03-08T00:00:00-05:00", "2026-03-08T03:00:00-04:00"),
            ny_span("2026-03-08T04:00:00-04:00", "2026-03-08T05:00:00-04:00"),
        ]
    );

    // WorkSchedule window strictly inside the gap (02:15..02:45) collapses to empty.
    let gap_only_schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(2, 15, 2, 45).unwrap()]).unwrap();
    assert!(
        gap_only_schedule
            .working_intervals(spring_query.window(), NY)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn ny_dst_fall_fold_supports_adjacent_earlier_and_later_occurrences_and_independent_moves() {
    let anchor = ny_span("2026-10-31T01:30:00-04:00", "2026-10-31T02:30:00-04:00");
    let earlier_id = id(0x0130);
    let later_id = id(0x0131);

    let earlier_rule = CalendarRecurrence::new(
        date("2026-10-31"),
        Some(date("2026-11-02")),
        Frequency::Daily,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let later_rule = CalendarRecurrence::new(
        date("2026-10-31"),
        Some(date("2026-11-02")),
        Frequency::Daily,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Later,
        },
    )
    .unwrap();

    let mut earlier_block = StandaloneTimeBlock::new_recurring(
        earlier_id,
        None,
        anchor,
        Availability::Busy,
        SchedulingSource::Manual,
        earlier_rule,
        Vec::new(),
    )
    .unwrap();
    let later_block = StandaloneTimeBlock::new_recurring(
        later_id,
        None,
        anchor,
        Availability::Busy,
        SchedulingSource::Manual,
        later_rule,
        Vec::new(),
    )
    .unwrap();

    let fall_window = ny_span("2026-11-01T00:00:00-04:00", "2026-11-01T05:00:00-05:00");
    let earlier_occ = earlier_block.expand_in_window(fall_window).unwrap();
    let later_occ = later_block.expand_in_window(fall_window).unwrap();

    assert_eq!(earlier_occ.len(), 1);
    assert_eq!(later_occ.len(), 1);

    // Earlier: [05:30Z, 06:30Z), start offset -04:00, end offset -05:00.
    assert_eq!(
        earlier_occ[0].span,
        ny_span("2026-11-01T01:30:00-04:00", "2026-11-01T01:30:00-05:00")
    );
    assert_eq!(
        earlier_occ[0].span.start().offset().local_minus_utc(),
        -4 * 3600
    );
    assert_eq!(
        earlier_occ[0].identity,
        TimeBlockIdentity::Recurring {
            occurrence: OccurrenceKey::new(
                earlier_id,
                date("2026-11-01"),
                Some(FoldPolicy::Earlier)
            ),
        }
    );

    // Later: [06:30Z, 07:30Z), start offset -05:00, end offset -05:00.
    assert_eq!(
        later_occ[0].span,
        ny_span("2026-11-01T01:30:00-05:00", "2026-11-01T02:30:00-05:00")
    );
    assert_eq!(
        later_occ[0].span.start().offset().local_minus_utc(),
        -5 * 3600
    );
    assert_eq!(
        later_occ[0].identity,
        TimeBlockIdentity::Recurring {
            occurrence: OccurrenceKey::new(later_id, date("2026-11-01"), Some(FoldPolicy::Later)),
        }
    );

    // Half-open adjacency: both can occupy simultaneously without conflict.
    assert!(!earlier_occ[0].span.overlaps(later_occ[0].span));
    let schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(0, 0, 5, 0).unwrap()]).unwrap();
    let snapshot = ScheduleSnapshot::new(schedule.clone())
        .with_standalone_block(earlier_block.clone())
        .with_standalone_block(later_block.clone());
    let query = AvailabilityQuery::new(fall_window).unwrap();
    let report = snapshot.availability(&query).unwrap();
    // 00:00-04:00 (04:00Z) to 05:00-05:00 (10:00Z) = 360 min; minus 120 min busy = 240 min.
    assert_eq!(report.total_available_minutes(), 240);
    assert_eq!(
        report.available_slots,
        vec![
            ny_span("2026-11-01T00:00:00-04:00", "2026-11-01T01:30:00-04:00"),
            ny_span("2026-11-01T02:30:00-05:00", "2026-11-01T05:00:00-05:00"),
        ]
    );

    // Moving Earlier occurrence via its OccurrenceKey leaves Later completely untouched.
    let earlier_key = earlier_block
        .occurrence_key_for_date(date("2026-11-01"))
        .unwrap();
    assert_eq!(earlier_key.fold, Some(FoldPolicy::Earlier));
    let moved = ny_span("2026-11-01T03:00:00-05:00", "2026-11-01T04:00:00-05:00");
    assert!(
        snapshot
            .check_candidate_conflicts(
                CandidateBlock::busy(id(0x0139), None, moved, SchedulingSource::Manual),
                &ConflictCheckOptions {
                    exclusions: ExclusionSet::excluding_occurrence(earlier_key),
                    require_within_work_schedule: true,
                    display_timezone: Some(NY),
                },
            )
            .unwrap()
            .is_clear()
    );
    earlier_block
        .apply_exception(RecurrenceException::replace(
            date("2026-11-01"),
            Some(FoldPolicy::Earlier),
            moved,
            None,
        ))
        .unwrap();

    let moved_earlier = earlier_block.expand_in_window(fall_window).unwrap();
    assert_eq!(moved_earlier.len(), 1);
    assert_eq!(moved_earlier[0].span, moved);
    assert!(moved_earlier[0].is_replacement);
    assert_eq!(
        moved_earlier[0].identity,
        TimeBlockIdentity::Recurring {
            occurrence: earlier_key,
        }
    );
    // Later occurrence is unchanged.
    assert_eq!(
        later_block.expand_in_window(fall_window).unwrap(),
        later_occ
    );

    let after_move_report = ScheduleSnapshot::new(schedule)
        .with_standalone_block(earlier_block)
        .with_standalone_block(later_block)
        .availability(&query)
        .unwrap();
    assert_eq!(after_move_report.total_available_minutes(), 240);
    assert_eq!(
        after_move_report.available_slots,
        vec![
            // Free from 00:00-04:00 straight across the fold until 01:30-05:00 (150 min)
            ny_span("2026-11-01T00:00:00-04:00", "2026-11-01T01:30:00-05:00"),
            ny_span("2026-11-01T02:30:00-05:00", "2026-11-01T03:00:00-05:00"),
            ny_span("2026-11-01T04:00:00-05:00", "2026-11-01T05:00:00-05:00"),
        ]
    );
}

#[test]
fn cross_midnight_and_midnight_boundary_blocks_follow_half_open_semantics() {
    let cross_midnight = StandaloneTimeBlock::new(
        id(0x0140),
        None,
        ny_span("2026-11-09T23:30:00-05:00", "2026-11-10T00:30:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );
    let ends_at_midnight = StandaloneTimeBlock::new(
        id(0x0141),
        None,
        ny_span("2026-11-09T23:00:00-05:00", "2026-11-10T00:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );

    let day_09 = AvailabilityQuery::for_dates(
        DateSpan::new(date("2026-11-09"), date("2026-11-09")).unwrap(),
        NY,
    )
    .unwrap();
    let day_10 = AvailabilityQuery::for_dates(
        DateSpan::new(date("2026-11-10"), date("2026-11-10")).unwrap(),
        NY,
    )
    .unwrap();

    // Both appear on 11-09; only the cross-midnight block appears on 11-10.
    assert_eq!(
        cross_midnight
            .expand_in_window(day_09.window())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        ends_at_midnight
            .expand_in_window(day_09.window())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        cross_midnight
            .expand_in_window(day_10.window())
            .unwrap()
            .len(),
        1
    );
    assert!(
        ends_at_midnight
            .expand_in_window(day_10.window())
            .unwrap()
            .is_empty()
    );

    // 11-10 [00:00, 01:00) working window deducts only the first 30 minutes -> [00:30, 01:00).
    let schedule = WorkSchedule::new(NY)
        .with_date_override(
            date("2026-11-10"),
            vec![WorkWindow::from_hm(0, 0, 1, 0).unwrap()],
        )
        .unwrap();
    let snapshot = ScheduleSnapshot::new(schedule)
        .with_standalone_block(cross_midnight)
        .with_standalone_block(ends_at_midnight);

    let report = snapshot.availability(&day_10).unwrap();
    assert_eq!(
        report.available_slots,
        vec![ny_span(
            "2026-11-10T00:30:00-05:00",
            "2026-11-10T01:00:00-05:00"
        )]
    );
    assert_eq!(report.total_available_minutes(), 30);

    // Overnight contiguous schedule (22:00..24:00 + 00:00..02:00) coalesces across midnight.
    let overnight = WorkSchedule::new(NY)
        .with_date_override(
            date("2026-11-09"),
            vec![WorkWindow::from_hm(22, 0, 24, 0).unwrap()],
        )
        .unwrap()
        .with_date_override(
            date("2026-11-10"),
            vec![WorkWindow::from_hm(0, 0, 2, 0).unwrap()],
        )
        .unwrap();
    let multi_day = ny_span("2026-11-09T20:00:00-05:00", "2026-11-10T04:00:00-05:00");
    assert_eq!(
        overnight.working_intervals(multi_day, NY).unwrap(),
        vec![ny_span(
            "2026-11-09T22:00:00-05:00",
            "2026-11-10T02:00:00-05:00"
        )]
    );
}

#[test]
fn recurrence_exceptions_support_skip_replace_stable_keys_and_idempotent_replay() {
    let series_id = id(0x0110);
    let rule = CalendarRecurrence::new(
        date("2026-11-03"),
        Some(date("2026-11-17")),
        Frequency::Weekly,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let mut series = StandaloneTimeBlock::new_recurring(
        series_id,
        Some(id(0x0005)),
        ny_span("2026-11-03T10:00:00-05:00", "2026-11-03T11:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
        rule,
        Vec::new(),
    )
    .unwrap();

    let skip_11_10 = RecurrenceException::skip(date("2026-11-10"), None);
    let replace_11_17 = RecurrenceException::replace(
        date("2026-11-17"),
        None,
        ny_span("2026-11-17T12:00:00-05:00", "2026-11-17T13:00:00-05:00"),
        None,
    );

    assert_eq!(
        series.apply_exception(skip_11_10).unwrap(),
        ExceptionApplication::Added
    );
    assert_eq!(
        series.apply_exception(replace_11_17).unwrap(),
        ExceptionApplication::Added
    );

    // Simulate process restart via JSON round-trip and re-submit identical exceptions.
    let serialized = serde_json::to_string(&series).unwrap();
    let mut restored: StandaloneTimeBlock = serde_json::from_str(&serialized).unwrap();
    assert_eq!(restored, series);
    assert_eq!(
        restored.apply_exception(skip_11_10).unwrap(),
        ExceptionApplication::Unchanged
    );
    assert_eq!(
        restored.apply_exception(replace_11_17).unwrap(),
        ExceptionApplication::Unchanged
    );
    assert_eq!(restored.exceptions().len(), 2);

    let schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(9, 0, 13, 0).unwrap()]).unwrap();
    let snapshot = ScheduleSnapshot::new(schedule).with_standalone_block(restored.clone());

    let day_query = |d: &str| {
        AvailabilityQuery::new(ny_span(
            &format!("{d}T09:00:00-05:00"),
            &format!("{d}T13:00:00-05:00"),
        ))
        .unwrap()
    };

    // 11-03: normal occurrence 10:00-11:00.
    let r_03 = snapshot.availability(&day_query("2026-11-03")).unwrap();
    assert_eq!(
        r_03.available_slots,
        vec![
            ny_span("2026-11-03T09:00:00-05:00", "2026-11-03T10:00:00-05:00"),
            ny_span("2026-11-03T11:00:00-05:00", "2026-11-03T13:00:00-05:00"),
        ]
    );

    // 11-10: skipped -> full [09:00, 13:00) free, zero expanded rows.
    let q_10 = day_query("2026-11-10");
    assert!(restored.expand_in_window(q_10.window()).unwrap().is_empty());
    let r_10 = snapshot.availability(&q_10).unwrap();
    assert_eq!(
        r_10.available_slots,
        vec![ny_span(
            "2026-11-10T09:00:00-05:00",
            "2026-11-10T13:00:00-05:00"
        )]
    );

    // 11-17: replaced to 12:00-13:00 -> [09:00, 12:00) free; single row keeping original key.
    let q_17 = day_query("2026-11-17");
    let occ_17 = restored.expand_in_window(q_17.window()).unwrap();
    assert_eq!(occ_17.len(), 1);
    assert!(occ_17[0].is_replacement);
    assert_eq!(
        occ_17[0].span,
        ny_span("2026-11-17T12:00:00-05:00", "2026-11-17T13:00:00-05:00")
    );
    let key_17 = occ_17[0].identity.occurrence_key().unwrap();
    assert_eq!(key_17.to_string(), format!("{series_id}/2026-11-17"));
    assert_eq!(key_17.to_string().parse::<OccurrenceKey>().unwrap(), key_17);
    let r_17 = snapshot.availability(&q_17).unwrap();
    assert_eq!(
        r_17.available_slots,
        vec![ny_span(
            "2026-11-17T09:00:00-05:00",
            "2026-11-17T12:00:00-05:00"
        )]
    );

    // 11-24: past `through` -> no occurrence.
    let q_24 = day_query("2026-11-24");
    assert!(restored.expand_in_window(q_24.window()).unwrap().is_empty());
    let r_24 = snapshot.availability(&q_24).unwrap();
    assert_eq!(
        r_24.available_slots,
        vec![ny_span(
            "2026-11-24T09:00:00-05:00",
            "2026-11-24T13:00:00-05:00"
        )]
    );

    // Cross-day replacement: moving 11-17 to Wednesday 11-18 removes it from 11-17
    // and projects it on 11-18 with the original 2026-11-17 occurrence key.
    let cross_day = RecurrenceException::replace(
        date("2026-11-17"),
        None,
        ny_span("2026-11-18T11:00:00-05:00", "2026-11-18T12:00:00-05:00"),
        None,
    );
    assert_eq!(
        restored.apply_exception(cross_day).unwrap(),
        ExceptionApplication::Updated
    );
    assert!(restored.expand_in_window(q_17.window()).unwrap().is_empty());
    let occ_18 = restored
        .expand_in_window(day_query("2026-11-18").window())
        .unwrap();
    assert_eq!(occ_18.len(), 1);
    assert_eq!(
        occ_18[0].identity.occurrence_key().unwrap(),
        OccurrenceKey::new(series_id, date("2026-11-17"), None)
    );
}

#[test]
fn multi_day_and_cross_timezone_queries_are_independent_of_host_timezone() {
    let shanghai = chrono_tz::Asia::Shanghai;
    let schedule = WorkSchedule::weekdays(NY, vec![WorkWindow::from_hm(9, 0, 12, 0).unwrap()])
        .unwrap()
        .with_date_override(date("2026-11-11"), Vec::new()) // Wednesday holiday
        .unwrap();

    let all_day_busy = ScheduledCalendarEvent {
        id: id(0x0150),
        when: Span::DateSpan(DateSpan::new(date("2026-11-12"), date("2026-11-12")).unwrap()),
        availability: Availability::Busy,
        recurrence: None,
        exceptions: Vec::new(),
    };
    let all_day_free = ScheduledCalendarEvent {
        id: id(0x0151),
        when: Span::DateSpan(DateSpan::new(date("2026-11-10"), date("2026-11-10")).unwrap()),
        availability: Availability::Free,
        recurrence: None,
        exceptions: Vec::new(),
    };
    let tuesday_block = StandaloneTimeBlock::new(
        id(0x0152),
        None,
        ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T11:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );

    let snapshot = ScheduleSnapshot::new(schedule)
        .with_calendar_event(all_day_busy)
        .with_calendar_event(all_day_free)
        .with_standalone_block(tuesday_block);

    // Mon Nov 9 through Thu Nov 12 in New York:
    // Mon 09:00-12:00 (180m), Tue 09:00-10:00 + 11:00-12:00 (120m), Wed holiday (0m), Thu all-day busy (0m).
    let ny_query = AvailabilityQuery::for_dates(
        DateSpan::new(date("2026-11-09"), date("2026-11-12")).unwrap(),
        NY,
    )
    .unwrap();
    let ny_report = snapshot.availability(&ny_query).unwrap();
    assert_eq!(ny_report.total_available_minutes(), 300);
    assert_eq!(
        ny_report.available_slots,
        vec![
            ny_span("2026-11-09T09:00:00-05:00", "2026-11-09T12:00:00-05:00"),
            ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
        ]
    );

    // Same UTC window formatted in Asia/Shanghai yields identical UTC instants and minutes.
    let shanghai_window = DateTimeSpan::from_utc(
        ny_query.window().start_utc(),
        ny_query.window().end_utc(),
        shanghai,
    )
    .unwrap();
    let shanghai_query = AvailabilityQuery::new(shanghai_window).unwrap();
    let shanghai_report = snapshot.availability(&shanghai_query).unwrap();
    assert_eq!(shanghai_report.total_available_minutes(), 300);
    let ny_utc: Vec<_> = ny_report
        .available_slots
        .iter()
        .map(|s| (s.start_utc(), s.end_utc()))
        .collect();
    let sh_utc: Vec<_> = shanghai_report
        .available_slots
        .iter()
        .map(|s| (s.start_utc(), s.end_utc()))
        .collect();
    assert_eq!(ny_utc, sh_utc);
    assert_eq!(shanghai_report.available_slots[0].timezone(), shanghai);
}

#[test]
fn locked_commit_verification_catches_concurrent_overlap_external_event_and_batch_self_conflict() {
    let item_a = id(0x0201);
    let item_b = id(0x0203);
    let block_a = id(0x0211);
    let block_b1 = id(0x0212);
    let block_b2 = id(0x0213);

    let schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(9, 0, 12, 0).unwrap()]).unwrap();
    let base_snapshot = ScheduleSnapshot::new(schedule.clone());
    let revisions = BTreeMap::from([
        (item_a, "rev-a-1".to_owned()),
        (item_b, "rev-b-1".to_owned()),
    ]);
    let opts = ConflictCheckOptions {
        require_within_work_schedule: true,
        display_timezone: Some(NY),
        ..Default::default()
    };

    let cand_a = [CandidateBlock::busy(
        block_a,
        Some(item_a),
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        SchedulingSource::Agent,
    )];
    let cand_b = [
        CandidateBlock::busy(
            block_b1,
            Some(item_b),
            ny_span("2026-11-10T09:30:00-05:00", "2026-11-10T10:30:00-05:00"),
            SchedulingSource::Agent,
        ),
        CandidateBlock::busy(
            block_b2,
            Some(item_b),
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            SchedulingSource::Agent,
        ),
    ];

    // Both A and B look clear on the initial read snapshot.
    assert!(
        base_snapshot
            .check_batch_conflicts(&cand_a, &opts)
            .unwrap()
            .is_clear()
    );
    assert!(
        base_snapshot
            .check_batch_conflicts(&cand_b, &opts)
            .unwrap()
            .is_clear()
    );

    // A acquires Vault lock first and commits; B re-checks under lock and is rejected.
    let snapshot_after_a = base_snapshot
        .clone()
        .with_standalone_block(StandaloneTimeBlock::new(
            block_a,
            Some(item_a),
            cand_a[0].span,
            Availability::Busy,
            SchedulingSource::Agent,
        ));
    let b_after_a = snapshot_after_a
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: item_b,
                expected_revision: "rev-b-1".to_owned(),
            }],
            &revisions,
            &cand_b,
            &opts,
        )
        .unwrap();
    assert!(!b_after_a.is_approved());
    assert!(b_after_a.stale_revisions.is_empty());
    assert_eq!(b_after_a.conflicts.occupancy_conflicts.len(), 1);
    assert_eq!(
        b_after_a.conflicts.occupancy_conflicts[0].candidate_id,
        block_b1
    );
    assert_eq!(
        b_after_a.conflicts.occupancy_conflicts[0].overlap,
        ny_span("2026-11-10T09:30:00-05:00", "2026-11-10T10:00:00-05:00")
    );

    // Swap lock order: B commits both blocks first; A re-checks under lock and is rejected.
    let snapshot_after_b = base_snapshot
        .clone()
        .with_standalone_block(StandaloneTimeBlock::new(
            block_b1,
            Some(item_b),
            cand_b[0].span,
            Availability::Busy,
            SchedulingSource::Agent,
        ))
        .with_standalone_block(StandaloneTimeBlock::new(
            block_b2,
            Some(item_b),
            cand_b[1].span,
            Availability::Busy,
            SchedulingSource::Agent,
        ));
    let a_after_b = snapshot_after_b
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: item_a,
                expected_revision: "rev-a-1".to_owned(),
            }],
            &revisions,
            &cand_a,
            &opts,
        )
        .unwrap();
    assert!(!a_after_b.is_approved());
    assert_eq!(a_after_b.conflicts.occupancy_conflicts.len(), 1);
    assert_eq!(
        a_after_b.conflicts.occupancy_conflicts[0].candidate_id,
        block_a
    );
    assert_eq!(
        a_after_b.conflicts.occupancy_conflicts[0].overlap,
        ny_span("2026-11-10T09:30:00-05:00", "2026-11-10T10:00:00-05:00")
    );

    // Missing document revision (deleted target) is reported as stale with current_revision = None.
    let missing_target = base_snapshot
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: item_a,
                expected_revision: "rev-a-1".to_owned(),
            }],
            &BTreeMap::new(),
            &cand_a,
            &opts,
        )
        .unwrap();
    assert!(!missing_target.is_approved());
    assert_eq!(missing_target.stale_revisions.len(), 1);
    assert_eq!(missing_target.stale_revisions[0].current_revision, None);

    // External Busy CalendarEvent [09:45, 10:00) added while item_b revision is unchanged:
    // B must still be rejected.
    let external_event_id = id(0x0220);
    let snapshot_with_event = base_snapshot
        .clone()
        .with_calendar_event(ScheduledCalendarEvent {
            id: external_event_id,
            when: Span::DateTimeSpan(ny_span(
                "2026-11-10T09:45:00-05:00",
                "2026-11-10T10:00:00-05:00",
            )),
            availability: Availability::Busy,
            recurrence: None,
            exceptions: Vec::new(),
        });
    let b_vs_event = snapshot_with_event
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: item_b,
                expected_revision: "rev-b-1".to_owned(),
            }],
            &revisions,
            &cand_b,
            &opts,
        )
        .unwrap();
    assert!(!b_vs_event.is_approved());
    assert_eq!(
        b_vs_event.conflicts.occupancy_conflicts[0].existing,
        OccupancySource::CalendarEvent {
            event_id: external_event_id,
            occurrence: None,
        }
    );

    // Intra-batch overlap is rejected even on an empty snapshot.
    let self_overlapping = [
        CandidateBlock::busy(
            id(0x0231),
            Some(item_b),
            ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:30:00-05:00"),
            SchedulingSource::Agent,
        ),
        CandidateBlock::busy(
            id(0x0232),
            Some(item_b),
            ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T11:00:00-05:00"),
            SchedulingSource::Agent,
        ),
    ];
    let self_report = base_snapshot
        .check_batch_conflicts(&self_overlapping, &opts)
        .unwrap();
    assert_eq!(self_report.batch_conflicts.len(), 1);
    assert_eq!(
        self_report.batch_conflicts[0].overlap,
        ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T10:30:00-05:00")
    );

    // Adjacent B blocks [10:00, 11:00) and [11:00, 12:00) alongside A [09:00, 10:00) all pass.
    let adjacent_b = [
        CandidateBlock::busy(
            block_b1,
            Some(item_b),
            ny_span("2026-11-10T10:00:00-05:00", "2026-11-10T11:00:00-05:00"),
            SchedulingSource::Agent,
        ),
        CandidateBlock::busy(
            block_b2,
            Some(item_b),
            ny_span("2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00"),
            SchedulingSource::Agent,
        ),
    ];
    let ok = snapshot_after_a
        .verify_commit_under_lock(
            &[RevisionExpectation {
                document_id: item_b,
                expected_revision: "rev-b-1".to_owned(),
            }],
            &revisions,
            &adjacent_b,
            &opts,
        )
        .unwrap();
    assert!(ok.is_approved());

    // Outside WorkSchedule check reports exact uncovered portion.
    let spills_past_noon = CandidateBlock::busy(
        id(0x0240),
        Some(item_b),
        ny_span("2026-11-10T11:30:00-05:00", "2026-11-10T12:30:00-05:00"),
        SchedulingSource::Scheduler,
    );
    let outside = base_snapshot
        .check_candidate_conflicts(spills_past_noon, &opts)
        .unwrap();
    assert_eq!(outside.outside_work_schedule.len(), 1);
    assert_eq!(
        outside.outside_work_schedule[0].uncovered_spans,
        vec![ny_span(
            "2026-11-10T12:00:00-05:00",
            "2026-11-10T12:30:00-05:00"
        )]
    );

    // Free candidate does not conflict with existing busy block A.
    let free_cand = CandidateBlock::free(
        id(0x0241),
        Some(item_b),
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        SchedulingSource::Manual,
    );
    assert!(
        snapshot_after_a
            .check_candidate_conflicts(free_cand, &opts)
            .unwrap()
            .is_clear()
    );
}

#[test]
fn invalid_inputs_produce_explicit_scheduling_errors() {
    // Invalid LocalDayTime strings and reversed/zero WorkWindow.
    for bad in ["25:00", "24:01", "9:00", "not-a-time", "24:00:01"] {
        assert!(matches!(
            bad.parse::<LocalDayTime>(),
            Err(SchedulingError::InvalidLocalTime { .. })
        ));
    }
    assert!(matches!(
        WorkWindow::from_hm(12, 0, 12, 0),
        Err(SchedulingError::InvalidWorkWindowOrder { .. })
    ));
    assert!(matches!(
        WorkWindow::from_hm(14, 0, 12, 0),
        Err(SchedulingError::InvalidWorkWindowOrder { .. })
    ));

    // Overlapping WorkWindows on weekday or date override.
    assert!(matches!(
        WorkSchedule::new(NY).with_day_windows(
            Weekday::Monday,
            vec![
                WorkWindow::from_hm(9, 0, 12, 0).unwrap(),
                WorkWindow::from_hm(11, 30, 14, 0).unwrap(),
            ],
        ),
        Err(SchedulingError::OverlappingWorkWindows { .. })
    ));
    assert!(matches!(
        WorkSchedule::new(NY).with_date_override(
            date("2026-11-10"),
            vec![
                WorkWindow::from_hm(9, 0, 12, 0).unwrap(),
                WorkWindow::from_hm(11, 0, 13, 0).unwrap(),
            ],
        ),
        Err(SchedulingError::OverlappingWorkWindows { .. })
    ));

    // Oversized query (> 366 days), skipped Apia date window, zero minimum slot duration.
    let over_year = DateTimeSpan::new(
        dt("2025-01-01T00:00:00+00:00"),
        dt("2026-01-03T00:00:00+00:00"),
        chrono_tz::UTC,
    )
    .unwrap();
    assert_eq!(
        AvailabilityQuery::new(over_year),
        Err(SchedulingError::QueryWindowTooLarge { max_days: 366 })
    );
    assert!(matches!(
        AvailabilityQuery::for_dates(
            DateSpan::new(date("2011-12-30"), date("2011-12-30")).unwrap(),
            chrono_tz::Pacific::Apia,
        ),
        Err(SchedulingError::EmptyDateWindow { .. })
    ));
    let valid_query = AvailabilityQuery::new(ny_span(
        "2026-11-10T09:00:00-05:00",
        "2026-11-10T10:00:00-05:00",
    ))
    .unwrap();
    assert_eq!(
        SlotRequest::try_from_minutes(valid_query, 0),
        Err(SchedulingError::ZeroMinimumSlotDuration)
    );

    // Invalid OccurrenceKey strings.
    for bad_key in [
        "not-a-uuid/2026-11-10",
        "71000000-0000-4000-8000-000000000110",
        "71000000-0000-4000-8000-000000000110/2026-02-30",
        "71000000-0000-4000-8000-000000000110/2026-11-01@middle",
    ] {
        assert!(matches!(
            bad_key.parse::<OccurrenceKey>(),
            Err(SchedulingError::InvalidOccurrenceKey { .. })
        ));
    }

    // Recurrence & exception validation errors.
    let non_recurring_id = id(0x0301);
    let mut single = StandaloneTimeBlock::new(
        non_recurring_id,
        None,
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );
    assert_eq!(
        single.apply_exception(RecurrenceException::skip(date("2026-11-10"), None)),
        Err(SchedulingError::ExceptionsWithoutRecurrence {
            block_id: non_recurring_id,
        })
    );
    single.cancel();
    assert_eq!(
        single.reschedule(ny_span(
            "2026-11-10T11:00:00-05:00",
            "2026-11-10T12:00:00-05:00"
        )),
        Err(SchedulingError::BlockCancelled {
            block_id: non_recurring_id,
        })
    );

    // Anchor mismatch.
    let bad_anchor_rule = CalendarRecurrence::new(
        date("2026-11-04"),
        None,
        Frequency::Weekly,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    assert_eq!(
        StandaloneTimeBlock::new_recurring(
            id(0x0302),
            None,
            ny_span("2026-11-03T10:00:00-05:00", "2026-11-03T11:00:00-05:00"),
            Availability::Busy,
            SchedulingSource::Manual,
            bad_anchor_rule,
            Vec::new(),
        ),
        Err(SchedulingError::Recurrence(RecurrenceError::EventStart))
    );

    // Exception date outside rule, duplicate exception key, unexpected fold, direct reschedule.
    let weekly_id = id(0x0303);
    let weekly_rule = CalendarRecurrence::new(
        date("2026-11-03"),
        Some(date("2026-11-17")),
        Frequency::Weekly,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let mut weekly = StandaloneTimeBlock::new_recurring(
        weekly_id,
        None,
        ny_span("2026-11-03T10:00:00-05:00", "2026-11-03T11:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
        weekly_rule,
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        weekly.reschedule(ny_span(
            "2026-11-03T12:00:00-05:00",
            "2026-11-03T13:00:00-05:00"
        )),
        Err(SchedulingError::CannotRescheduleRecurringDirectly {
            block_id: weekly_id,
        })
    );
    assert_eq!(
        weekly.apply_exception(RecurrenceException::skip(date("2026-11-04"), None)),
        Err(SchedulingError::InvalidExceptionDate {
            series_id: weekly_id,
            original_date: date("2026-11-04"),
        })
    );
    assert_eq!(
        weekly.apply_exception(RecurrenceException::skip(date("2026-11-24"), None)),
        Err(SchedulingError::InvalidExceptionDate {
            series_id: weekly_id,
            original_date: date("2026-11-24"),
        })
    );
    assert_eq!(
        weekly.apply_exception(RecurrenceException::skip(
            date("2026-11-10"),
            Some(FoldPolicy::Earlier),
        )),
        Err(SchedulingError::UnexpectedExceptionFold {
            series_id: weekly_id,
            original_date: date("2026-11-10"),
            fold: FoldPolicy::Earlier,
        })
    );
    assert_eq!(
        StandaloneTimeBlock::new_recurring(
            weekly_id,
            None,
            ny_span("2026-11-03T10:00:00-05:00", "2026-11-03T11:00:00-05:00"),
            Availability::Busy,
            SchedulingSource::Manual,
            weekly_rule,
            vec![
                RecurrenceException::skip(date("2026-11-10"), None),
                RecurrenceException::skip(date("2026-11-10"), None),
            ],
        ),
        Err(SchedulingError::DuplicateExceptionKey {
            series_id: weekly_id,
            original_date: date("2026-11-10"),
            fold: None,
        })
    );
    assert!(
        !weekly
            .remove_exception(OccurrenceSlot::new(date("2026-11-10"), None))
            .unwrap()
    );

    // DST gap skipped date and DST fold missing/mismatched fold errors.
    let gap_id = id(0x0304);
    let mut gap_series = StandaloneTimeBlock::new_recurring(
        gap_id,
        None,
        ny_span("2026-03-07T02:30:00-05:00", "2026-03-07T03:30:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
        CalendarRecurrence::new(
            date("2026-03-07"),
            Some(date("2026-03-09")),
            Frequency::Daily,
            NonZeroU16::MIN,
            DstPolicy {
                gap: GapPolicy::Skip,
                fold: FoldPolicy::Earlier,
            },
        )
        .unwrap(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        gap_series.apply_exception(RecurrenceException::skip(date("2026-03-08"), None)),
        Err(SchedulingError::SkippedGapExceptionDate {
            series_id: gap_id,
            original_date: date("2026-03-08"),
        })
    );

    let fold_id = id(0x0305);
    let mut fold_series = StandaloneTimeBlock::new_recurring(
        fold_id,
        None,
        ny_span("2026-10-31T01:30:00-04:00", "2026-10-31T02:30:00-04:00"),
        Availability::Busy,
        SchedulingSource::Manual,
        CalendarRecurrence::new(
            date("2026-10-31"),
            Some(date("2026-11-02")),
            Frequency::Daily,
            NonZeroU16::MIN,
            DstPolicy {
                gap: GapPolicy::Skip,
                fold: FoldPolicy::Earlier,
            },
        )
        .unwrap(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        fold_series.apply_exception(RecurrenceException::skip(date("2026-11-01"), None)),
        Err(SchedulingError::MissingExceptionFold {
            series_id: fold_id,
            original_date: date("2026-11-01"),
            expected: FoldPolicy::Earlier,
        })
    );
    assert_eq!(
        fold_series.apply_exception(RecurrenceException::skip(
            date("2026-11-01"),
            Some(FoldPolicy::Later),
        )),
        Err(SchedulingError::ExceptionFoldMismatch {
            series_id: fold_id,
            original_date: date("2026-11-01"),
            expected: FoldPolicy::Earlier,
            actual: FoldPolicy::Later,
        })
    );

    // Snapshot & batch duplicate/conflict errors.
    let dup_block = StandaloneTimeBlock::new(
        id(0x0310),
        None,
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
    );
    let dup_snapshot = ScheduleSnapshot::new(ny_standard_schedule())
        .with_standalone_block(dup_block.clone())
        .with_standalone_block(dup_block);
    assert_eq!(
        dup_snapshot.validate(),
        Err(SchedulingError::DuplicateTimeBlockId(id(0x0310)))
    );

    let dup_event = ScheduledCalendarEvent {
        id: id(0x0311),
        when: Span::DateTimeSpan(ny_span(
            "2026-11-10T09:00:00-05:00",
            "2026-11-10T10:00:00-05:00",
        )),
        availability: Availability::Busy,
        recurrence: None,
        exceptions: Vec::new(),
    };
    let dup_event_snapshot = ScheduleSnapshot::new(ny_standard_schedule())
        .with_calendar_event(dup_event.clone())
        .with_calendar_event(dup_event);
    assert_eq!(
        dup_event_snapshot.validate(),
        Err(SchedulingError::DuplicateCalendarEventId(id(0x0311)))
    );

    let bad_event_snapshot =
        ScheduleSnapshot::new(ny_standard_schedule()).with_calendar_event(ScheduledCalendarEvent {
            id: id(0x0312),
            when: Span::DateTimeSpan(ny_span(
                "2026-11-10T09:00:00-05:00",
                "2026-11-10T10:00:00-05:00",
            )),
            availability: Availability::Busy,
            recurrence: None,
            exceptions: vec![RecurrenceException::skip(date("2026-11-10"), None)],
        });
    assert_eq!(
        bad_event_snapshot.validate(),
        Err(SchedulingError::EventExceptionsWithoutRecurrence {
            event_id: id(0x0312),
        })
    );

    let empty_snapshot = ScheduleSnapshot::new(ny_standard_schedule());
    let dup_cand = CandidateBlock::busy(
        id(0x0313),
        None,
        ny_span("2026-11-10T09:00:00-05:00", "2026-11-10T10:00:00-05:00"),
        SchedulingSource::Manual,
    );
    assert_eq!(
        empty_snapshot
            .check_batch_conflicts(&[dup_cand, dup_cand], &ConflictCheckOptions::default()),
        Err(SchedulingError::DuplicateCandidateId(id(0x0313)))
    );

    assert_eq!(
        empty_snapshot.verify_commit_under_lock(
            &[
                RevisionExpectation {
                    document_id: id(0x0314),
                    expected_revision: "rev-a".to_owned(),
                },
                RevisionExpectation {
                    document_id: id(0x0314),
                    expected_revision: "rev-b".to_owned(),
                },
            ],
            &BTreeMap::new(),
            &[],
            &ConflictCheckOptions::default(),
        ),
        Err(SchedulingError::ConflictingRevisionExpectation {
            document_id: id(0x0314),
        })
    );

    // All-day recurring calendar event rejects timed recurrence exceptions.
    let all_day_rule = CalendarRecurrence::new(
        date("2026-11-03"),
        Some(date("2026-11-17")),
        Frequency::Weekly,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let bad_all_day =
        ScheduleSnapshot::new(ny_standard_schedule()).with_calendar_event(ScheduledCalendarEvent {
            id: id(0x0315),
            when: Span::DateSpan(DateSpan::new(date("2026-11-03"), date("2026-11-03")).unwrap()),
            availability: Availability::Busy,
            recurrence: Some(all_day_rule),
            exceptions: vec![RecurrenceException::skip(date("2026-11-10"), None)],
        });
    assert_eq!(
        bad_all_day.validate(),
        Err(SchedulingError::AllDayEventTimedExceptions {
            event_id: id(0x0315),
        })
    );
}

#[test]
fn serde_round_trips_valid_models_and_rejects_invalid_payloads() {
    let schedule = WorkSchedule::weekdays(
        NY,
        vec![
            WorkWindow::from_hm(9, 0, 12, 0).unwrap(),
            WorkWindow::from_hm(13, 0, 24, 0).unwrap(),
        ],
    )
    .unwrap()
    .with_date_override(date("2026-11-11"), Vec::new())
    .unwrap();
    let json = serde_json::to_string(&schedule).unwrap();
    assert_eq!(
        serde_json::from_str::<WorkSchedule>(&json).unwrap(),
        schedule
    );

    // Overlapping windows in serialized WorkSchedule are rejected on deserialize.
    let bad_schedule_json = r#"{
        "timezone": "America/New_York",
        "weekly": {
            "monday": [
                {"start": "09:00:00", "end": "12:00:00"},
                {"start": "11:00:00", "end": "14:00:00"}
            ]
        }
    }"#;
    assert!(serde_json::from_str::<WorkSchedule>(bad_schedule_json).is_err());

    // StandaloneTimeBlock with a DST gap endpoint or exceptions without recurrence is rejected.
    let gap_block_json = r#"{
        "id": "71000000-0000-4000-8000-000000000320",
        "span": {
            "start": "2026-03-08T02:30:00-05:00",
            "end": "2026-03-08T03:30:00-04:00",
            "timezone": "America/New_York"
        }
    }"#;
    assert!(serde_json::from_str::<StandaloneTimeBlock>(gap_block_json).is_err());

    let orphan_exception_json = r#"{
        "id": "71000000-0000-4000-8000-000000000321",
        "span": {
            "start": "2026-11-10T09:00:00-05:00",
            "end": "2026-11-10T10:00:00-05:00",
            "timezone": "America/New_York"
        },
        "exceptions": [
            {"original_date": "2026-11-10", "action": {"kind": "skip"}}
        ]
    }"#;
    assert!(serde_json::from_str::<StandaloneTimeBlock>(orphan_exception_json).is_err());

    // OccurrenceKey display and parse round-trip across normal and DST fold forms.
    for key in [
        OccurrenceKey::new(id(0x0110), date("2026-11-17"), None),
        OccurrenceKey::new(id(0x0130), date("2026-11-01"), Some(FoldPolicy::Earlier)),
        OccurrenceKey::new(id(0x0131), date("2026-11-01"), Some(FoldPolicy::Later)),
    ] {
        let rendered = key.to_string();
        assert_eq!(rendered.parse::<OccurrenceKey>().unwrap(), key);
    }
}

#[test]
fn recurring_calendar_event_exceptions_and_anchor_on_fold_work_consistently() {
    // Recurring Busy calendar event with skip + replace exceptions.
    let event_id = id(0x0401);
    let rule = CalendarRecurrence::new(
        date("2026-11-03"),
        Some(date("2026-11-17")),
        Frequency::Weekly,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let event = ScheduledCalendarEvent {
        id: event_id,
        when: Span::DateTimeSpan(ny_span(
            "2026-11-03T10:00:00-05:00",
            "2026-11-03T11:00:00-05:00",
        )),
        availability: Availability::Busy,
        recurrence: Some(rule),
        exceptions: vec![
            RecurrenceException::skip(date("2026-11-10"), None),
            RecurrenceException::replace(
                date("2026-11-17"),
                None,
                ny_span("2026-11-17T12:00:00-05:00", "2026-11-17T13:00:00-05:00"),
                None,
            ),
        ],
    };
    let schedule =
        WorkSchedule::uniform(NY, vec![WorkWindow::from_hm(9, 0, 13, 0).unwrap()]).unwrap();
    let snapshot = ScheduleSnapshot::new(schedule).with_calendar_event(event);

    let r_10 = snapshot
        .availability(
            &AvailabilityQuery::new(ny_span(
                "2026-11-10T09:00:00-05:00",
                "2026-11-10T13:00:00-05:00",
            ))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(r_10.total_available_minutes(), 240);

    let r_17 = snapshot
        .availability(
            &AvailabilityQuery::new(ny_span(
                "2026-11-17T09:00:00-05:00",
                "2026-11-17T13:00:00-05:00",
            ))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        r_17.available_slots,
        vec![ny_span(
            "2026-11-17T09:00:00-05:00",
            "2026-11-17T12:00:00-05:00"
        )]
    );
    assert_eq!(
        r_17.busy_intervals[0].sources,
        vec![OccupancySource::CalendarEvent {
            event_id,
            occurrence: Some(OccurrenceKey::new(event_id, date("2026-11-17"), None)),
        }]
    );

    // Series anchored directly on a DST fold with explicit -05:00 offset derives Later fold.
    let anchor_fold_id = id(0x0402);
    let anchor_fold_rule = CalendarRecurrence::new(
        date("2026-11-01"),
        Some(date("2026-11-02")),
        Frequency::Daily,
        NonZeroU16::MIN,
        DstPolicy {
            gap: GapPolicy::Skip,
            fold: FoldPolicy::Earlier,
        },
    )
    .unwrap();
    let anchor_fold_block = StandaloneTimeBlock::new_recurring(
        anchor_fold_id,
        None,
        ny_span("2026-11-01T01:30:00-05:00", "2026-11-01T02:30:00-05:00"),
        Availability::Busy,
        SchedulingSource::Manual,
        anchor_fold_rule,
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        anchor_fold_block
            .occurrence_key_for_date(date("2026-11-01"))
            .unwrap(),
        OccurrenceKey::new(anchor_fold_id, date("2026-11-01"), Some(FoldPolicy::Later))
    );
}
