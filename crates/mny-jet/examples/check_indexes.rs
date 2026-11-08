//! Recomputes every index of a database from its rows and compares with the
//! stored B-trees (keys, order and row pointers).
//!
//! `cargo run -p mny-jet --example check_indexes -- file.mny`

fn main() {
    let path = std::env::args().nth(1).expect("database path");
    let password = std::env::var("MNY_PASSWORD").ok();
    let db = mny_jet::Database::open(&path, password.as_deref()).expect("open");
    let (mut ok, mut bad) = (0, 0);
    for e in db.catalog() {
        let t = db.table(&e.name).expect("table");
        let rows = t.rows_with_pos(&db).expect("rows");
        for (ri, idx) in t.schema().real_indexes.iter().enumerate() {
            let stored = match mny_jet::read_index(&db, idx) {
                Ok(s) => s,
                Err(err) => {
                    println!("{} #{ri}: cannot read: {err}", e.name);
                    bad += 1;
                    continue;
                }
            };
            let computed = t.index_entries(idx, &rows);
            let Some(computed) = computed else {
                println!("{} #{ri}: unsupported key", e.name);
                bad += 1;
                continue;
            };
            let stored: Vec<(Vec<u8>, (u32, u16))> = stored.into_iter().map(|s| (s.key, (s.page, s.row as u16))).collect();
            if stored == computed {
                ok += 1;
            } else {
                bad += 1;
                let first = stored.iter().zip(&computed).position(|(a, b)| a != b);
                println!("{} #{ri}: {} stored vs {} computed entries; first difference at {first:?}", e.name, stored.len(), computed.len());
                if let Some(i) = first {
                    println!("   stored   {:02x?}\n   computed {:02x?}", stored[i], computed[i]);
                }
            }
        }
    }
    println!("{ok} indexes identical, {bad} differ");
}
