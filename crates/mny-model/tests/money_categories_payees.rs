//! Categories (`CAT`) and payees (`PAY`) through the Money file module
//! (needs Money 2005's sample.mny: run with `--include-ignored`).

mod common;

use common::{cat, sample_db};
use mny_jet::{Database, Value};
use mny_model::money;

/// A row of `table` found by its handle column, column name -> value.
fn row(db: &Database, table: &str, handle: &str, id: i32) -> Vec<(String, Value)> {
    let t = db.table(table).unwrap();
    let names: Vec<String> = t.columns().iter().map(|c| c.name.clone()).collect();
    let row = t.rows(db).unwrap().into_iter().find(|r| r.get(handle).as_i32() == Some(id)).unwrap();
    names.into_iter().zip(row.values().iter().cloned()).collect()
}

/// The columns that differ between two versions of a row, sorted.
fn changed(before: &[(String, Value)], after: &[(String, Value)]) -> Vec<String> {
    let mut c: Vec<String> = before.iter().zip(after).filter(|(b, a)| b.1 != a.1).map(|(b, _)| b.0.clone()).collect();
    c.sort();
    c
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn an_edited_category_is_saved_into_its_row_and_opens_again() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let food = cat(&book, "Alimentation");
    book.rename_category(food, "Nourriture").unwrap();
    book.set_category_hidden(food, true).unwrap();
    let bakery = book.add_category(food, "Boulangerie").unwrap();

    let back = money::save(&db, &book).unwrap();
    let reread = money::open(&back).unwrap();
    assert_eq!(reread.category(food), book.category(food));
    assert_eq!(reread.category(bakery), book.category(bakery));
    assert_eq!(reread.category(bakery).unwrap().parent, Some(food));

    // Only the edited columns changed (and Money's modified stamp); every
    // other column, known or not, keeps the value Money wrote.
    assert_eq!(changed(&row(&db, "CAT", "hcat", food), &row(&back, "CAT", "hcat", food)), ["dtSerial", "fHidden", "szFull"]);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn an_edited_payee_is_saved_into_its_row_and_opens_again() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let payee = book.payees()[0].id;
    book.rename_payee(payee, "Fournisseur renommé").unwrap();
    let added = book.payee_by_name("Boulangerie du Coin").unwrap();

    let back = money::save(&db, &book).unwrap();
    let reread = money::open(&back).unwrap();
    assert_eq!(reread.payee(payee), book.payee(payee));
    assert_eq!(reread.payee(added).map(|p| p.name.as_str()), Some("Boulangerie du Coin"));
    // Its mirror row in XPAY is there too.
    assert_eq!(row(&back, "XPAY", "hpay", added).iter().find(|c| c.0 == "hpay").unwrap().1.as_i32(), Some(added));

    assert_eq!(changed(&row(&db, "PAY", "hpay", payee), &row(&back, "PAY", "hpay", payee)), ["dtSerial", "szFull"]);
}
