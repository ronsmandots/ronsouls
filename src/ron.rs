//! The `.ron` file format: text plus the exact millisecond each character was written.
//!
//! Layout (see FORMAT.md for the full description):
//!
//! ```text
//! "RON" 0x01            magic + version
//! varint  N             number of characters (newlines included)
//! N x { varint  codepoint,
//!       varint  zigzag(timestamp - previous timestamp) }
//! u64 LE                FNV-1a 64 checksum of every byte before it
//! ```
//!
//! Timestamps are Unix epoch milliseconds. `0` means "unknown" and is used for
//! text imported from a plain file, where nobody recorded when it was written.

use std::fmt;

pub const MAGIC: &[u8; 3] = b"RON";
pub const VERSION: u8 = 1;

/// One character and the millisecond it was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub ts: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RonError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u8),
    BadVarint,
    BadChar(u64),
    BadChecksum,
    CountTooLarge,
    TrailingBytes,
}

impl fmt::Display for RonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RonError::TooShort => write!(f, "file is too short to be a .ron file"),
            RonError::BadMagic => write!(f, "not a .ron file (missing RON header)"),
            RonError::UnsupportedVersion(v) => write!(f, "unsupported .ron version {v}"),
            RonError::BadVarint => write!(f, "corrupt number in .ron data"),
            RonError::BadChar(c) => write!(f, "invalid character code {c} in .ron data"),
            RonError::BadChecksum => write!(f, "checksum mismatch: the file is corrupt or was edited outside ronsouls"),
            RonError::CountTooLarge => write!(f, "character count is larger than the file"),
            RonError::TrailingBytes => write!(f, "unexpected extra data in .ron file"),
        }
    }
}

impl std::error::Error for RonError {}

fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn get_varint(data: &[u8], pos: &mut usize) -> Result<u64, RonError> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *data.get(*pos).ok_or(RonError::TooShort)?;
        *pos += 1;
        if shift == 63 && (b & 0x7e) != 0 {
            return Err(RonError::BadVarint);
        }
        result |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift > 63 {
            return Err(RonError::BadVarint);
        }
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

/// Serialise characters and their timestamps into `.ron` bytes.
pub fn encode(cells: &[Cell]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + cells.len() * 4);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    put_varint(&mut out, cells.len() as u64);
    let mut prev = 0u64;
    for c in cells {
        put_varint(&mut out, c.ch as u64);
        let delta = c.ts.wrapping_sub(prev) as i64;
        put_varint(&mut out, zigzag(delta));
        prev = c.ts;
    }
    let sum = fnv1a64(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// Parse `.ron` bytes, verifying the header and checksum.
pub fn decode(data: &[u8]) -> Result<Vec<Cell>, RonError> {
    if data.len() < 3 {
        return Err(RonError::TooShort);
    }
    if &data[..3] != MAGIC {
        return Err(RonError::BadMagic);
    }
    // magic(3) + version(1) + count(>=1) + checksum(8)
    if data.len() < 13 {
        return Err(RonError::TooShort);
    }
    if data[3] != VERSION {
        return Err(RonError::UnsupportedVersion(data[3]));
    }
    let (body, tail) = data.split_at(data.len() - 8);
    let stored = u64::from_le_bytes(tail.try_into().expect("tail is 8 bytes"));
    if fnv1a64(body) != stored {
        return Err(RonError::BadChecksum);
    }

    let mut pos = 4;
    let count = get_varint(body, &mut pos)?;
    // Every character needs at least two bytes (code point + delta).
    if count > ((body.len() - pos) / 2) as u64 {
        return Err(RonError::CountTooLarge);
    }
    let mut cells = Vec::with_capacity(count as usize);
    let mut prev = 0u64;
    for _ in 0..count {
        let cp = get_varint(body, &mut pos)?;
        let ch = u32::try_from(cp)
            .ok()
            .and_then(char::from_u32)
            .ok_or(RonError::BadChar(cp))?;
        let delta = unzigzag(get_varint(body, &mut pos)?);
        let ts = prev.wrapping_add(delta as u64);
        cells.push(Cell { ch, ts });
        prev = ts;
    }
    if pos != body.len() {
        return Err(RonError::TrailingBytes);
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(ch: char, ts: u64) -> Cell {
        Cell { ch, ts }
    }

    #[test]
    fn round_trip_basic() {
        let cells = vec![
            cell('h', 1_764_590_343_417),
            cell('i', 1_764_590_343_501),
            cell('\n', 1_764_590_344_000),
            cell('é', 1_764_590_345_123),
            cell('🦀', 1_764_590_345_124),
        ];
        assert_eq!(decode(&encode(&cells)).unwrap(), cells);
    }

    #[test]
    fn round_trip_empty() {
        assert_eq!(decode(&encode(&[])).unwrap(), vec![]);
    }

    #[test]
    fn out_of_order_and_unknown_timestamps() {
        // Text is edited non-linearly, so timestamps go backwards; 0 = unknown.
        let cells = vec![
            cell('a', 5_000),
            cell('b', 1_000),
            cell('c', 0),
            cell('d', u64::MAX),
            cell('e', 1),
        ];
        assert_eq!(decode(&encode(&cells)).unwrap(), cells);
    }

    #[test]
    fn detects_corruption() {
        let mut bytes = encode(&[cell('x', 123), cell('y', 456)]);
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0x01;
        assert_eq!(decode(&bytes), Err(RonError::BadChecksum));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(decode(b""), Err(RonError::TooShort));
        assert_eq!(decode(b"hello world, plain text"), Err(RonError::BadMagic));
        assert_eq!(decode(b"RON\x01"), Err(RonError::TooShort));
        let mut bytes = encode(&[cell('x', 1)]);
        bytes[3] = 9;
        assert_eq!(decode(&bytes), Err(RonError::UnsupportedVersion(9)));
        let truncated = &encode(&[cell('x', 1), cell('y', 2)])[..10];
        assert!(decode(truncated).is_err());
    }

    #[test]
    fn rejects_invalid_codepoint() {
        // Hand-build a file containing the surrogate code point 0xD800.
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        put_varint(&mut out, 1);
        put_varint(&mut out, 0xD800);
        put_varint(&mut out, 0);
        let sum = fnv1a64(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(decode(&out), Err(RonError::BadChar(0xD800)));
    }

    #[test]
    fn varint_edges() {
        for v in [0u64, 1, 127, 128, 16_383, 16_384, u32::MAX as u64, u64::MAX] {
            let mut buf = Vec::new();
            put_varint(&mut buf, v);
            let mut pos = 0;
            assert_eq!(get_varint(&buf, &mut pos).unwrap(), v);
            assert_eq!(pos, buf.len());
        }
        for v in [0i64, 1, -1, i64::MAX, i64::MIN] {
            assert_eq!(unzigzag(zigzag(v)), v);
        }
    }
}
