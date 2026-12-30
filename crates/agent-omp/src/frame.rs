//! v19.9.0 modes/rpc/rpc-frame.ts. A v2 frame is a contiguous sequence
//! of separately padded, canonical base64 strings, split on byte boundaries.
use super::{INVALID, OmpIo, Result, Value, ensure};

pub const LINE: usize = 1 << 20;
pub const MAX: usize = 64 * LINE;
const PART: usize = LINE / 4;

fn append(data: &str, output: &mut Vec<u8>) -> Result<()> {
    let start = output.len();
    ensure!(
        !data.is_empty() && data.len().is_multiple_of(4) && data.len() <= PART.div_ceil(3) * 4,
        INVALID
    );
    let input = data.trim_end_matches('=');
    let mut bits = 0;
    let mut buffer = 0u16;
    for b in input.bytes() {
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(INVALID.into()),
        };
        buffer = (buffer << 6) | u16::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    ensure!(
        bits <= 4
            && bits == 2 * (data.len() - input.len())
            && buffer == 0
            && output.len() - start <= PART,
        INVALID
    );
    Ok(())
}

pub fn read(io: &mut impl OmpIo) -> Result<Value> {
    let mut f = io.recv()?;
    if f["type"] != "rpc_chunk" {
        return Ok(f);
    }
    let id = f["chunkId"].as_str().ok_or(INVALID)?.to_owned();
    let count = f["count"].as_u64().ok_or(INVALID)?;
    let length = f["byteLength"].as_u64().ok_or(INVALID)?;
    ensure!(
        (1..=128).contains(&id.len())
            && (LINE as u64..=MAX as u64).contains(&length)
            && count == length.div_ceil(PART as u64),
        INVALID
    );
    let mut bytes = Vec::new();
    for index in 0..count {
        if index > 0 {
            f = io.recv()?;
        }
        ensure!(
            f["type"] == "rpc_chunk"
                && f["chunkId"] == id
                && f["count"] == count
                && f["byteLength"] == length
                && f["index"] == index,
            INVALID
        );
        append(f["data"].as_str().ok_or(INVALID)?, &mut bytes)?;
        ensure!(
            bytes.len() == ((index + 1) as usize * PART).min(length as usize),
            INVALID
        );
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
}

#[test]
fn canonical_padding() {
    let mut bytes = vec![];
    for part in ["5L2g", "5aW9", "IQ==", "ISE="] {
        append(part, &mut bytes).unwrap();
    }
    assert_eq!(bytes, "你好!!!".as_bytes());
    for invalid in ["A===", "AA=A", "AB==", "AAB=", "AA", "===="] {
        assert!(append(invalid, &mut vec![]).is_err());
    }
}
