use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use crate::runtime::views::Reply;
use mcbtodo_platform::local_transport::UnixSocketConnection;
use mcbtodo_ports::transport::{LocalConnection, LocalPeer};
use mcbtodo_protocol::{ErrorCode, ProtocolError, Request, Response, wire};

use crate::workspace_service::QueryCache;

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(1);

/// One accepted connection. The I/O thread wakes the scheduler after reading a
/// complete request and closes the wake stream when the connection is finished.
pub(super) struct Connection {
    wake: UnixStream,
    request: Receiver<Request>,
    reply: Responder,
    cancelled: Arc<AtomicBool>,
}

pub(super) enum ConnectionEvent {
    Request(Request),
    Finished,
}

impl Connection {
    pub fn start(socket: UnixStream, query_cache: Arc<QueryCache>) -> io::Result<Self> {
        let read_deadline = Instant::now() + TRANSFER_TIMEOUT;
        let (wake, notifier) = UnixStream::pair()?;
        let (send_request, request) = mpsc::sync_channel(1);
        let (reply, receive_reply) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&cancelled);
        thread::Builder::new()
            .name("mcbtodo-ipc".into())
            .spawn(move || {
                exchange(
                    socket,
                    notifier,
                    send_request,
                    receive_reply,
                    read_deadline,
                    &cancel,
                    &query_cache,
                );
            })?;
        Ok(Self {
            wake,
            request,
            reply: Responder(reply),
            cancelled,
        })
    }

    pub fn wake(&self) -> &UnixStream {
        &self.wake
    }

    /// Called only after poll reports that the wake stream is readable or closed.
    pub fn event(&mut self) -> io::Result<ConnectionEvent> {
        loop {
            match self.wake.read(&mut [0]) {
                Ok(0) => return Ok(ConnectionEvent::Finished),
                Ok(_) => {
                    return self
                        .request
                        .try_recv()
                        .map(ConnectionEvent::Request)
                        .map_err(|error| {
                            io::Error::other(format!("missing prepared IPC request: {error}"))
                        });
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn responder(&self) -> Responder {
        self.reply.clone()
    }
}

#[derive(Clone)]
pub(super) struct Responder(SyncSender<Reply>);
impl Responder {
    #[cfg(all(test, feature = "meros-graph"))]
    pub(super) fn channel() -> (Self, Receiver<Reply>) {
        let (tx, rx) = mpsc::sync_channel(1);
        (Self(tx), rx)
    }
    pub fn send(self, reply: Reply) {
        let _ = self.0.try_send(reply);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

fn exchange(
    socket: UnixStream,
    mut notifier: UnixStream,
    send_request: SyncSender<Request>,
    receive_reply: Receiver<Reply>,
    read_deadline: Instant,
    cancelled: &AtomicBool,
    query_cache: &QueryCache,
) {
    let mut stream = match UnixSocketConnection::from_accepted(socket, read_deadline, cancelled) {
        Ok(stream) if stream.peer() == LocalPeer::SameUser => stream,
        Ok(_) => return,
        Err(error) => {
            eprintln!("mcbtodo-daemon: preparing local connection: {error}");
            return;
        }
    };
    let mut stream_calendar = false;
    let response = match wire::read::<Request>(&mut stream) {
        // Keep query evaluation and cold snapshot loads on the bounded
        // connection lane, outside the timer/workflow scheduler.
        Ok(Request::QueryWorkItems {
            timezone,
            as_of,
            preset,
            query_json,
        }) => super::query_work_items(
            query_cache,
            &timezone,
            as_of,
            preset.as_deref(),
            query_json.as_deref(),
        ),
        Ok(request @ (Request::Calendar { .. } | Request::CalendarStream { .. })) => {
            stream_calendar = matches!(request, Request::CalendarStream { .. });
            let (Request::Calendar {
                start,
                through,
                timezone,
            }
            | Request::CalendarStream {
                start,
                through,
                timezone,
            }) = request
            else {
                unreachable!()
            };
            super::query_calendar(query_cache, start, through, &timezone)
        }
        Ok(Request::WorkItemEvidence { item_id }) => {
            super::query_work_item_evidence(query_cache, item_id)
        }
        Ok(Request::WorkItemHistory { item_id }) => {
            super::query_work_item_history(query_cache, item_id)
        }
        Ok(Request::Outline { timezone }) => super::query_outline(query_cache, &timezone),
        Ok(request) => {
            if send_request.try_send(request).is_err() || notifier.write_all(&[1]).is_err() {
                return;
            }
            let Ok(response) = receive_reply.recv() else {
                return;
            };
            match response {
                Reply::One(response) => response,
                #[cfg(feature = "meros-graph")]
                Reply::Shared(frames) => {
                    let Ok(bytes) = frames.bytes() else {
                        let _ = wire::write(
                            &mut stream,
                            &Response::Error {
                                code: ErrorCode::Internal,
                                message: "could not encode Vault views".into(),
                            },
                        );
                        return;
                    };
                    stream.set_deadline(Instant::now() + TRANSFER_TIMEOUT);
                    if let Err(err) = stream.write_all(bytes) {
                        eprintln!("mcbtodo-daemon: sending shared response: {err}");
                    }
                    return;
                }
            }
        }
        Err(ProtocolError::Io(_)) => return,
        Err(error) => Response::Error {
            code: if matches!(error, ProtocolError::UnsupportedVersion(_)) {
                ErrorCode::UnsupportedVersion
            } else {
                ErrorCode::InvalidRequest
            },
            message: error.to_string(),
        },
    };
    stream.set_deadline(Instant::now() + TRANSFER_TIMEOUT);
    let result = match response {
        evidence @ Response::WorkItemEvidence(_) => wire::write_reply(&mut stream, evidence),
        Response::Daily(page) => wire::write_daily(&mut stream, page),
        edited @ (Response::Edited(_) | Response::Planning(_)) => wire::write_reply(&mut stream,edited),
        Response::Done(receipt) => wire::write_done(&mut stream, receipt),
        Response::DoneBatch(receipt) => wire::write_done_batch(&mut stream, receipt),
        Response::Outline { items, .. } => wire::write_outline(&mut stream, items),
        Response::Inbox { items, .. } => wire::write_inbox(&mut stream, items),
        Response::WorkUnitGraph { items, .. } => wire::write_work_unit_graph(&mut stream, items),
        Response::Views { base, version, rows, .. } => wire::write_views(&mut stream, base, version, rows),
        Response::WorkItemHistory { item_id, items, .. } => {
            wire::write_work_item_history(&mut stream, item_id, items)
        }
        Response::Calendar { items } if stream_calendar => wire::write_calendar(&mut stream, items),
        // The encoder checks size before writing any bytes.
        response @ (Response::Calendar { .. } | Response::WorkUnitDependencyPreview(_)) => match wire::write(&mut stream, &response) {
            Err(ProtocolError::FrameSize(_)) => wire::write(
                &mut stream,
                &Response::Error {
                    code: ErrorCode::InvalidRequest,
                    message: match response {
                        Response::Calendar { .. } => "calendar result exceeds the IPC size limit; try a smaller date range",
                        _ => "dependency preview exceeds the IPC size limit",
                    }.into(),
                },
            ),
            result => result,
        },
        response => wire::write(&mut stream, &response),
    };
    if let Err(error) = result {
        eprintln!("mcbtodo-daemon: sending response: {error}");
    }
}

#[test]
fn views_response_can_span_frames_on_a_single_connection() -> anyhow::Result<()> {
    use chrono::NaiveDate;
    use mcbtodo_domain::{
        CalendarItem, CalendarKind, Id, Occurrence,
        time::{DateSpan, Deadline},
    };
    use mcbtodo_protocol::{ViewCache, ViewRow};

    let (server, mut client) = UnixStream::pair()?;
    let home = tempfile::tempdir()?;
    let paths = mcbtodo_platform::WorkspacePaths::from_home(home.path().to_owned());
    let workspace = crate::workspace_service::WorkspaceService::open(paths);
    let mut connection = Connection::start(server, workspace.query_cache())?;
    let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
    let mut cache = ViewCache::default();
    let request = cache.request("UTC", DateSpan::new(day, day)?);
    wire::write(&mut client, &request)?;
    assert!(matches!(connection.event()?, ConnectionEvent::Request(r) if r == request));
    let entry = |id| {
        ViewRow::Calendar(CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(id),
            title: "a".repeat(36_000),
            busy: false,
            kind: CalendarKind::Deadline,
            occurrence: Occurrence::Deadline(Deadline::Date { value: day }),
        })
    };
    connection.responder().send(Reply::One(Response::Views {
        base: None,
        version: Id::from_u128(10),
        rows: vec![ViewRow::CalendarClear, entry(1), entry(2)],
        more: false,
    }));
    cache.apply(&request, wire::read_views(&mut client)?)?;
    assert_eq!(cache.calendar().len(), 2);
    assert_eq!(cache.calendar()[1].id, Id::from_u128(2));
    assert!(matches!(connection.event()?, ConnectionEvent::Finished));
    Ok(())
}
