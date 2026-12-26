use std::{path::Path, sync::atomic::AtomicBool};

use crate::{ProtocolError, Request, Response};

#[cfg(target_os = "linux")]
use std::{
    io::{Error, ErrorKind, Read},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use mcbtodo_platform::local_transport::UnixSocketTransport;
#[cfg(target_os = "linux")]
use mcbtodo_ports::{
    Cancellation,
    transport::{LocalPeer, LocalTransport},
};

/// Sends one request to `socket_path` and receives its complete typed response.
/// Remote errors arrive as [`Response::Error`]. Connection and framing errors
/// are returned as [`ProtocolError`]. On Linux the peer must run as the
/// calling user. The exchange has a three-second deadline, extended to
/// one minute for planning requests and completion batches that may synchronize many files.
///
/// ```no_run
/// use mcbtodo_protocol::{Request, Response, request};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// match request("/path/to/state/mcbtodo-daemon.sock", Request::Status)? {
///     Response::Status(status) => println!("{:?}", status.state),
///     Response::Error { code, message } => eprintln!("{code:?}: {message}"),
///     _ => unreachable!("expected a timer response"),
/// }
/// # Ok(())
/// # }
/// ```
pub fn request(socket_path: impl AsRef<Path>, command: Request) -> Result<Response, ProtocolError> {
    let cancelled = AtomicBool::new(false);
    request_cancellable(socket_path, command, &cancelled)
}

/// Sends one request to `socket_path`, aborting I/O when `cancelled` becomes true.
/// This socket transport is Linux-only. On other platforms it returns
/// [`std::io::ErrorKind::Unsupported`]. SQLite workspaces use [`crate::workspace`].
pub fn request_cancellable(
    socket_path: impl AsRef<Path>,
    command: Request,
    cancelled: &AtomicBool,
) -> Result<Response, ProtocolError> {
    #[cfg(target_os = "linux")]
    {
        request_with(
            &UnixSocketTransport,
            socket_path.as_ref(),
            command,
            cancelled,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (socket_path, command, cancelled);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "mcbtodo Daemon transport requires Linux",
        )
        .into())
    }
}

#[cfg(target_os = "linux")]
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(target_os = "linux")]
const BATCH_TIMEOUT: Duration = Duration::from_secs(60);

/// Receipt writes must report a lost reply as an unknown outcome. Other
/// requests use the framing selected by the daemon for their response.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum Exchange {
    Receipt,
    Reply,
    Views,
    Frames(Frames),
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum Frames {
    Single,
    Calendar,
    Outline,
    History(uuid::Uuid),
    Inbox,
    WorkUnitGraph,
}

#[cfg(target_os = "linux")]
fn route(command: &Request) -> (Duration, Exchange) {
    use crate::Edit;
    use mcbtodo_domain::planning::PlanRequest;

    // Keep request deadlines and framing together. Adding an operation
    // requires an explicit choice here, including inside Planning and Edit.
    let frames = match command {
        Request::Planning { action } => {
            let exchange = match action {
                PlanRequest::Show { .. } | PlanRequest::List | PlanRequest::Workbench { .. } => {
                    Exchange::Reply
                }
                PlanRequest::Draft { .. }
                | PlanRequest::DraftFromNotes { .. }
                | PlanRequest::Revise { .. }
                | PlanRequest::Apply { .. }
                | PlanRequest::Undo { .. } => Exchange::Receipt,
            };
            return (BATCH_TIMEOUT, exchange);
        }
        Request::Edit { edit } => {
            let exchange = match edit {
                Edit::Schedule { preview: true, .. } | Edit::PreviewUndo { .. } => Exchange::Reply,
                Edit::Schedule { preview: false, .. }
                | Edit::Create { .. }
                | Edit::Add { .. }
                | Edit::Capture { .. }
                | Edit::File { .. }
                | Edit::Rename { .. }
                | Edit::Unschedule { .. }
                | Edit::Reopen { .. }
                | Edit::Undo { .. }
                | Edit::Dependency { .. }
                | Edit::Due { .. } => Exchange::Receipt,
            };
            return (REQUEST_TIMEOUT, exchange);
        }
        Request::DoneBatch { .. } => return (BATCH_TIMEOUT, Exchange::Receipt),
        Request::Done { .. } => return (REQUEST_TIMEOUT, Exchange::Receipt),
        Request::Daily { .. } | Request::WorkItemEvidence { .. } => {
            return (REQUEST_TIMEOUT, Exchange::Reply);
        }
        Request::Views { .. } => return (REQUEST_TIMEOUT, Exchange::Views),
        Request::CalendarStream { .. } => Frames::Calendar,
        Request::Outline { .. } => Frames::Outline,
        Request::WorkItemHistory { item_id } => Frames::History(*item_id),
        Request::Inbox => Frames::Inbox,
        Request::WorkUnitGraph { .. } => Frames::WorkUnitGraph,
        Request::Status
        | Request::VaultWatch
        | Request::Start { .. }
        | Request::Pause
        | Request::Stop
        | Request::FocusReport { .. }
        | Request::Calendar { .. }
        | Request::QueryWorkItems { .. }
        | Request::DocumentSource { .. }
        | Request::DeadlineContext { .. }
        | Request::SetDeadline { .. }
        | Request::PreviewWorkUnitDependencyChange { .. }
        | Request::SetWorkUnitDependencies { .. }
        | Request::TriageInbox { .. }
        | Request::ListNotifications { .. }
        | Request::ListReminderNotifications { .. }
        | Request::CaptureTask { .. }
        | Request::CreateWorkItem { .. }
        | Request::CreateScopedWorkItem { .. }
        | Request::SetWorkItemStatus { .. }
        | Request::EditWorkItemPlanning { .. }
        | Request::PatchWorkItem { .. }
        | Request::EditWorkItemDependency { .. }
        | Request::PreviewWorkItemBatch { .. }
        | Request::CommitWorkItemBatch { .. }
        | Request::CreateAllDayEvent { .. }
        | Request::CreatePlannedProject { .. }
        | Request::CreateReminder { .. }
        | Request::CreateTimeBlock { .. }
        | Request::Workflow(_) => Frames::Single,
    };
    (REQUEST_TIMEOUT, Exchange::Frames(frames))
}

#[cfg(target_os = "linux")]
fn request_with(
    transport: &dyn LocalTransport,
    socket_path: &Path,
    command: Request,
    cancelled: &dyn Cancellation,
) -> Result<Response, ProtocolError> {
    let (timeout, exchange) = route(&command);
    let deadline = Instant::now() + timeout;
    let mut stream = connect(transport, socket_path, deadline, cancelled)?;
    match exchange {
        Exchange::Receipt => crate::wire::request_write(&mut stream, &command),
        Exchange::Reply => {
            crate::wire::write(&mut stream, &command)?;
            crate::wire::read_reply(&mut stream)
        }
        Exchange::Views => {
            crate::wire::write(&mut stream, &command)?;
            crate::wire::read_views(&mut stream)
        }
        Exchange::Frames(frames) => {
            crate::wire::write(&mut stream, &command)?;
            read_frames(frames, &mut stream, crate::wire::MAX_REPLY_BYTES)
        }
    }
}

#[cfg(target_os = "linux")]
fn read_frames(
    frames: Frames,
    stream: &mut impl Read,
    limit: usize,
) -> Result<Response, ProtocolError> {
    // Every page, including the first four-byte header, spends the same budget.
    crate::wire::read_pages(stream, limit, |stream| {
        let response = crate::wire::read(stream)?;
        match frames {
            Frames::Single => Ok(response),
            Frames::Calendar => read_calendar(response, stream),
            Frames::Outline => read_outline(response, stream),
            Frames::History(item_id) => read_work_item_history(response, stream, item_id),
            Frames::Inbox => read_rows(
                response,
                stream,
                |response| match response {
                    Response::Inbox { items, more } => Some((std::mem::take(items), *more)),
                    _ => None,
                },
                |items| Response::Inbox { items, more: false },
            ),
            Frames::WorkUnitGraph => read_rows(
                response,
                stream,
                |response| match response {
                    Response::WorkUnitGraph { items, more } => Some((std::mem::take(items), *more)),
                    _ => None,
                },
                |items| Response::WorkUnitGraph { items, more: false },
            ),
        }
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn connect<'a>(
    transport: &dyn LocalTransport,
    socket: &Path,
    deadline: Instant,
    cancelled: &'a dyn Cancellation,
) -> std::io::Result<Box<dyn mcbtodo_ports::transport::LocalConnection + 'a>> {
    let stream = transport.connect(socket, deadline, cancelled)?;
    if stream.peer() != LocalPeer::SameUser {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "Daemon peer must run as the calling user",
        ));
    }
    Ok(stream)
}

#[cfg(target_os = "linux")]
fn read_work_item_history(
    response: Response,
    stream: &mut impl Read,
    item_id: uuid::Uuid,
) -> Result<Response, ProtocolError> {
    read_rows(
        response,
        stream,
        |response| match response {
            Response::WorkItemHistory {
                item_id: received,
                items,
                more,
            } if *received == item_id => Some((std::mem::take(items), *more)),
            _ => None,
        },
        |items| Response::WorkItemHistory {
            item_id,
            items,
            more: false,
        },
    )
}

#[cfg(target_os = "linux")]
fn read_calendar(response: Response, stream: &mut impl Read) -> Result<Response, ProtocolError> {
    read_rows(
        response,
        stream,
        |response| match response {
            Response::CalendarChunk { items, more } => Some((std::mem::take(items), *more)),
            _ => None,
        },
        |items| Response::Calendar { items },
    )
}

#[cfg(target_os = "linux")]
fn read_outline(response: Response, stream: &mut impl Read) -> Result<Response, ProtocolError> {
    read_rows(
        response,
        stream,
        |response| match response {
            Response::Outline { items, more } => Some((std::mem::take(items), *more)),
            _ => None,
        },
        |items| Response::Outline { items, more: false },
    )
}

#[cfg(target_os = "linux")]
fn read_rows<T>(
    mut response: Response,
    stream: &mut impl Read,
    page: impl Fn(&mut Response) -> Option<(Vec<T>, bool)>,
    complete: impl FnOnce(Vec<T>) -> Response,
) -> Result<Response, ProtocolError> {
    let mut items = Vec::new();
    loop {
        if matches!(response, Response::Error { .. }) {
            return Ok(response);
        }
        let (rows, more) = page(&mut response)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "unexpected result page"))?;
        if more && rows.is_empty() {
            return Err(Error::new(ErrorKind::InvalidData, "empty continuation page").into());
        }
        items.extend(rows);
        if !more {
            return Ok(complete(items));
        }
        response = crate::wire::read(stream)?;
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::{self, Write};

    use mcbtodo_ports::{Cancellation, transport::LocalConnection};

    use super::*;

    #[test]
    fn routes_distinguish_previews_receipts_and_extended_deadlines() {
        use crate::Edit;
        use mcbtodo_domain::planning::PlanRequest;
        let short = Duration::from_secs(3);
        let long = Duration::from_secs(60);
        let id = uuid::Uuid::nil();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        for action in [
            PlanRequest::Show { id },
            PlanRequest::List,
            PlanRequest::Workbench { date },
        ] {
            assert_eq!(
                route(&Request::Planning { action }),
                (long, Exchange::Reply)
            );
        }
        for action in [
            PlanRequest::Draft {
                source: "test".into(),
                edits: vec![],
            },
            PlanRequest::Revise {
                id,
                proof: "a".into(),
                rows: vec![],
            },
            PlanRequest::Apply {
                id,
                proof: "b".into(),
            },
            PlanRequest::Undo {
                id,
                proof: "c".into(),
            },
        ] {
            assert_eq!(
                route(&Request::Planning { action }),
                (long, Exchange::Receipt)
            );
        }
        let schedule = |preview| Request::Edit {
            edit: Edit::Schedule {
                target: "task".into(),
                revision: None,
                start: "09:00".into(),
                end: "10:00".into(),
                replace: None,
                preview,
            },
        };
        let undo = Request::Edit {
            edit: Edit::PreviewUndo {
                target: "task".into(),
                revision: None,
            },
        };
        assert_eq!(route(&schedule(true)), (short, Exchange::Reply));
        assert_eq!(route(&undo), (short, Exchange::Reply));
        assert_eq!(route(&schedule(false)), (short, Exchange::Receipt));
        let done = Request::Done {
            target: "task".into(),
            revision: None,
        };
        let batch = Request::DoneBatch {
            targets: vec!["task".into()],
        };
        assert_eq!(route(&done), (short, Exchange::Receipt));
        assert_eq!(route(&batch), (long, Exchange::Receipt));
    }

    #[test]
    fn stream_routes_keep_the_wire_format_and_history_identity() {
        let id = uuid::Uuid::from_u128(3);
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let tz = || "Asia/Shanghai".to_owned();
        for (request, frames) in [
            (
                Request::Calendar {
                    start,
                    through: start,
                    timezone: tz(),
                },
                Frames::Single,
            ),
            (
                Request::CalendarStream {
                    start,
                    through: start,
                    timezone: tz(),
                },
                Frames::Calendar,
            ),
            (Request::Outline { timezone: tz() }, Frames::Outline),
            (
                Request::WorkItemHistory { item_id: id },
                Frames::History(id),
            ),
            (Request::Inbox, Frames::Inbox),
            (
                Request::WorkUnitGraph { timezone: tz() },
                Frames::WorkUnitGraph,
            ),
            (
                Request::FocusReport {
                    date: start,
                    timezone: tz(),
                },
                Frames::Single,
            ),
        ] {
            assert_eq!(route(&request), (REQUEST_TIMEOUT, Exchange::Frames(frames)));
        }
        let views = Request::Views {
            timezone: tz(),
            start,
            through: start,
            base: None,
        };
        assert_eq!(route(&views), (REQUEST_TIMEOUT, Exchange::Views));
        let daily = Request::Daily {
            query: crate::DailyQuery::Next,
            limit: 1,
            offset: 0,
            version: None,
        };
        for request in [daily, Request::WorkItemEvidence { item_id: id }] {
            assert_eq!(route(&request), (REQUEST_TIMEOUT, Exchange::Reply));
        }
    }

    #[test]
    fn page_budget_includes_first_header_and_all_following_frames() {
        let id = uuid::Uuid::nil();
        let entry = mcbtodo_domain::WorkItemCompletion {
            kind: mcbtodo_domain::WorkItemCompletionKind::Completed,
            recorded_at: chrono::DateTime::UNIX_EPOCH,
        };
        let mut bytes = Vec::new();
        for more in [true, false] {
            crate::wire::write(
                &mut bytes,
                &Response::WorkItemHistory {
                    item_id: id,
                    items: vec![entry],
                    more,
                },
            )
            .unwrap();
        }
        let size = bytes.len();
        let mut stream = bytes.as_slice();
        assert!(matches!(
            read_frames(Frames::History(id), &mut stream, size - 1),
            Err(ProtocolError::FrameSize(n)) if n == size as u64
        ));
        assert_eq!(stream.len(), 1);
        // A disconnected peer below the byte limit is a transport failure.
        assert!(matches!(
            read_frames(Frames::History(id), &mut &bytes[..size - 1], size),
            Err(ProtocolError::Io(e)) if e.kind() == ErrorKind::UnexpectedEof
        ));
        assert_eq!(
            read_frames(Frames::History(id), &mut bytes.as_slice(), size).unwrap(),
            Response::WorkItemHistory {
                item_id: id,
                items: vec![entry; 2],
                more: false
            }
        );
    }

    #[test]
    fn an_empty_page_can_only_terminate_a_stream() {
        for more in [false, true] {
            let page = Response::Inbox {
                items: vec![],
                more,
            };
            let mut bytes = Vec::new();
            crate::wire::write(&mut bytes, &page).unwrap();
            let got = read_frames(Frames::Inbox, &mut bytes.as_slice(), bytes.len());
            if more {
                assert!(
                    matches!(got, Err(ProtocolError::Io(e)) if e.kind()==ErrorKind::InvalidData)
                );
            } else {
                assert_eq!(got.unwrap(), page);
            }
        }
    }

    #[test]
    fn calendar_discards_partial_rows_on_disconnect_or_error() {
        let item = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::nil(),
            "title": "Deadline",
            "kind": "deadline",
            "busy": false,
            "occurrence": {"kind": "date", "value": "2022-06-01"},
        }))
        .unwrap();
        let first = Response::CalendarChunk {
            items: vec![item],
            more: true,
        };
        assert!(matches!(
            read_calendar(first.clone(), &mut io::empty()),
            Err(ProtocolError::Io(error)) if error.kind() == ErrorKind::UnexpectedEof
        ));
        let remote_error = Response::Error {
            code: crate::ErrorCode::InvalidRequest,
            message: "a result row exceeds the IPC size limit".into(),
        };
        let mut encoded = Vec::new();
        crate::wire::write(&mut encoded, &remote_error).unwrap();
        assert_eq!(
            read_calendar(first.clone(), &mut encoded.as_slice()).unwrap(),
            remote_error
        );
        encoded.clear();
        crate::wire::write(&mut encoded, &Response::Calendar { items: vec![] }).unwrap();
        assert!(matches!(
            read_calendar(first, &mut encoded.as_slice()),
            Err(ProtocolError::Io(error)) if error.kind() == ErrorKind::InvalidData
        ));
    }

    #[test]
    fn outline_requires_a_final_frame_before_publishing_rows() {
        let mut interrupted = io::empty();
        let first = Response::Outline {
            items: vec![mcbtodo_domain::OutlineItem {
                id: uuid::Uuid::nil(),
                depth: 0,
                title: "Project".into(),
                source_path: "projects/project/project.md".into(),
                project_id: Some(uuid::Uuid::nil()),
                task_id: None,
                blocked: false,
                revision: "revision".into(),
                work_item: None,
            }],
            more: true,
        };
        assert!(matches!(
            read_outline(first, &mut interrupted),
            Err(ProtocolError::Io(error)) if error.kind() == ErrorKind::UnexpectedEof
        ));
    }

    #[test]
    fn work_item_history_rejects_a_truncated_or_mismatched_stream() {
        let item_id = uuid::Uuid::nil();
        let first = Response::WorkItemHistory {
            item_id,
            items: vec![mcbtodo_domain::WorkItemCompletion {
                kind: mcbtodo_domain::WorkItemCompletionKind::Completed,
                recorded_at: chrono::DateTime::UNIX_EPOCH,
            }],
            more: true,
        };
        assert!(matches!(
            read_work_item_history(first.clone(), &mut io::empty(), item_id),
            Err(ProtocolError::Io(error)) if error.kind() == ErrorKind::UnexpectedEof
        ));
        let mut encoded = Vec::new();
        crate::wire::write(
            &mut encoded,
            &Response::WorkItemHistory {
                item_id: uuid::Uuid::from_u128(1),
                items: Vec::new(),
                more: false,
            },
        )
        .unwrap();
        assert!(matches!(
            read_work_item_history(first, &mut encoded.as_slice(), item_id),
            Err(ProtocolError::Io(error)) if error.kind() == ErrorKind::InvalidData
        ));
    }

    struct OtherUser;

    impl LocalTransport for OtherUser {
        fn connect<'a>(
            &self,
            _: &Path,
            _: Instant,
            _: &'a dyn Cancellation,
        ) -> io::Result<Box<dyn LocalConnection + 'a>> {
            Ok(Box::new(OtherUser))
        }
    }

    impl LocalConnection for OtherUser {
        fn peer(&self) -> LocalPeer {
            LocalPeer::DifferentUser
        }
    }

    impl Read for OtherUser {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("unauthorized peer must not receive an exchange");
        }
    }

    impl Write for OtherUser {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("unauthorized peer must not receive a request");
        }

        fn flush(&mut self) -> io::Result<()> {
            panic!("unauthorized peer must not receive a request");
        }
    }

    #[test]
    fn typed_client_rejects_different_user_before_request_io() {
        let cancelled = AtomicBool::new(false);
        let error =
            request_with(&OtherUser, Path::new("unused"), Request::Status, &cancelled).unwrap_err();
        assert!(
            matches!(error, ProtocolError::Io(cause) if cause.kind() == ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn cancellable_request_aborts_pending_reply() {
        use std::{
            os::unix::net::UnixListener,
            sync::{Arc, atomic::Ordering, mpsc},
            thread,
        };

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (accepted_tx, accepted_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _: Request = crate::wire::read(&mut stream).unwrap();
            let _ = accepted_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        });

        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let socket_copy = socket.clone();
        let client =
            thread::spawn(move || request_cancellable(&socket_copy, Request::Status, &flag));

        accepted_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let started = Instant::now();
        cancelled.store(true, Ordering::Release);
        let error = client.join().unwrap().unwrap_err();
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(matches!(error, ProtocolError::Io(_)), "{error:?}");
        let _ = release_tx.send(());
        server.join().unwrap();
    }
}
