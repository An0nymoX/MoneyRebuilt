//! Prints the index key of every row of one index, with the row's values.
//!
//! `cargo run -p mny-jet --example index_keys -- file.mdb TABLE real_index_number [COLUMN...]`

use std::collections::HashMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: index_keys <file> <table> <real index #> [columns to print]");
        std::process::exit(2);
    }
    let password = std::env::var("MNY_PASSWORD").ok();
    let db = mny_jet::Database::open(&args[1], password.as_deref()).expect("open");
    let t = db.table(&args[2]).expect("table");
    let n: usize = args[3].parse().expect("index number");
    let idx = &t.schema().real_indexes[n];
    let rows: HashMap<(u32, u16), mny_jet::Row> = t.rows_with_pos(&db).expect("rows").into_iter().collect();
    let cols: Vec<String> = if args.len() > 4 {
        args[4..].to_vec()
    } else {
        idx.columns.iter().filter_map(|(c, _)| t.columns().iter().find(|x| x.col_num == *c).map(|x| x.name.clone())).collect()
    };
    for e in mny_jet::read_index(&db, idx).expect("index") {
        let hex: Vec<String> = e.key.iter().map(|b| format!("{b:02x}")).collect();
        let vals: Vec<String> = match rows.get(&(e.page, e.row as u16)) {
            Some(r) => cols.iter().map(|c| format!("{}={}", c, r.get(c))).collect(),
            None => vec![format!("<no row at {}:{}>", e.page, e.row)],
        };
        println!("{}\t{}", hex.join(" "), vals.join("\t"));
    }
}
