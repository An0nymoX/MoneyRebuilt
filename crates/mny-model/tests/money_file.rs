//! The Money file module: open a Book from a Money database and save a Book
//! into one (needs Money 2005's sample.mny: run with `--include-ignored`).

mod common;

use common::{d, eur, sample_db};
use mny_jet::{Database, Value};
use mny_model::money;
use std::collections::HashMap;

use mny_model::{AccountInput, AccountKind, Amount, Frequency, Leg, ScheduleEnd, ScheduleInput, Target, TxnInput};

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
    assert_eq!(reread.prices().get(&new), Some(&vec![(day, 42.5)]));
    assert_eq!(reread.info(), book.info());
    assert_eq!(reread.rates(), book.rates());
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn a_scheduled_series_that_has_run_its_course_opens_again_finished() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let chk = 2; // Compte courant
    let mut gym = TxnInput::new(chk, d(2004, 10, 1), eur(-30));
    gym.payee = "Salle de sport".into();
    let input = |end| ScheduleInput { txn: gym.clone(), frequency: Frequency::MONTHLY, start: d(2004, 10, 1), end, auto_enter: None };
    let done = book.add_scheduled(&input(ScheduleEnd::AfterCount(2))).unwrap();
    book.skip_occurrence(done).unwrap();
    book.skip_occurrence(done).unwrap();
    let running = book.add_scheduled(&ScheduleInput { auto_enter: Some(3), ..input(ScheduleEnd::OnDate(d(2005, 3, 1))) }).unwrap();
    book.skip_occurrence(running).unwrap();

    let back = money::save(&db, &book).unwrap();
    let reread = money::open(&back).unwrap();
    let series = |b: &mny_model::Book, id| b.scheduled().iter().find(|s| s.id == id).cloned().unwrap();
    let finished = series(&reread, done);
    assert!(finished.finished);
    assert_eq!(finished.next_date, None);
    assert_eq!(finished.auto_enter, None);
    let next = series(&reread, running);
    assert!(!next.finished);
    assert_eq!(next.next_date, Some(d(2004, 11, 1)));
    assert_eq!(next.auto_enter, Some(3));
}

/// A table's rows by their handle column: handle -> row.
fn rows_by(db: &Database, table: &str, key: &str) -> HashMap<i32, mny_jet::Row> {
    db.table(table).unwrap().rows(db).unwrap().into_iter().filter_map(|r| Some((r.get(key).as_i32()?, r))).collect()
}

fn grftt(r: &mny_jet::Row) -> i32 {
    r.get("grftt").as_i32().unwrap_or(0)
}

const TRANSFER_TO: i32 = 0x04;
const INVESTMENT: i32 = 0x10;

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn the_typed_facts_agree_with_moneys_bits_on_the_sample() {
    let db = sample_db();
    let book = money::open(&db).unwrap();
    let trn = rows_by(&db, "TRN", "htrn");
    let templates = book.scheduled().iter().map(|s| &s.template);
    let mut legs = 0;
    for t in book.transactions().iter().chain(templates) {
        let bits = grftt(&trn[&t.id]);
        assert_eq!(t.is_investment(), bits & INVESTMENT != 0, "transaction {}", t.id);
        if let Some(leg) = t.leg() {
            assert_eq!(leg == Leg::Mirror, bits & TRANSFER_TO != 0, "transaction {}", t.id);
            legs += 1;
        }
        for s in t.splits.iter().filter(|s| s.leg().is_some()) {
            assert_eq!(s.leg() == Some(Leg::Mirror), grftt(&trn[&s.id]) & TRANSFER_TO != 0, "split line {}", s.id);
            legs += 1;
        }
    }
    assert!(legs > 40, "the sample has Transfers: {legs} Legs");
    assert!(book.transactions().iter().any(|t| t.leg() == Some(Leg::Mirror)));
    assert!(book.transactions().iter().any(|t| t.is_investment()));
    let watch: Vec<&str> = book.accounts().iter().filter(|a| a.is_watch_list()).map(|a| a.name.as_str()).collect();
    assert_eq!(watch, ["Placements et indices à suivre"]);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn new_rows_get_moneys_bits_from_the_facts_and_keep_the_rest_from_a_typical_row() {
    let db = sample_db();
    let mut book = money::open(&db).unwrap();
    let (chk, livret) = (2, 3); // Compte courant, Livret A
    let mut t = TxnInput::new(chk, d(2004, 9, 10), eur(-150));
    t.target = Target::Transfer(livret);
    let entered = book.add_transaction(&t).unwrap();
    let mirror = book.txn(entered).unwrap().other_leg.unwrap();
    let series = book.scheduled()[0].id;
    let edited_template = book.scheduled()[0].template.id;
    book.skip_occurrence(series).unwrap();
    let mut rent = TxnInput::new(chk, d(2004, 10, 1), eur(-500));
    rent.payee = "Agence".into();
    let new_series = book
        .add_scheduled(&ScheduleInput { txn: rent, frequency: Frequency::MONTHLY, start: d(2004, 10, 1), end: ScheduleEnd::Never, auto_enter: None })
        .unwrap();

    let back = money::save(&db, &book).unwrap();
    let trn = rows_by(&back, "TRN", "htrn");
    assert_eq!(grftt(&trn[&entered]), 0x02, "Entered leg");
    assert_eq!(grftt(&trn[&mirror]), 0x06, "Mirror leg");
    let xfer: Vec<(i32, i32)> = back
        .table("TRN_XFER")
        .unwrap()
        .rows(&back)
        .unwrap()
        .iter()
        .filter_map(|r| Some((r.get("htrnFrom").as_i32()?, r.get("htrnLink").as_i32()?)))
        .collect();
    assert!(xfer.contains(&(mirror, entered)), "TRN_XFER links the Mirror leg to the Entered leg");
    // An edited row keeps its bits; the status Money keeps on a series
    // (unknown to MoneyRebuilt) stays as the row had it, and a new series
    // takes the status of a typical row.
    assert_eq!(grftt(&trn[&edited_template]), grftt(&rows_by(&db, "TRN", "htrn")[&edited_template]));
    let (before, after) = (rows_by(&db, "BILL", "hbill"), rows_by(&back, "BILL", "hbill"));
    assert_eq!(after[&series].get("st"), before[&series].get("st"));
    assert!(before.values().all(|r| r.get("st").as_i32() == Some(3)));
    assert_eq!(after[&new_series].get("st").as_i32(), Some(3));
    let reread = money::open(&back).unwrap();
    assert_eq!(reread.txn(mirror).unwrap().leg(), Some(Leg::Mirror));
    assert_eq!(reread.txn(entered).unwrap().leg(), Some(Leg::Entered));
}
