//! Compares `mny_jet::text_key` with the keys Jet wrote in a text index.
//!
//! `cargo run -p mny-jet --example check_text_keys -- strings.mdb [TABLE] [real#] [COLUMN]`

use std::collections::HashMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("database path");
    let table = args.get(2).map_or("T", |s| s.as_str());
    let real: usize = args.get(3).map_or(0, |s| s.parse().expect("index number"));
    let column = args.get(4).map_or("s", |s| s.as_str());
    let password = std::env::var("MNY_PASSWORD").ok();
    let db = mny_jet::Database::open(path, password.as_deref()).expect("open");
    let t = db.table(table).expect("table");
    let rows: HashMap<(u32, u16), mny_jet::Row> = t.rows_with_pos(&db).expect("rows").into_iter().collect();
    let (mut ok, mut bad, mut unsupported) = (0, 0, 0);
    for e in mny_jet::read_index(&db, &t.schema().real_indexes[real]).expect("index") {
        let row = &rows[&(e.page, e.row as u16)];
        let s = row.get(column).as_str().unwrap_or("").to_string();
        // Single-column text index: the key is the whole entry.
        match mny_jet::text_key(&s) {
            Some(k) if k == e.key => ok += 1,
            Some(k) => {
                bad += 1;
                if bad <= 25 {
                    let hex = |v: &[u8]| v.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
                    println!("MISMATCH {:?}\n  jet  {}\n  ours {}", s, hex(&e.key), hex(&k));
                }
            }
            None => unsupported += 1,
        }
    }
    println!("{ok} match, {bad} differ, {unsupported} unsupported");
}
