//! Converts a Money file into a MoneyRebuilt file.
//!
//! `cargo run -p mny-model --example convert -- in.mny out.mrb`
//! (the Money file is opened read-only; a password, if needed, is read
//! from the `MNY_PASSWORD` environment variable).

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = args.as_slice() else {
        eprintln!("usage: convert <in.mny> <out.mrb>");
        std::process::exit(2);
    };
    let password = std::env::var("MNY_PASSWORD").ok();
    let opened = mny_jet::Database::open(input, password.as_deref()).map_err(mny_model::LoadError::from);
    let book = opened.and_then(|db| mny_model::money::open(&db)).unwrap_or_else(|e| {
        eprintln!("cannot open {input}: {e}");
        std::process::exit(1);
    });
    mny_model::store::save(&book, std::path::Path::new(output), None).unwrap_or_else(|e| {
        eprintln!("cannot write {output}: {e}");
        std::process::exit(1);
    });
    println!("{} accounts, {} transactions → {output}", book.accounts().len(), book.transactions().len());
}
