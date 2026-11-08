//! Builds `src/general_legacy.bin`, the per-character table of Jet 4's
//! "General" (legacy) text sort order, from two databases in which Jet 4.0
//! itself indexed one row per BMP character (`tools/jet-chars.ps1`): the
//! character alone, and the character followed by "é" (whose accent code then
//! reveals how many accent positions the character occupies — two for
//! ligatures such as œ or ß).
//!
//! `cargo run -p mny-jet --example collation_table -- chars.mdb chars_e.mdb crates/mny-jet/src/general_legacy.bin`
//!
//! Format: for each code point 0..=0xFFFF, a kind byte (0 letter-like,
//! 1 combining mark, 2 ignorable with a position code, 3 unsupported), then
//! `n` + inline codes, then `n` + extra bytes: the accent bytes of each
//! position the character occupies (0x02 = none), the combining mark's
//! modifier, or the ignorable's code.

use std::collections::HashMap;

/// Index key per code point.
fn keys(path: &str) -> HashMap<u32, Vec<u8>> {
    let db = mny_jet::Database::open(path, None).expect("open");
    let t = db.table("T").expect("table T");
    let rows: HashMap<(u32, u16), u32> =
        t.rows_with_pos(&db).expect("rows").into_iter().map(|(pos, r)| (pos, r.get("id").as_i64().expect("id") as u32)).collect();
    mny_jet::read_index(&db, &t.schema().real_indexes[0]).expect("index").into_iter().map(|e| (rows[&(e.page, e.row as u16)], e.key)).collect()
}

/// Splits a key body (without 0x7F … 0x00) into inline codes and the rest.
fn split(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = body.iter().position(|&b| b == 0x01)?;
    Some((&body[..end], &body[end + 1..]))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, alone, with_e, output] = args.as_slice() else {
        eprintln!("usage: collation_table <chars.mdb> <chars_e.mdb> <out.bin>");
        std::process::exit(2);
    };
    let single = keys(alone);
    let followed = keys(with_e);
    let mut out = Vec::new();
    let mut counts = [0usize; 4];
    for cp in 0u32..=0xFFFF {
        let entry: (u8, Vec<u8>, Vec<u8>) = (|| {
            let k = single.get(&cp)?;
            let body = &k[1..k.len() - 1];
            let (inline, rest) = split(body)?;
            if inline.is_empty() && rest.len() == 7 && rest[..6] == [0x01, 0x01, 0x01, 0x80, 0x07, 0x06] {
                return Some((2, Vec::new(), vec![rest[6]]));
            }
            if rest.contains(&0x01) {
                return None; // complex ("crazy") codes
            }
            if cp == 0x20 {
                // Alone, a space is trimmed; inside a string it is a letter-like 0x07.
                return Some((0, vec![0x07], vec![0x02]));
            }
            if inline.is_empty() {
                // Combining mark (modifier) or fully ignored character.
                return Some((1, Vec::new(), rest.to_vec()));
            }
            // Accent positions: the bytes before "é"'s 0x0E.
            let ke = followed.get(&cp)?;
            let (_, rest_e) = split(&ke[1..ke.len() - 1])?;
            let extras = rest_e.split(|&b| b == 0x01).next()?;
            let (&last, positions) = extras.split_last()?;
            if last != 0x0E || positions.is_empty() {
                return None;
            }
            Some((0, inline.to_vec(), positions.to_vec()))
        })()
        .unwrap_or((3, Vec::new(), Vec::new()));
        counts[entry.0 as usize] += 1;
        out.push(entry.0);
        out.push(entry.1.len() as u8);
        out.extend(&entry.1);
        out.push(entry.2.len() as u8);
        out.extend(&entry.2);
    }
    std::fs::write(output, &out).expect("write");
    println!("letter-like {}, combining/ignored {}, ignorable {}, unsupported {} → {} bytes", counts[0], counts[1], counts[2], counts[3], out.len());
}
