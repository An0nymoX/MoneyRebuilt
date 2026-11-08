//! Writer round trip on Money 2005's sample file (skipped if absent):
//! every table is re-encoded through `Builder`, written, re-read, and must
//! come back value-for-value identical.

use mny_jet::{Database, Value};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

#[test]
fn every_table_round_trips() {
    if !std::path::Path::new(SAMPLE).exists() {
        eprintln!("sample.mny not found; skipping");
        return;
    }
    let db = Database::open(SAMPLE, None).unwrap();
    let mut b = db.builder().unwrap();
    let mut originals = Vec::new();
    for e in db.catalog().iter().filter(|e| !e.is_system()) {
        let t = db.table(&e.name).unwrap();
        let rows: Vec<Vec<Value>> = t.rows(&db).unwrap().iter().map(|r| r.values().to_vec()).collect();
        b.replace_rows(&t, &rows).unwrap_or_else(|err| panic!("{}: {err}", e.name));
        originals.push((e.name.clone(), rows));
    }

    let dir = std::env::temp_dir().join(format!("mny-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("roundtrip.mny");
    b.write(&path).unwrap();

    // Same encryption as the template: still opens without a password.
    let back = Database::open(&path, None).unwrap();
    let mut checked = 0;
    for (name, rows) in &originals {
        let t = back.table(name).unwrap();
        let got: Vec<Vec<Value>> = t.rows(&back).unwrap().iter().map(|r| r.values().to_vec()).collect();
        assert_eq!(got.len(), rows.len(), "{name}: row count");
        for (i, (a, b)) in rows.iter().zip(&got).enumerate() {
            assert_eq!(a, b, "{name}: row {i} differs");
        }
        checked += rows.len();
    }
    assert!(checked > 4000, "checked {checked} rows");
    // Every index rebuilt, every page accounted for.
    let problems = back.verify().unwrap();
    assert!(problems.is_empty(), "{} problems, first: {:?}", problems.len(), problems.iter().take(5).collect::<Vec<_>>());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_sample_itself_verifies() {
    if !std::path::Path::new(SAMPLE).exists() {
        return;
    }
    let db = Database::open(SAMPLE, None).unwrap();
    let problems = db.verify().unwrap();
    assert!(problems.is_empty(), "{problems:?}");
}
