// Copy into a temporary git archive at crates/workflow/tests/phase4_preflight_clock.rs.
use chrono::{DateTime, Utc};
use chrono_tz::America::New_York;
use mcbtodo_workflow::schedule::{DstResolution, MissedPolicy, Schedule};

fn instant(value: &str) -> DateTime<Utc> {
    value.parse().expect("valid fixture UTC instant")
}

#[test]
fn new_york_daily_eight_and_missed_run_once() {
    let clock = Schedule::cron("0 8 * * *", New_York, DstResolution::Earlier).unwrap();
    for (before, due, following) in [
        (
            "2026-03-07T12:59:59Z",
            "2026-03-07T13:00:00Z",
            "2026-03-08T12:00:00Z",
        ),
        (
            "2026-10-31T11:59:59Z",
            "2026-10-31T12:00:00Z",
            "2026-11-01T13:00:00Z",
        ),
    ] {
        let (before, due, following) = (instant(before), instant(due), instant(following));
        assert_eq!(clock.next_after(before), Some(due));
        assert_eq!(clock.next_after(due), Some(following));
        assert_eq!(
            clock.missed(before, due, MissedPolicy::RunOnce).occurrences,
            [due]
        );
        assert_eq!(clock.missed(due, due, MissedPolicy::RunOnce).total, 0);
    }
    let missed = clock.missed(
        instant("2026-03-06T13:01:00Z"),
        instant("2026-03-08T14:00:00Z"),
        MissedPolicy::RunOnce,
    );
    assert_eq!(missed.total, 2);
    assert_eq!(missed.occurrences, [instant("2026-03-08T12:00:00Z")]);
}
