//! Copies a Money (MSISAM) file into a plain Jet 4 database, so that the
//! Jet 4.0 engine can be used to cross-check files written by this crate.
//!
//! `cargo run -p mny-jet --example jetify -- in.mny header.mdb out.mdb`
//! where `header.mdb` is any empty database created by Jet 4.0 (its header
//! page replaces the MSISAM one; every other page is copied decrypted).
//! The Money file is only read. `MNY_PASSWORD` supplies a password if needed.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, header, output] = args.as_slice() else {
        eprintln!("usage: jetify <in.mny> <empty-jet4.mdb> <out.mdb>");
        std::process::exit(2);
    };
    let password = std::env::var("MNY_PASSWORD").ok();
    let db = mny_jet::Database::open(input, password.as_deref()).expect("open input");
    let head = std::fs::read(header).expect("read header database");
    let mut out = head[..mny_jet::PAGE_SIZE].to_vec();
    for n in 1..db.page_count() {
        out.extend_from_slice(db.page(n).expect("page"));
    }
    std::fs::write(output, out).expect("write output");
    println!("{} pages written to {output}", db.page_count());
}
