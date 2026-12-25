//! Compact zstd-compressed key-value archive used for bundled prelude files.
//!
//! Layout before compression:
//! - `u32` little-endian entry count
//! - Repeated `count` times:
//!   - `u32` little-endian key byte length, followed by UTF-8 key bytes
//!   - `u32` little-endian value byte length, followed by raw value bytes

use std::collections::BTreeMap;

pub(crate) fn decode_bytes(compressed: &[u8]) -> BTreeMap<String, Box<[u8]>> {
    let raw = zstd::stream::decode_all(compressed)
        .unwrap_or_else(|error| panic!("bundled prelude archive failed to decompress: {error}"));
    let mut cursor = raw.as_slice();
    let count = take_u32(&mut cursor) as usize;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let key_len = take_u32(&mut cursor) as usize;
        let key = std::str::from_utf8(take_slice(&mut cursor, key_len))
            .expect("bundled prelude key is UTF-8")
            .to_owned();
        let val_len = take_u32(&mut cursor) as usize;
        let val = take_slice(&mut cursor, val_len).to_vec().into_boxed_slice();
        entries.insert(key, val);
    }
    assert!(
        cursor.is_empty(),
        "trailing bytes in bundled prelude archive"
    );
    entries
}

pub(crate) fn decode_single_string(compressed: &[u8]) -> Box<str> {
    let raw = zstd::stream::decode_all(compressed)
        .unwrap_or_else(|error| panic!("bundled prelude source failed to decompress: {error}"));
    String::from_utf8(raw)
        .expect("bundled prelude source is UTF-8")
        .into_boxed_str()
}

fn take_u32(cursor: &mut &[u8]) -> u32 {
    let bytes = take_slice(cursor, 4);
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn take_slice<'a>(cursor: &mut &'a [u8], len: usize) -> &'a [u8] {
    assert!(
        cursor.len() >= len,
        "truncated bundled prelude archive (needed {len} bytes, have {})",
        cursor.len()
    );
    let (head, tail) = cursor.split_at(len);
    *cursor = tail;
    head
}
