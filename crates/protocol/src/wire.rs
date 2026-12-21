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
pub const PROTOCOL_VERSION: u16 = 4;
pub const MAX_FRAME_BYTES: u32 = 64 * 1024;
// Multi-view frames carry two UUIDs in addition to the usual envelope.
const VIEW_ROW_BUDGET: usize = MAX_FRAME_BYTES as usize - 192;

#[derive(Debug, Error)]
pub enum ProtocolError {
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
struct Envelope<T> {
    protocol_version: u16,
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
    let frame: Envelope<&RawValue> = serde_json::from_slice(&data)?;
    if frame.protocol_version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(frame.protocol_version));
    }
    Ok(serde_json::from_str(frame.body.get())?)
}

pub fn write<T: Serialize>(writer: &mut impl Write, body: &T) -> Result<(), ProtocolError> {
    let data = serde_json::to_vec(&Envelope {
        protocol_version: PROTOCOL_VERSION,
        body,
    })?;
    write_frame(writer, &data)
}

fn write_frame(writer: &mut impl Write, data: &[u8]) -> Result<(), ProtocolError> {
    let size = data.len() as u64;
    if size == 0 || size > u64::from(MAX_FRAME_BYTES) {
        return Err(ProtocolError::FrameSize(size));
    }
    writer.write_all(&(size as u32).to_be_bytes())?;
    writer.write_all(data)?;
    writer.flush()?;
    Ok(())
}

// High bit means another piece of this exact JSON envelope follows.
// Only opted-in readers accept continuations. Ordinary messages
// keep the single-frame limit, including before I/O.
const MORE: u32 = 1 << 31;

pub fn write_reply(writer: &mut impl Write, body: Response) -> Result<(), ProtocolError> {
    write_parts(writer, &body, usize::MAX)
}

// Reject a large snapshot during encoding. No partial envelope may reach
// the socket before deciding whether the response fits.
struct Buffer {
    bytes: Vec<u8>,
    limit: usize,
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
    let mut out = Buffer {
        bytes: Vec::with_capacity(128),
        limit,
    };
    let envelope = Envelope {
        protocol_version: PROTOCOL_VERSION,
        body,
    };
    match serde_json::to_writer(&mut out, &envelope) {
        Err(e) if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => {
            return Err(ProtocolError::FrameSize((limit as u64).saturating_add(1)));
        }
        other => other?,
    }
    let mut pieces = out.bytes.chunks(MAX_FRAME_BYTES as usize).peekable();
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
    read_parts(reader, usize::MAX)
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
        if size as usize > limit - start {
            return Err(ProtocolError::FrameSize(start as u64 + u64::from(size)));
        }
        data.resize(start + size as usize, 0);
        reader.read_exact(&mut data[start..])?;
        if word & MORE == 0 {
            break;
        }
    }
    // Inspect the version before interpreting an older peer's result type.
    let envelope: Envelope<&RawValue> = serde_json::from_slice(&data)?;
    if envelope.protocol_version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion(envelope.protocol_version));
    }
    Ok(serde_json::from_str(envelope.body.get())?)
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
    // An adjacency list may exceed a frame even when every title is small.
    // Keep ordinary rows together and fragment only exceptional graph rows.
    let mut pending = Vec::new();
    let mut size = 0;
    let count = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        let encoded = serde_json::to_string(&row)?;
        let len = encoded.len() + 1;
        if size + len > VIEW_ROW_BUDGET && !pending.is_empty() {
            write(writer, &frame(std::mem::take(&mut pending), true))?;
            size = 0;
        }
        if len > VIEW_ROW_BUDGET {
            if !matches!(row, ViewRow::Graph { .. } | ViewRow::GraphInsert { .. }) {
                return oversized(writer);
            }
            let more = i + 1 < count;
            write_reply(writer, frame(vec![row], more))?;
            if !more {
                return Ok(());
            }
        } else {
            pending.push(row);
            size += len;
        }
    }
    write(writer, &frame(pending, false))
}

/// Assemble one reply. An error frame supersedes all preceding pages.
pub fn read_views(reader: &mut impl Read) -> Result<Response, ProtocolError> {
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
    // The empty envelope gives the exact fixed overhead. Each row reserves an
    // extra byte for its possible array separator.
    let overhead = serde_json::to_vec(&Envelope {
        protocol_version: PROTOCOL_VERSION,
        body: make_response(Vec::new(), false),
    })?
    .len();
    let row_budget = MAX_FRAME_BYTES as usize - overhead;
    let mut bytes = 0;
    let mut frame = Vec::new();
    for item in items {
        let size = serde_json::to_vec(&item)?.len() + 1;
        if size > row_budget {
            return oversized(writer);
        }
        if bytes + size > row_budget {
            write(writer, &make_response(std::mem::take(&mut frame), true))?;
            bytes = 0;
        }
        frame.push(item);
        bytes += size;
    }
    write(writer, &make_response(frame, false))
}
