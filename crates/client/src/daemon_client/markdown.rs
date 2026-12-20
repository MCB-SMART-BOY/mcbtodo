//! Typed Markdown daemon operations shared by CLI and MCP.
use super::{exchange_at, send_command};
use anyhow::{Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
pub use mcbtodo_domain::{
    DailyBatchKind, DailyPage, DailyQuery, DailyResult, DoneBatchReceipt, DoneReceipt, Id,
};
pub use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, Response, wire};
pub use mcbtodo_protocol::{
    focus::DailyFocusReport,
    notifications::{NotificationPage, ReminderNotificationPage},
};
use std::{collections::HashSet, path::Path, sync::atomic::AtomicBool};

/// A page belongs to one query, position and observation. Batch entries
/// also have independent cursors, checked before any page is displayed.
///
/// ```no_run
/// use mcbtodo_client::daemon_client::markdown::{daily, DailyQuery, WorkspacePaths};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let paths = WorkspacePaths::discover()?;
/// let page = daily(&paths.socket_path(), DailyQuery::Next, 20, 0, None)?;
/// println!("{}", page.total);
/// # Ok(())
/// # }
/// ```
pub fn daily(
    socket: &Path,
    query: DailyQuery,
    limit: u16,
    offset: u32,
    version: Option<Id>,
) -> Result<DailyPage> {
    let request = Request::Daily {
        query: query.clone(),
        limit,
        offset,
        version,
    };
    let Response::Daily(page) = exchange_at(socket, request, &AtomicBool::new(false))? else {
        bail!("unexpected response from mcbtodo serve")
    };
    ensure!(
        version.is_none_or(|v| v == page.version) && matches_query(&query, &page, offset, limit),
        "inconsistent query page from mcbtodo serve"
    );
    Ok(*page)
}

fn matches_query(query: &DailyQuery, page: &DailyPage, offset: u32, limit: u16) -> bool {
    let valid = match (query, &page.data) {
        (DailyQuery::Today { date }, DailyResult::Today { date: actual, .. })
        | (DailyQuery::Review { date }, DailyResult::Review { date: actual, .. }) => {
            date.is_none_or(|expected| expected == *actual)
        }
        (DailyQuery::Next, DailyResult::Next { .. })
        | (DailyQuery::NextIds, DailyResult::NextIds { .. })
        | (DailyQuery::Show { .. }, DailyResult::Show { .. })
        | (DailyQuery::Why { .. }, DailyResult::Why { .. }) => true,
        (DailyQuery::Summary { .. }, DailyResult::Summary { .. }) => page.total == 1,
        (DailyQuery::WhyIds { target }, DailyResult::WhyIds { target: actual, .. }) => {
            target.parse::<Id>().ok().is_none_or(|id| id == *actual)
        }
        (
            DailyQuery::Batch {
                kind,
                targets,
                offset: inner,
                limit: size,
            },
            DailyResult::Batch { pages },
        ) => {
            targets.len() == page.total as usize
                && pages
                    .iter()
                    .zip(targets.iter().skip(offset as usize))
                    .all(|(entry, target)| {
                        let item = match (kind, &entry.data) {
                            (DailyBatchKind::Show, DailyResult::Show { item, .. })
                            | (DailyBatchKind::Why, DailyResult::Why { item, .. }) => item,
                            (DailyBatchKind::Summary, DailyResult::Summary { item })
                                if entry.total == 1 =>
                            {
                                item
                            }
                            _ => return false,
                        };
                        entry.version == page.version
                            && entry.timezone == page.timezone
                            && valid_cursor(entry, *inner, *size)
                            && target
                                .parse::<Id>()
                                .map_or_else(|_| *target == item.title, |id| id == item.id)
                    })
        }
        _ => false,
    };
    valid && valid_cursor(page, offset, limit)
}

fn valid_cursor(page: &DailyPage, offset: u32, limit: u16) -> bool {
    let rows = page.data.rows();
    page.next_offset
        .is_none_or(|next| next > offset && next < page.total)
        && rows <= usize::from(limit)
        && offset.checked_add(rows as u32) == Some(page.next_offset.unwrap_or(page.total))
}

/// Verify the entire receipt from this single submission. Never retry a
/// write just because a response was lost or could not be decoded.
pub fn complete(socket: &Path, target: String, revision: Option<String>) -> Result<DoneReceipt> {
    let target_id = target.parse::<Id>().ok();
    let request = Request::Done { target, revision };
    let Response::Done(receipt) = exchange_at(socket, request, &AtomicBool::new(false))? else {
        bail!("Unexpected completion response")
    };
    ensure!(
        target_id.is_none_or(|id| id == receipt.id)
            && receipt.completed == receipt.event_id.is_some()
            && (receipt.completed || receipt.unlocked.is_empty()),
        "Inconsistent completion receipt"
    );
    Ok(*receipt)
}

pub fn complete_batch(socket: &Path, targets: Vec<String>) -> Result<DoneBatchReceipt> {
    let request = Request::DoneBatch {
        targets: targets.clone(),
    };
    // Preflight the exact encoded envelope before opening a connection.
    wire::write(&mut std::io::sink(), &request)?;
    let Response::DoneBatch(batch) = exchange_at(socket, request, &AtomicBool::new(false))? else {
        bail!("Unexpected batch completion response")
    };
    ensure!(
        matches_input(&targets, &batch),
        "Inconsistent batch completion receipt"
    );
    Ok(*batch)
}

// An input can name a unit again by title after using its UUID or vice versa.
// Verify the ordered receipt and all final unlocks before feeding a pipeline.
fn matches_input(targets: &[String], receipt: &DoneBatchReceipt) -> bool {
    let mut seen = HashSet::new();
    let mut titles = HashSet::new();
    let mut events = HashSet::new();
    let mut items = receipt.items.iter();
    for target in targets {
        let id = target.parse::<Id>().ok();
        if id.map_or_else(|| titles.contains(target.as_str()), |id| seen.contains(&id)) {
            continue;
        }
        let Some(item) = items.next() else {
            return false;
        };
        if id.map_or_else(|| item.title != *target, |id| item.id != id)
            || !seen.insert(item.id)
            || item.event_id.is_some_and(|event| !events.insert(event))
        {
            return false;
        }
        titles.insert(item.title.as_str());
    }
    items.next().is_none()
        && (!events.is_empty() || receipt.unlocked.is_empty())
        && receipt.unlocked.iter().all(|item| seen.insert(item.id))
}

pub fn notifications(paths: &WorkspacePaths, before: Option<Id>) -> Result<NotificationPage> {
    let Response::Notifications(page) = send_command(paths, Request::ListNotifications { before })?
    else {
        bail!("unexpected response to notifications request")
    };
    Ok(page)
}

pub fn reminder_notifications(
    paths: &WorkspacePaths,
    before: Option<Id>,
) -> Result<ReminderNotificationPage> {
    let Response::ReminderNotifications(page) =
        send_command(paths, Request::ListReminderNotifications { before })?
    else {
        bail!("unexpected response to notifications request")
    };
    Ok(page)
}

pub fn focus_report(
    paths: &WorkspacePaths,
    date: NaiveDate,
    timezone: Tz,
) -> Result<DailyFocusReport> {
    let request = Request::FocusReport {
        date,
        timezone: timezone.name().into(),
    };
    let Response::FocusReport(report) = send_command(paths, request)? else {
        bail!("unexpected response to focus report request for {date}")
    };
    ensure!(
        report.date == date && report.timezone == timezone.name(),
        "mismatched focus report response for {date} ({timezone})"
    );
    Ok(report)
}
