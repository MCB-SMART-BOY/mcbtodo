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
fn request_with(
    transport: &dyn LocalTransport,
    socket_path: &Path,
    command: Request,
    cancelled: &dyn Cancellation,
) -> Result<Response, ProtocolError> {
    let timeout = if matches!(
        command,
        Request::DoneBatch { .. } | Request::Planning { .. }
    ) {
        60
    } else {
        3
    };
    exchange(
        transport,
        socket_path,
        command,
        Instant::now() + Duration::from_secs(timeout),
        cancelled,
    )
}

#[cfg(target_os = "linux")]
fn exchange(
    transport: &dyn LocalTransport,
    socket_path: &Path,
    command: Request,
    deadline: Instant,
    cancelled: &dyn Cancellation,
) -> Result<Response, ProtocolError> {
    let mut stream = transport.connect(socket_path, deadline, cancelled)?;
    if stream.peer() != LocalPeer::SameUser {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "Daemon peer must run as the calling user",
        )
        .into());
    }
    if let Request::Planning { action } = &command {
        use mcbtodo_domain::planning::PlanRequest;
        if matches!(
            action,
            PlanRequest::Show { .. } | PlanRequest::List | PlanRequest::Workbench { .. }
        ) {
            crate::wire::write(&mut stream, &command)?;
            return crate::wire::read_reply(&mut stream);
        }
        return crate::wire::request_write(&mut stream, &command);
    }
    if matches!(
        command,
        Request::Edit {
            edit: crate::Edit::Schedule { preview: true, .. } | crate::Edit::PreviewUndo { .. }
        }
    ) {
        crate::wire::write(&mut stream, &command)?;
        return crate::wire::read_reply(&mut stream);
    }
    if matches!(
        command,
        Request::Edit { .. } | Request::Done { .. } | Request::DoneBatch { .. }
    ) {
        return crate::wire::request_write(&mut stream, &command);
    }
    crate::wire::write(&mut stream, &command)?;
    if matches!(
        command,
        Request::Daily { .. } | Request::WorkItemEvidence { .. }
    ) {
        return crate::wire::read_reply(&mut stream);
    }
    if matches!(command, Request::Views { .. }) {
        return crate::wire::read_views(&mut stream);
    }
    let response = crate::wire::read(&mut stream)?;
    match command {
        // Version 1 daemons predating CalendarStream reject it during
        // decoding. Retry the legacy read only on that initial response.
        Request::CalendarStream {
            start,
            through,
            timezone,
        } if matches!(
            &response,
            Response::Error { code: crate::ErrorCode::InvalidRequest, message }
                if message.starts_with("IPC JSON error: unknown variant `calendar_stream`,")
        ) =>
        {
            drop(stream);
            exchange(
                transport,
                socket_path,
                Request::Calendar {
                    start,
                    through,
                    timezone,
                },
                deadline,
                cancelled,
            )
        }
        Request::CalendarStream { .. } => read_calendar(response, &mut stream),
        Request::Outline { .. } => read_outline(response, &mut stream),
        Request::WorkItemHistory { item_id } => {
            read_work_item_history(response, &mut stream, item_id)
        }
        Request::Inbox => read_rows(
            response,
            &mut stream,
            |response| match response {
                Response::Inbox { items, more } => Some((std::mem::take(items), *more)),
                _ => None,
            },
            |items| Response::Inbox { items, more: false },
        ),
        Request::WorkUnitGraph { .. } => read_rows(
            response,
            &mut stream,
            |response| match response {
                Response::WorkUnitGraph { items, more } => Some((std::mem::take(items), *more)),
                _ => None,
            },
            |items| Response::WorkUnitGraph { items, more: false },
        ),
        _ => Ok(response),
    }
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
