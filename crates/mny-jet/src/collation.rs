//! Index keys for text in Jet 4's "General" (legacy) sort order, the
//! collation of Money's text columns (LCID 0x0409, version 0).
//!
//! The per-character table was extracted from Jet 4.0 itself (it indexed one
//! row per BMP character, alone and followed by "é"; see
//! `examples/collation_table.rs` and `tools/jet-chars.ps1`), and the way
//! characters combine was checked against keys Jet wrote for thousands of
//! strings (`examples/check_text_keys.rs`). A key is:
//!
//! `0x7F` · inline codes · `0x01` · [accent byte per position, `0x02` for
//! none, trailing `0x02`s dropped] · [if ignorable characters were seen:
//! `0x01 0x01 0x01`, then per ignorable `0x8000 | 7+4·pos` (big-endian),
//! `0x06`, its code] · `0x00`
//!
//! A position is taken by each letter-like character (two for ligatures
//! such as œ, æ, ß); *pos* is the number of positions before the ignorable.
//! Trailing spaces are not part of the key.

use std::sync::OnceLock;

static TABLE: &[u8] = include_bytes!("general_legacy.bin");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Inline codes plus one accent byte per position.
    Letter,
    /// No inline code: a combining mark (its modifier) or an ignored character.
    Combining,
    /// Recorded in the trailing section with its position.
    Ignorable,
    Unsupported,
}

struct Char {
    kind: Kind,
    inline: &'static [u8],
    extra: &'static [u8],
}

fn chars() -> &'static [Char] {
    static CHARS: OnceLock<Vec<Char>> = OnceLock::new();
    CHARS.get_or_init(|| {
        let mut out = Vec::with_capacity(0x10000);
        let mut i = 0;
        while i < TABLE.len() {
            let kind = match TABLE[i] {
                0 => Kind::Letter,
                1 => Kind::Combining,
                2 => Kind::Ignorable,
                _ => Kind::Unsupported,
            };
            let n = TABLE[i + 1] as usize;
            let inline = &TABLE[i + 2..i + 2 + n];
            let m = TABLE[i + 2 + n] as usize;
            let extra = &TABLE[i + 3 + n..i + 3 + n + m];
            out.push(Char { kind, inline, extra });
            i += 3 + n + m;
        }
        out
    })
}

/// The index key of a text value, or `None` if it contains characters
/// whose collation is not supported (outside the BMP, or the few scripts
/// with Jet's special "complex" codes, such as Japanese kana).
pub fn text_key(s: &str) -> Option<Vec<u8>> {
    let table = chars();
    let s = s.trim_end_matches(' ');
    let mut out = vec![0x7F];
    let mut positions: Vec<u8> = Vec::new();
    // Combining marks before any letter write a byte without taking a position.
    let mut leading_marks = 0;
    let mut ignorable: Vec<(usize, u8)> = Vec::new();
    for unit in s.encode_utf16() {
        let c = table.get(unit as usize)?;
        match c.kind {
            Kind::Letter => {
                out.extend_from_slice(c.inline);
                positions.extend_from_slice(c.extra);
            }
            Kind::Combining => {
                if let Some(&modifier) = c.extra.first() {
                    match positions.last_mut() {
                        Some(b) => *b = b.wrapping_add(modifier),
                        None => {
                            positions.push(modifier);
                            leading_marks += 1;
                        }
                    }
                }
            }
            Kind::Ignorable => ignorable.push((positions.len() - leading_marks, c.extra[0])),
            Kind::Unsupported => return None,
        }
    }
    out.push(0x01);
    let used = positions.iter().rposition(|&b| b != 0x02).map_or(0, |i| i + 1);
    out.extend_from_slice(&positions[..used]);
    if !ignorable.is_empty() {
        out.extend_from_slice(&[0x01, 0x01, 0x01]);
        for (pos, code) in ignorable {
            let off = 0x8000 | (7 + 4 * pos as u32);
            out.extend_from_slice(&[(off >> 8) as u8, off as u8, 0x06, code]);
        }
    }
    out.push(0x00);
    Some(out)
}
