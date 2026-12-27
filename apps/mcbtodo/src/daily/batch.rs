//! Bounded requests against one observation. Stage output until every
//! target and cursor has succeeded, spilling large pipelines to disk.
use super::{DailyBatchKind, DailyQuery, DailyResult, Failure, Output, emit, fetch};
use mcbtodo_client::daemon_client::MAX_REQUEST_BYTES;
use std::{
    io::{self, BufRead, BufWriter, Read, Seek, Write},
    path::Path,
};

const MAX_TARGETS: usize = 100;
// Reserve space for the envelope, action, both cursors and version.
const TARGET_BYTES: usize = MAX_REQUEST_BYTES as usize - 512;

pub(super) fn execute(
    socket: &Path,
    kind: DailyBatchKind,
    options: &Output,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut staged = tempfile::spooled_tempfile(2 * 1024 * 1024);
    {
        let mut output = BufWriter::new(&mut staged);
        let mut version = options.version;
        let mut start = 1;
        let mut send = |targets: Vec<String>| {
            let count = targets.len();
            let query = DailyQuery::Batch {
                kind,
                targets,
                limit: options.limit.unwrap_or(50),
                offset: options.offset.unwrap_or(0),
            };
            let mut cursor = 0;
            loop {
                let batch = fetch(socket, &query, count as u16, cursor, version).map_err(
                    |Failure {
                         exit: code,
                         message,
                         ..
                     }| {
                        Failure::local(
                            code,
                            format!("{message} (batch starts at input target {start})"),
                        )
                    },
                )?;
                version = Some(batch.version);
                let DailyResult::Batch { pages } = batch.data else {
                    unreachable!("validated batch")
                };
                for page in pages {
                    emit(socket, page, options, &mut output)?;
                }
                let Some(next) = batch.next_offset else { break };
                cursor = next;
            }
            start += count;
            Ok::<_, Failure>(())
        };
        let mut targets = Vec::new();
        let mut bytes = 0;
        read_targets(|line, target, cost| {
            if cost > TARGET_BYTES {
                return Err(Failure::local(
                    2,
                    format!("stdin line {line} exceeds the IPC size limit"),
                ));
            }
            if targets.len() == MAX_TARGETS || bytes + cost > TARGET_BYTES {
                send(std::mem::take(&mut targets))?;
                bytes = 0;
            }
            targets.push(target);
            bytes += cost;
            Ok(())
        })?;
        if !targets.is_empty() {
            send(targets)?;
        }
        output.flush()?;
    }
    staged.rewind()?;
    io::copy(&mut staged, out)?;
    Ok(())
}

/// A write must see EOF before submission. Queries can issue reads as they go.
pub(super) fn read_targets(
    mut accept: impl FnMut(usize, String, usize) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut input = io::stdin().lock();
    for line in 1.. {
        let mut target = String::new();
        let size = input
            .by_ref()
            .take(u64::from(MAX_REQUEST_BYTES))
            .read_line(&mut target)
            .map_err(|error| Failure::local(2, format!("stdin line {line}: {error}")))?;
        if size == 0 {
            break;
        }
        if size == MAX_REQUEST_BYTES as usize {
            return Err(Failure::local(
                2,
                format!("stdin line {line} exceeds the IPC size limit"),
            ));
        }
        if target.ends_with('\n') {
            target.pop();
            if target.ends_with('\r') {
                target.pop();
            }
        }
        if !target.trim().is_empty() {
            let cost = encoded_size(&target);
            accept(line, target, cost)?;
        }
    }
    Ok(())
}

fn encoded_size(target: &str) -> usize {
    // UUIDs and ordinary titles do not need JSON escaping.
    if target.bytes().any(|b| matches!(b, b'"' | b'\\' | 0..=31)) {
        serde_json::to_vec(target).expect("JSON string").len() + 1
    } else {
        target.len() + 3
    }
}
