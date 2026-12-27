//! Length-prefixed JSON frames for the local protocol.

mod done;
#[cfg(target_os = "linux")]
pub(crate) use done::request_write;
pub use done::{write_done, write_done_batch};

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use thiserror::Error;
use uuid::Uuid;

use mcbtodo_domain::{
    CalendarItem, Id, InboxSummary, OutlineItem, WorkItemCompletion, WorkUnitGraphNode,
};

use crate::{DailyPage, ErrorCode, Response, ViewRow};

/// Workspace contract shared by local host commands and IPC on every platform.
/// Bump for incompatible changes to either interface, independently of package releases.
pub const PROTOCOL_VERSION: u16 = 13;
/// Mandatory workspace semantics, independent of release numbers. Parallel
/// previews must use distinct profiles even if they pick the same generation.
/// A single supported profile is required on requests AND replies. No downgrade.
pub const WORKSPACE_CONTRACT: &str = "segments-v2.plan-set-v2.vault-v1.errors-v1";
pub const MAX_FRAME_BYTES: u32 = 64 * 1024;
/// Encoded Markdown reply limit. SQLite exchanges have their own bounded contract.
pub const MAX_REPLY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("workspace write outcome unknown")]
    WorkspaceUnknown {
        effect: mcbtodo_domain::workspace::service::OperationEffect,
        #[source]
        source: Box<ProtocolError>,
    },
    #[error("write outcome unknown: {0}")]
    OutcomeUnknown(String),
    #[error("IPC I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("IPC JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid IPC frame size: {0} bytes")]
    FrameSize(u64),
    #[error("unsupported IPC protocol version: {0} (expected {PROTOCOL_VERSION})")]
    UnsupportedVersion(u16),
    #[error("unsupported IPC workspace contract (expected {WORKSPACE_CONTRACT})")]
    UnsupportedContract,
    #[error(
        "missing workspace credential for the running mcbtodo service. Check that the service and client use the same installation (systemctl --user cat mcbtodo-daemon.service)"
    )]
    MissingDaemonCredential,
    #[error("invalid IPC views response: {0}")]
    InvalidViews(&'static str),
    #[error("workspace: {0}")]
    Workspace(String),
    #[error(transparent)]
    WorkspaceFailure(#[from] crate::workspace::Failure),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a, T> {
    protocol_version: u16,
    // Older frames have no profile. Diagnose their generation first.
    #[serde(borrow)]
    workspace_contract: Option<&'a str>,
    body: T,
}

pub fn read<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T, ProtocolError> {
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header);
    if size == 0 || size > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameSize(size.into()));
    }
    let mut data = vec![0; size as usize];
    reader.read_exact(&mut data)?;
    decode(&data)
}

fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T, ProtocolError> {
    let frame: Envelope<'_, &RawValue> = serde_json::from_slice(data)?;
    if frame.protocol_version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(frame.protocol_version));
    }
    if frame.workspace_contract != Some(WORKSPACE_CONTRACT) {
        return Err(ProtocolError::UnsupportedContract);
    }
    Ok(serde_json::from_str(frame.body.get())?)
}

/// Reject a different generation without sending any application data.
/// IPC 9, 10 and the Vault preview reject unknown envelope fields *before* comparing versions. This
/// header-only diagnostic lets them report the version mismatch. The current
/// reader rejects it too (no contract). Never used for a dispatched request.
pub fn reject_version(writer: &mut impl Write) -> Result<(), ProtocolError> {
    let hint = serde_json::json!({"protocol_version": PROTOCOL_VERSION, "body": null});
    send_parts(writer, &serde_json::to_vec(&hint)?)
}

pub fn write<T: Serialize>(writer: &mut impl Write, body: &T) -> Result<(), ProtocolError> {
    write_parts(writer, body, MAX_FRAME_BYTES as usize)
}

// High bit means another piece of this exact JSON envelope follows.
// Only opted-in readers accept continuations. Ordinary messages
// keep the single-frame limit, including before I/O.
const MORE: u32 = 1 << 31;

pub fn write_reply(writer: &mut impl Write, body: Response) -> Result<(), ProtocolError> {
    write_parts(writer, &body, MAX_REPLY_BYTES)
}

// Reject a large snapshot during encoding. No partial envelope may reach
// the socket before deciding whether the response fits.
pub(crate) struct Buffer {
    pub(crate) bytes: Vec<u8>,
    limit: usize,
}

impl Buffer {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(128.min(limit)),
            limit,
        }
    }
}

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn write_parts(
    writer: &mut impl Write,
    body: &impl Serialize,
    limit: usize,
) -> Result<(), ProtocolError> {
    let data = encode(body, limit)?;
    send_parts(writer, &data)
}

fn encode(body: &impl Serialize, limit: usize) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Buffer::new(limit);
    let envelope = Envelope {
        protocol_version: PROTOCOL_VERSION,
        workspace_contract: Some(WORKSPACE_CONTRACT),
        body,
    };
    match serde_json::to_writer(&mut out, &envelope) {
        Err(e) if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => {
            return Err(ProtocolError::FrameSize((limit as u64).saturating_add(1)));
        }
        other => other?,
    }
    Ok(out.bytes)
}

fn send_parts(writer: &mut impl Write, data: &[u8]) -> Result<(), ProtocolError> {
    let mut pieces = data.chunks(MAX_FRAME_BYTES as usize).peekable();
    while let Some(piece) = pieces.next() {
        let header = piece.len() as u32 | if pieces.peek().is_some() { MORE } else { 0 };
        writer.write_all(&header.to_be_bytes())?;
        writer.write_all(piece)?;
    }
    writer.flush()?;
    Ok(())
}

/// Decode only complete envelopes. A short read, invalid continuation or
/// wrong version invalidates the entire response.
pub fn read_reply(reader: &mut impl Read) -> Result<Response, ProtocolError> {
    read_parts(reader, MAX_REPLY_BYTES)
}

pub(crate) fn read_parts<T: DeserializeOwned>(
    reader: &mut impl Read,
    limit: usize,
) -> Result<T, ProtocolError> {
    let mut data = Vec::new();
    loop {
        let mut header = [0; 4];
        reader.read_exact(&mut header)?;
        let word = u32::from_be_bytes(header);
        let size = word & !MORE;
        if size == 0 || size > MAX_FRAME_BYTES || (word & MORE != 0 && size != MAX_FRAME_BYTES) {
            return Err(ProtocolError::FrameSize(size.into()));
        }
        let start = data.len();
        // A continuation promises at least one more payload byte.
        let needed = size as usize + usize::from(word & MORE != 0);
        if needed > limit - start {
            return Err(ProtocolError::FrameSize(start as u64 + needed as u64));
        }
        data.resize(start + size as usize, 0);
        reader.read_exact(&mut data[start..])?;
        if word & MORE == 0 {
            break;
        }
    }
    // Inspect the version before interpreting an older peer's result type.
    decode(&data)
}

/// Transport fragmentation never changes a business cursor.
pub fn write_daily(writer: &mut impl Write, page: Box<DailyPage>) -> Result<(), ProtocolError> {
    write_reply(writer, Response::Daily(page))
}

pub fn write_outline(
    writer: &mut impl Write,
    items: Vec<OutlineItem>,
) -> Result<(), ProtocolError> {
    write_rows(writer, items, |items, more| Response::Outline {
        items,
        more,
    })
}

pub fn write_calendar(
    writer: &mut impl Write,
    items: Vec<CalendarItem>,
) -> Result<(), ProtocolError> {
    write_rows(writer, items, |items, more| Response::CalendarChunk {
        items,
        more,
    })
}

pub fn write_inbox(writer: &mut impl Write, items: Vec<InboxSummary>) -> Result<(), ProtocolError> {
    write_rows(writer, items, |items, more| Response::Inbox { items, more })
}

pub fn write_work_unit_graph(
    writer: &mut impl Write,
    items: Vec<WorkUnitGraphNode>,
) -> Result<(), ProtocolError> {
    write_rows(writer, items, |items, more| Response::WorkUnitGraph {
        items,
        more,
    })
}

pub fn write_views(
    writer: &mut impl Write,
    base: Option<Uuid>,
    version: Uuid,
    rows: Vec<ViewRow>,
) -> Result<(), ProtocolError> {
    let frame = |rows, more| Response::Views {
        base,
        version,
        rows,
        more,
    };
    write_pages(
        writer,
        rows,
        frame,
        |row| matches!(row, ViewRow::Graph { .. } | ViewRow::GraphInsert { .. }),
        MAX_REPLY_BYTES,
    )
}

/// Assemble one reply. An error frame supersedes all preceding pages.
pub fn read_views(reader: &mut impl Read) -> Result<Response, ProtocolError> {
    read_pages(reader, MAX_REPLY_BYTES, assemble_views)
}

// Count headers as well as payloads across the entire exchange. Distinguish
// an exhausted byte allowance from a peer that disconnected mid-transfer.
pub(crate) fn read_pages<'a, T, R: Read>(
    reader: &'a mut R,
    limit: usize,
    parse: impl FnOnce(&mut io::Take<&'a mut R>) -> Result<T, ProtocolError>,
) -> Result<T, ProtocolError> {
    let mut input = reader.take(limit as u64);
    match parse(&mut input) {
        Err(ProtocolError::Io(e))
            if e.kind() == io::ErrorKind::UnexpectedEof && input.limit() == 0 =>
        {
            Err(ProtocolError::FrameSize((limit as u64).saturating_add(1)))
        }
        other => other,
    }
}

fn assemble_views(reader: &mut impl Read) -> Result<Response, ProtocolError> {
    let mut expected = None;
    let mut rows = Vec::new();
    loop {
        match read_reply(reader)? {
            error @ Response::Error { .. } => return Ok(error),
            Response::Views {
                base,
                version,
                rows: page,
                more,
            } => {
                if expected.is_some_and(|pair| pair != (base, version)) {
                    return Err(ProtocolError::InvalidViews(
                        "version changed between frames",
                    ));
                }
                if page.is_empty() && (more || expected.is_some()) {
                    return Err(ProtocolError::InvalidViews("empty continuation frame"));
                }
                if expected.is_none() {
                    rows = page;
                } else {
                    rows.extend(page);
                }
                if !more {
                    return Ok(Response::Views {
                        base,
                        version,
                        rows,
                        more,
                    });
                }
                expected = Some((base, version));
            }
            _ => return Err(ProtocolError::InvalidViews("unexpected frame type")),
        }
    }
}

fn oversized(writer: &mut impl Write) -> Result<(), ProtocolError> {
    write(
        writer,
        &Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "a result row exceeds the IPC size limit".into(),
        },
    )
}

pub fn write_work_item_history(
    writer: &mut impl Write,
    item_id: Id,
    items: Vec<WorkItemCompletion>,
) -> Result<(), ProtocolError> {
    write_rows(writer, items, |items, more| Response::WorkItemHistory {
        item_id,
        items,
        more,
    })
}

/// Write one complete result as ordered frames. The reader only publishes
/// the rows after receiving the final frame.
fn write_rows<T: Serialize>(
    writer: &mut impl Write,
    items: Vec<T>,
    make_response: impl Fn(Vec<T>, bool) -> Response,
) -> Result<(), ProtocolError> {
    write_pages(writer, items, make_response, |_| false, MAX_REPLY_BYTES)
}

fn write_pages<T: Serialize>(
    writer: &mut impl Write,
    items: Vec<T>,
    frame: impl Fn(Vec<T>, bool) -> Response,
    can_fragment: impl Fn(&T) -> bool,
    mut remaining: usize,
) -> Result<(), ProtocolError> {
    let max = MAX_FRAME_BYTES as usize;
    // The final page (more=false) has the longer envelope. Measure the
    // actual variant including its optional base, version or item ID.
    let budget = max - encode(&frame(Vec::new(), false), max)?.len();
    let mut send = |rows, more, fragmented| -> Result<(), ProtocolError> {
        let limit = if fragmented {
            remaining
        } else {
            remaining.min(max)
        };
        let data = encode(&frame(rows, more), limit)?;
        let size = data.len() + data.len().div_ceil(max) * size_of::<u32>();
        remaining = remaining
            .checked_sub(size)
            .ok_or(ProtocolError::FrameSize(size as u64))?;
        send_parts(writer, &data)
    };
    let mut pending = Vec::new();
    let mut bytes = 0;
    let count = items.len();
    for (i, item) in items.into_iter().enumerate() {
        // Only measure up to a single frame, even for large adjacency lists.
        let mut row = Buffer::new(budget);
        let len = match serde_json::to_writer(&mut row, &item) {
            Ok(()) => row.bytes.len(),
            Err(e) if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => budget + 1,
            Err(e) => return Err(e.into()),
        };
        if !pending.is_empty() && bytes + 1 + len > budget {
            send(std::mem::take(&mut pending), true, false)?;
            bytes = 0;
        }
        if len > budget {
            if !can_fragment(&item) {
                return oversized(writer);
            }
            let more = i + 1 < count;
            send(vec![item], more, true)?;
            if !more {
                return Ok(());
            }
        } else {
            bytes += usize::from(!pending.is_empty()) + len;
            pending.push(item);
        }
    }
    send(pending, false, false)
}

#[cfg(test)]
mod reply_limits {
    use super::*;

    #[test]
    fn budget_cannot_end_on_a_continuation() {
        let mut input = (MAX_FRAME_BYTES | MORE).to_be_bytes().to_vec();
        input.extend(vec![b' '; MAX_FRAME_BYTES as usize]);
        let mut src = input.as_slice();
        assert!(matches!(
            read_parts::<Response>(&mut src, MAX_FRAME_BYTES as usize),
            Err(ProtocolError::FrameSize(_))
        ));
        assert_eq!(src.len(), MAX_FRAME_BYTES as usize);
    }

    #[test]
    fn ordinary_writes_stop_during_encoding_before_touching_the_stream() {
        let mut bytes = Vec::new();
        let body = "x".repeat(MAX_FRAME_BYTES as usize * 2);
        assert!(
            matches!(write(&mut bytes, &body), Err(ProtocolError::FrameSize(n)) if n == u64::from(MAX_FRAME_BYTES)+1)
        );
        assert!(bytes.is_empty());
    }

    #[test]
    fn a_single_budget_covers_the_entire_view_including_each_header() -> Result<(), ProtocolError> {
        let frame = |rows, more| Response::Views {
            base: Some(Uuid::nil()),
            version: Uuid::max(),
            rows,
            more,
        };
        let mut bytes = vec![];
        for more in [true, false] {
            write(&mut bytes, &frame(vec![ViewRow::CalendarClear], more))?;
        }
        let total = bytes.len();
        assert_eq!(
            read_pages(&mut bytes.as_slice(), total, assemble_views)?,
            frame(vec![ViewRow::CalendarClear; 2], false)
        );
        assert!(matches!(
            read_pages(&mut bytes.as_slice(), total - 1, assemble_views),
            Err(ProtocolError::FrameSize(_))
        ));
        assert!(matches!(
            read_pages(&mut &bytes[..total - 1], total, assemble_views),
            Err(ProtocolError::Io(_))
        ));
        let mut out = vec![];
        let first = frame(vec![ViewRow::CalendarClear], false);
        write(&mut out, &first)?;
        let len = out.len();
        out.clear();
        assert!(matches!(
            write_pages(
                &mut out,
                vec![ViewRow::CalendarClear],
                frame,
                |_| false,
                len - 1
            ),
            Err(ProtocolError::FrameSize(_))
        ));
        assert!(out.is_empty());
        Ok(())
    }
}
