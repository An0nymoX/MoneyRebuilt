//! Times writing a small edit back into a Money file (to a copy).
//!
//! `cargo run --release -p mny-model --example save_money -- in.mny out.mny`
//! (MNY_PASSWORD for protected files; `in.mny` is only read).

use std::time::Instant;

use mny_model::{Amount, Book, TxnInput};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let pw = std::env::var("MNY_PASSWORD").ok();
    let t0 = Instant::now();
    let db = mny_jet::Database::open(&a[1], pw.as_deref()).expect("open");
    let mut book = Book::from_database(&db).expect("load");
    println!("opened in {:?}: {} transactions", t0.elapsed(), book.transactions.len());
    let acct = book.accounts.iter().find(|x| x.kind == mny_model::AccountKind::Bank).expect("a bank account").id;
    let mut t = TxnInput::new(acct, chrono::Local::now().date_naive(), Amount::from_units(-10));
    t.payee = "MoneyRebuilt".into();
    book.add_transaction(&t).expect("add");
    let t1 = Instant::now();
    let saved = mny_model::mnysave::save_to_money(&db, &book).expect("save");
    println!("saved and verified in {:?} ({} bytes)", t1.elapsed(), saved.bytes().len());
    std::fs::write(&a[2], saved.bytes()).expect("write");
}
