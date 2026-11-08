//! Decodes Money's `DHD.rgbNhdata` (pairs of i32) and lists, for every
//! table, the largest value of its first `h…` handle column, to match the
//! counters with tables.
//!
//! `cargo run -p mny-jet --example nhdata -- file.mny`

fn main() {
    let path = std::env::args().nth(1).expect("path");
    let db = mny_jet::Database::open(&path, std::env::var("MNY_PASSWORD").ok().as_deref()).expect("open");
    let dhd = db.table("DHD").expect("DHD").rows(&db).expect("rows");
    let blob = dhd[0].get("rgbNhdata").as_bytes().expect("blob").to_vec();
    let ints: Vec<i32> = blob.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    println!("{} ints: {:?}", ints.len(), &ints[..ints.len().min(16)]);
    let pairs: Vec<(i32, i32)> = ints.chunks_exact(2).map(|p| (p[0], p[1])).collect();
    for e in db.catalog().iter().filter(|e| !e.is_system()) {
        let t = db.table(&e.name).expect("table");
        // The handle column: first LONG column named h + lowercase table name (or the first h* column).
        let want = format!("h{}", e.name.to_lowercase().replace('_', ""));
        let col = t
            .columns()
            .iter()
            .find(|c| c.name.to_lowercase() == want)
            .or_else(|| t.columns().iter().find(|c| c.name.starts_with('h') && c.ty == mny_jet::ColumnType::Long));
        let Some(col) = col else { continue };
        let rows = t.rows(&db).expect("rows");
        let max = rows.iter().filter_map(|r| r.get(&col.name).as_i64()).max();
        if let Some(max) = max {
            let hits: Vec<String> = pairs.iter().filter(|(_, v)| *v as i64 == max + 1).map(|(k, v)| format!("{k}→{v}")).collect();
            println!("{:<14} {:<12} max={max:<7} rows={:<5} next-candidates: {}", e.name, col.name, rows.len(), hits.join(" "));
        }
    }
}
