//! Writes the large test file: `mny-fixture [OUT] [TEMPLATE]`
//! (defaults: fixtures/big.mny from Money 2005's sample.mny).

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "fixtures/big.mny".into()));
    let template = args.next().unwrap_or_else(|| r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny".into());
    let db = match mny_jet::Database::open(&template, None) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("cannot open template {template}: {e}");
            std::process::exit(1);
        }
    };
    let t0 = std::time::Instant::now();
    let fx = mny_fixture::generate(&db);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(&out, &fx.bytes).expect("write fixture");
    println!("wrote {} ({:.1} MB) in {:.0} ms: {}", out.display(), fx.bytes.len() as f64 / 1e6, t0.elapsed().as_secs_f64() * 1e3, fx.summary);
    for (id, bal) in &fx.expected.balances {
        println!("  {:<34} {:>14.2}", fx.expected.names[id], *bal as f64 / 10_000.0);
    }
}
