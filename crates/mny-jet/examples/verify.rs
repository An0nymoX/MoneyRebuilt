//! Runs the structural integrity check on a database.
//!
//! `cargo run -p mny-jet --example verify -- file.mny`  (MNY_PASSWORD if needed)

fn main() {
    let path = std::env::args().nth(1).expect("path");
    let db = mny_jet::Database::open(&path, std::env::var("MNY_PASSWORD").ok().as_deref()).expect("open");
    let problems = db.verify().expect("verify");
    for p in problems.iter().take(30) {
        println!("{p}");
    }
    println!("{} problems ({} pages, {} free)", problems.len(), db.page_count(), db.free_pages().map_or(0, |f| f.len()));
}
