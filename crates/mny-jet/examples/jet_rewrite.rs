//! Rewrites table M of a database prepared by `tools/jet-oracle.ps1 -Mode
//! prepare` (deleted, changed and new rows), and writes the results Jet must
//! find, for `-Mode check`.
//!
//! `cargo run -p mny-jet --example jet_rewrite -- base.mdb ours.mdb expect.json`

use mny_jet::Value;

fn guid(n: u64) -> [u8; 16] {
    let mut g = [0u8; 16];
    let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    for b in &mut g {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    g[7] = (g[7] & 0x0F) | 0x40;
    g
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let db = mny_jet::Database::open(&a[1], None).expect("open");
    let t = db.table("M").expect("M");
    let col = |n: &str| t.col(n).expect("column");
    let (id, d, tt, g, b, x, m) = (col("id"), col("d"), col("t"), col("g"), col("b"), col("x"), col("m"));
    let mut rows: Vec<Vec<Value>> = t.rows(&db).expect("rows").iter().map(|r| r.values().to_vec()).collect();
    // Delete every fifth row, change some texts and amounts.
    rows.retain(|r| r[id].as_i64().unwrap() % 5 != 0);
    for r in rows.iter_mut().filter(|r| r[id].as_i64().unwrap() % 7 == 0) {
        let n = r[id].as_i64().unwrap();
        r[tt] = Value::Text(format!("Modifié n°{n} — à l'été"));
        r[m] = Value::Money(n * 12_345);
    }
    // New rows of every kind.
    let words = ["Épargne", "loyer", "Crédit Auto", "Prêt Jean-Louis", "œuvre", "Zèbre", "café", "Ça va", "naïve", "co-op"];
    for i in 0..300i64 {
        let mut r = vec![Value::Null; t.columns().len()];
        r[id] = Value::Long((1000 + i) as i32);
        r[d] = Value::DateTime(45000.0 + (i % 50) as f64 + if i % 4 == 0 { 0.5 } else { 0.0 });
        r[tt] = if i % 11 == 0 { Value::Null } else { Value::Text(format!("{} {}", words[i as usize % words.len()], i % 13)) };
        r[g] = Value::Guid(guid(i as u64 + 7));
        r[b] = Value::Bool(i % 2 == 0);
        r[x] = Value::Double((i - 150) as f64 * 0.75);
        r[m] = Value::Money((i - 100) * 2_500);
        rows.push(r);
    }
    let mut builder = db.builder().expect("builder");
    builder.rewrite_table(&t, &rows).expect("rewrite");
    builder.write(&a[2]).expect("write");

    // Expected answers.
    let ids_where = |f: &dyn Fn(&Vec<Value>) -> bool| -> String {
        let mut v: Vec<i64> = rows.iter().filter(|r| f(r)).map(|r| r[id].as_i64().unwrap()).collect();
        v.sort();
        v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")
    };
    let text_eq = |want: &str| {
        let w = want.to_lowercase();
        move |r: &Vec<Value>| r[tt].as_str().is_some_and(|s| s.to_lowercase() == w)
    };
    let mut probes = Vec::new();
    for want in ["Crédit Auto 5", "loyer 3", "œuvre 4", "Modifié n°14 — à l'été", "zèbre 5", "co-op 9", "café 6"] {
        let sql_text = want.replace('\'', "''");
        probes.push((format!("t = '{sql_text}'"), ids_where(&text_eq(want))));
    }
    probes.push(("t IS NULL".into(), ids_where(&|r| r[tt].is_null())));
    let some_guid = rows.iter().rev().find_map(|r| match &r[g] {
        Value::Guid(_) => Some(r[g].to_string()),
        _ => None,
    });
    let gs = some_guid.clone().unwrap();
    probes.push((format!("g = {{guid {gs}}}"), ids_where(&|r| r[g].to_string() == gs)));
    probes.push(("b = True AND x > 10".into(), ids_where(&|r| r[b].as_bool() && r[x].as_f64().is_some_and(|v| v > 10.0))));
    probes.push(("m = 85.6".into(), ids_where(&|r| matches!(r[m], Value::Money(v) if v == 856_000))));
    probes.push(("m < -200".into(), ids_where(&|r| matches!(r[m], Value::Money(v) if v < -2_000_000))));
    probes.push(("id = 1234".into(), ids_where(&|r| r[id].as_i64() == Some(1234))));
    probes.push(("id BETWEEN 300 AND 320".into(), ids_where(&|r| r[id].as_i64().is_some_and(|v| (300..=320).contains(&v)))));
    let ids: Vec<i64> = rows.iter().map(|r| r[id].as_i64().unwrap()).collect();
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let json = format!(
        "{{\"count\":{},\"min\":{},\"max\":{},\"update_id\":{},\"delete_id\":{},\"existing_guid\":\"{}\",\"probes\":[{}]}}",
        rows.len(),
        ids.iter().min().unwrap(),
        ids.iter().max().unwrap(),
        1003,
        1005,
        some_guid.unwrap(),
        probes.iter().map(|(w, i)| format!("{{\"where\":\"{}\",\"ids\":\"{}\"}}", esc(w), i)).collect::<Vec<_>>().join(",")
    );
    std::fs::write(&a[3], json).expect("write expect");
    println!("{} rows written", rows.len());
}
