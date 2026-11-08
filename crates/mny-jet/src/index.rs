//! Jet 4 index B-trees: reading pages, and the byte encoding of keys.
//!
//! Page layout (observed on Money and Jet 4 files):
//! * byte 0: `0x04` leaf, `0x03` intermediate node; bytes 2–3 free space;
//!   4–7 owning table's TDEF page; 8–11 unknown; 12–15 previous and 16–19
//!   next page at the same level; 20–23 (nodes) the last child ("tail");
//!   24–25 length of the prefix shared by every entry of the page (entry
//!   bytes, pointers included: only the first entry stores it).
//! * bytes 27..480: bitmask, bit *i* set when an entry ends at `480 + i`.
//! * entries from byte 480: key (minus the shared prefix, except for the
//!   first entry), 3-byte big-endian data page, 1-byte row; nodes add the
//!   4-byte big-endian child page.

use crate::collation::text_key;
use crate::database::{Database, PAGE_SIZE, u16_at, u32_at};
use crate::error::{Result, corrupt};
use crate::table::RealIndex;
use crate::value::{ColumnType, Value};

/// Appends one column's part of an index key. Every part starts with a flag
/// byte (`0x7F` value / `0x00` null, ascending); descending columns use
/// `0x80`/`0xFF` and invert the value bytes. Returns `None` for text with
/// unsupported characters.
///
/// Encodings (checked against every index of Money's sample file):
/// integers and currency big-endian with the sign bit flipped; floats and
/// dates big-endian, sign bit flipped (all bits when negative); booleans
/// `0x00` true / `0xFF` false; GUIDs in display order, then like binary:
/// 8-byte chunks each followed by `0x09` (more follows) or its length; text
/// per [`text_key`].
pub fn encode_key_part(out: &mut Vec<u8>, ty: ColumnType, v: &Value, ascending: bool) -> Option<()> {
    if v.is_null() && ty != ColumnType::Bool {
        out.push(if ascending { 0x00 } else { 0xFF });
        return Some(());
    }
    let start = out.len();
    let flipped = |bytes: &mut [u8]| bytes[0] ^= 0x80;
    let float = |bits: Vec<u8>| -> Vec<u8> {
        let mut b = bits;
        if b[0] & 0x80 != 0 {
            b.iter_mut().for_each(|x| *x = !*x);
        } else {
            b[0] ^= 0x80;
        }
        b
    };
    let chunks = |data: &[u8], out: &mut Vec<u8>| {
        let n = data.len().div_ceil(8).max(1);
        for (i, c) in data.chunks(8).enumerate() {
            let mut seg = [0u8; 8];
            seg[..c.len()].copy_from_slice(c);
            out.extend_from_slice(&seg);
            out.push(if i + 1 < n { 0x09 } else { c.len() as u8 });
        }
    };
    match ty {
        ColumnType::Text | ColumnType::Memo => {
            out.extend(text_key(v.as_str()?)?);
        }
        _ => {
            out.push(0x7F);
            match ty {
                ColumnType::Bool => out.push(if v.as_bool() { 0x00 } else { 0xFF }),
                ColumnType::Byte => out.push(v.as_i64()? as u8),
                ColumnType::Int => {
                    let mut b = (v.as_i64()? as i16).to_be_bytes();
                    flipped(&mut b);
                    out.extend_from_slice(&b);
                }
                ColumnType::Long => {
                    let mut b = (v.as_i64()? as i32).to_be_bytes();
                    flipped(&mut b);
                    out.extend_from_slice(&b);
                }
                ColumnType::Money => {
                    let m = match v {
                        Value::Money(m) => *m,
                        other => (other.as_f64()? * 10_000.0).round() as i64,
                    };
                    let mut b = m.to_be_bytes();
                    flipped(&mut b);
                    out.extend_from_slice(&b);
                }
                ColumnType::Float => out.extend(float((v.as_f64()? as f32).to_be_bytes().to_vec())),
                ColumnType::Double | ColumnType::DateTime => out.extend(float(v.as_f64()?.to_be_bytes().to_vec())),
                ColumnType::Guid => {
                    let Value::Guid(g) = v else { return None };
                    let display = [g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]];
                    chunks(&display, out);
                }
                ColumnType::Binary | ColumnType::Ole => chunks(v.as_bytes()?, out),
                _ => return None,
            }
        }
    }
    if !ascending {
        out[start] = if out[start] == 0x7F { 0x80 } else { !out[start] };
        out[start + 1..].iter_mut().for_each(|b| *b = !*b);
    }
    Some(())
}

/// The key of a row in an index, from the values of its columns
/// (`columns`: type and ascending flag per indexed column).
pub fn encode_key(columns: &[(ColumnType, bool)], values: &[&Value]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for ((ty, asc), v) in columns.iter().zip(values) {
        encode_key_part(&mut out, *ty, v, *asc)?;
    }
    Some(out)
}

pub(crate) const PAGE_LEAF: u8 = 0x04;
pub(crate) const PAGE_NODE: u8 = 0x03;
pub(crate) const OFFSET_PREV: usize = 12;
pub(crate) const OFFSET_NEXT: usize = 16;
pub(crate) const OFFSET_TAIL: usize = 20;
pub(crate) const OFFSET_PREFIX_LEN: usize = 24;
pub(crate) const OFFSET_MASK: usize = 27;
pub(crate) const ENTRIES_START: usize = 480;

/// One entry of an index page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub key: Vec<u8>,
    pub page: u32,
    pub row: u8,
    /// Child page (intermediate nodes only).
    pub child: Option<u32>,
}

/// Decodes the entries of one index page.
pub fn page_entries(p: &[u8], page_no: u32) -> Result<Vec<IndexEntry>> {
    let leaf = match p[0] {
        PAGE_LEAF => true,
        PAGE_NODE => false,
        _ => return corrupt(page_no, "expected an index page"),
    };
    let prefix_len = u16_at(p, OFFSET_PREFIX_LEN) as usize;
    let mut out: Vec<IndexEntry> = Vec::new();
    let mut start = ENTRIES_START;
    let mut prefix: Vec<u8> = Vec::new();
    for (byte_i, &m) in p[OFFSET_MASK..ENTRIES_START].iter().enumerate() {
        if m == 0 {
            continue;
        }
        for bit in 0..8 {
            if m & (1 << bit) == 0 {
                continue;
            }
            let end = ENTRIES_START + byte_i * 8 + bit;
            if end <= start || end > PAGE_SIZE {
                return corrupt(page_no, "index entry mask out of order");
            }
            // The shared prefix covers whole entries (key and pointers).
            let raw: Vec<u8> = if out.is_empty() {
                let first = &p[start..end];
                if first.len() < prefix_len {
                    return corrupt(page_no, "first index entry shorter than the prefix");
                }
                prefix = first[..prefix_len].to_vec();
                first.to_vec()
            } else {
                let mut r = prefix.clone();
                r.extend_from_slice(&p[start..end]);
                r
            };
            let tail = if leaf { 4 } else { 8 };
            if raw.len() < tail {
                return corrupt(page_no, "index entry too short");
            }
            let key = raw[..raw.len() - tail].to_vec();
            let ptr = &raw[raw.len() - tail..];
            out.push(IndexEntry {
                key,
                page: u32::from_be_bytes([0, ptr[0], ptr[1], ptr[2]]),
                row: ptr[3],
                child: (!leaf).then(|| u32::from_be_bytes([ptr[4], ptr[5], ptr[6], ptr[7]])),
            });
            start = end;
        }
    }
    Ok(out)
}

/// Every leaf entry of an index, in order (follows the leftmost path down,
/// then the leaf chain).
pub fn read_index(db: &Database, idx: &RealIndex) -> Result<Vec<IndexEntry>> {
    let mut pg = idx.root_page;
    let mut depth = 0;
    // Down to the leftmost leaf.
    loop {
        let p = db.page(pg)?;
        match p[0] {
            PAGE_LEAF => break,
            PAGE_NODE => {
                let entries = page_entries(p, pg)?;
                pg = match entries.first().and_then(|e| e.child) {
                    Some(c) => c,
                    None => {
                        let tail = u32_at(p, OFFSET_TAIL);
                        if tail == 0 {
                            return corrupt(pg, "empty index node");
                        }
                        tail
                    }
                };
            }
            _ => return corrupt(pg, "expected an index page"),
        }
        depth += 1;
        if depth > 32 {
            return corrupt(idx.root_page, "index too deep");
        }
    }
    let mut out = Vec::new();
    let mut hops = 0;
    while pg != 0 {
        let p = db.page(pg)?;
        if p[0] != PAGE_LEAF {
            return corrupt(pg, "expected an index leaf page");
        }
        out.extend(page_entries(p, pg)?);
        pg = u32_at(p, OFFSET_NEXT);
        hops += 1;
        if hops > 1_000_000 {
            return corrupt(idx.root_page, "index leaf chain loops");
        }
    }
    Ok(out)
}
