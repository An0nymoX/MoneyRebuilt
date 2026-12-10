//! The Money file module: open a Book from a Money database and save a Book
//! into one (needs Money 2005's sample.mny: run with `--include-ignored`).

mod common;

use common::sample_db;
use mny_jet::{Database, Value};
use mny_model::money;
use mny_model::{AccountInput, AccountKind, Amount};

/// The `ACCT` row of an account, column name -> value.
fn acct_row(db: &Database, hacct: i32) -> Vec<(String, Value)> {
    let t = db.table("ACCT").unwrap();
    let names: Vec<String> = t.columns().iter().map(|c| c.name.clone()).collect();
    let row = t.rows(db).unwrap().into_iter().find(|r| r.get("hacct").as_i32() == Some(hacct)).unwrap();
    names.into_iter().zip(row.values().iter().cloned()).collect()
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn an_edited_account_is_saved_into_its_row_and_opens_again() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let chk = 2; // Compte courant
    let mut input = AccountInput::from_account(book.account(chk).unwrap());
    input.name = "Compte courant renommé".into();
    input.comment = "modifié dans MoneyRebuilt".into();
    book.update_account(chk, &input).unwrap();
    book.add_account(&AccountInput::new("Livret Jeune", AccountKind::Bank)).unwrap();

    let back = money::save(&db, &book).unwrap();
    let reread = money::open(&back).unwrap();
    assert_eq!(reread.account(chk), book.account(chk));
    assert!(reread.accounts().iter().any(|a| a.name == "Livret Jeune" && a.opening_balance == Amount::ZERO));

    // Only the edited columns changed (and Money's modified stamp); every
    // other column, known or not, keeps the bytes Money wrote.
    let (before, after) = (acct_row(&db, chk), acct_row(&back, chk));
    let mut changed: Vec<&str> = before.iter().zip(&after).filter(|(b, a)| b.1 != a.1).map(|(b, _)| b.0.as_str()).collect();
    changed.sort();
    assert_eq!(changed, ["dtSerial", "mComment", "szFull"]);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn securities_prices_and_file_info_are_saved_and_open_again() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let sec = book.securities()[0].id;
    book.update_security(sec, "Titre renommé", "REN").unwrap();
    let new = book.add_security("Nouveau titre", "NEW").unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2004, 9, 30).unwrap();
    book.set_price(new, day, 42.5).unwrap();

    let back = money::save(&db, &book).unwrap();
    let reread = money::open(&back).unwrap();
    let named = |b: &mny_model::Book, id| b.securities().iter().find(|s| s.id == id).map(|s| (s.name.clone(), s.symbol.clone()));
    assert_eq!(named(&reread, sec), Some(("Titre renommé".into(), "REN".into())));
    assert_eq!(named(&reread, new), Some(("Nouveau titre".into(), "NEW".into())));
    assert_eq!(reread.prices.get(&new), Some(&vec![(day, 42.5)]));
    assert_eq!(reread.info, book.info);
    assert_eq!(reread.rates, book.rates);
}
