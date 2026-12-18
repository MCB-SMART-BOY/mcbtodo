use super::*;
use crate::{DoneBatchReceipt, DoneReceipt};

/// Usually one frame. Large receipts are split as encoded JSON so even a
/// single very long title is lossless. Never re-issue a write to fetch a page.
pub fn write_done(writer: &mut impl Write, receipt: Box<DoneReceipt>) -> Result<(), ProtocolError> {
    write_reply(writer, Response::Done(receipt))
}

pub fn write_done_batch(
    writer: &mut impl Write,
    receipt: Box<DoneBatchReceipt>,
) -> Result<(), ProtocolError> {
    write_reply(writer, Response::DoneBatch(receipt))
}

#[cfg(target_os = "linux")]
pub(crate) fn request_write(
    stream: &mut (impl Read + Write),
    request: &crate::Request,
) -> Result<Response, ProtocolError> {
    // Serialization and size checks happen before the first byte is written.
    write(stream, request).map_err(|e| match e {
        ProtocolError::Io(_) => ProtocolError::OutcomeUnknown(e.to_string()),
        _ => e,
    })?;
    read_reply(stream).map_err(|e| ProtocolError::OutcomeUnknown(e.to_string()))
}

#[cfg(test)]
#[test]
fn complete_receipt_or_error_across_utf8_frame_boundaries() {
    let item = crate::Unlocked {
        id: Uuid::nil(),
        title: "\\\"长标题".repeat(18000),
    };
    let receipt = Box::new(DoneReceipt {
        id: Uuid::max(),
        title: "done".into(),
        revision: "r".into(),
        completed: true,
        event_id: Some(Uuid::nil()),
        unlocked: vec![item],
        projection_updated: true,
    });
    let mut bytes = vec![];
    write_done(&mut bytes, receipt.clone()).unwrap();
    assert!(read_reply(&mut &bytes[..bytes.len() - 1]).is_err());
    assert_eq!(
        read_reply(&mut bytes.as_slice()).unwrap(),
        Response::Done(receipt)
    );
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn lost_batch_continuation_reports_unknown_after_one_write() {
    let (mut client, mut server) = std::os::unix::net::UnixStream::pair().unwrap();
    let request = crate::Request::DoneBatch {
        targets: vec!["Review".into(), "Draft".into()],
    };
    let peer = std::thread::spawn(move || {
        let received = read::<crate::Request>(&mut server).unwrap();
        let mut reply = vec![];
        write_done_batch(
            &mut reply,
            Box::new(DoneBatchReceipt {
                items: vec![crate::DoneItem {
                    id: Uuid::max(),
                    title: "长".repeat(MAX_FRAME_BYTES as usize),
                    revision: "c".repeat(64),
                    event_id: Some(Uuid::nil()),
                }],
                unlocked: vec![],
                projection_updated: true,
            }),
        )
        .unwrap();
        server
            .write_all(&reply[..4 + MAX_FRAME_BYTES as usize])
            .unwrap();
        received
    });
    assert!(matches!(
        request_write(&mut client, &request),
        Err(ProtocolError::OutcomeUnknown(_))
    ));
    assert_eq!(peer.join().unwrap(), request);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_disconnected_writer_cannot_turn_a_partial_reply_into_a_retry() {
    let (mut client, mut server) = std::os::unix::net::UnixStream::pair().unwrap();
    let command = crate::Request::Done {
        target: Uuid::nil().to_string(),
        revision: None,
    };
    let peer = std::thread::spawn(move || {
        let received = read::<crate::Request>(&mut server).unwrap();
        server.write_all(&12u32.to_be_bytes()).unwrap();
        server.write_all(b"{").unwrap();
        received
    });
    assert!(matches!(
        request_write(&mut client, &command),
        Err(ProtocolError::OutcomeUnknown(_))
    ));
    assert_eq!(peer.join().unwrap(), command);
}
