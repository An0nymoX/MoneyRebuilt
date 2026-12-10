//! Helpers shared by the model tests (`mod common;` in each test file).
#![allow(dead_code)]

use mny_model::reconcile::Reconciliation;
use mny_model::{Amount, Book, NaiveDate, TxnId};

/// Microsoft's sample file, read from a local Money 2005 install. Tests that
/// need it are `#[ignore = "needs Money 2005 sample.mny"]`; run them with
/// `cargo test -- --include-ignored`.
pub const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

/// The sample file, opened as a Money database.
pub fn sample_db() -> mny_jet::Database {
    mny_jet::Database::open(SAMPLE, None).expect("Money 2005's sample.mny is installed")
}

/// The sample file, opened as a Book.
pub fn sample_book() -> Book {
    Book::open(SAMPLE, None).expect("Money 2005's sample.mny opens without a password")
}

pub fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

/// Whole euros (or any currency unit).
pub fn eur(x: i64) -> Amount {
    Amount::from_units(x)
}

pub fn cents(c: i64) -> Amount {
    Amount(c * Amount::SCALE / 100)
}

/// The category at this Category path, such as `Alimentation : Courses`.
pub fn cat(b: &Book, path: &str) -> i32 {
    b.category_from_path(path).unwrap_or_else(|| panic!("category {path}"))
}

/// Reconciles these transactions (all in one account) the only way there
/// is: a Reconciliation with just them ticked, against a statement that
/// matches, finished.
pub fn reconcile(b: &mut Book, ids: &[TxnId]) {
    let account = b.txn(ids[0]).expect("transaction").account;
    let mut r = Reconciliation::start(b, account, d(2100, 1, 1), Amount::ZERO);
    let open: Vec<TxnId> = r.open_items(b).map(|t| t.id).collect();
    for id in open {
        r.untick(id);
    }
    for &id in ids {
        r.tick(b, id).unwrap();
    }
    r.ending = r.cleared_total(b);
    assert_eq!(r.finish(b).unwrap(), ids.len());
}
