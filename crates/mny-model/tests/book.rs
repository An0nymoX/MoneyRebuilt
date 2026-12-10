//! Book's read accessors and named queries, driven from an empty book.

mod common;

use common::{d, eur};
use mny_model::{AccountInput, AccountKind, Book, Frequency, ScheduleEnd, ScheduleInput, TxnInput};

/// A French book with one checking account.
fn setup() -> (Book, i32) {
    let mut b = Book::new_empty(0x040C);
    let checking = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    (b, checking)
}

fn rent(acct: i32) -> ScheduleInput {
    let mut t = TxnInput::new(acct, d(2026, 1, 5), eur(-650));
    t.payee = "Propriétaire".into();
    ScheduleInput { txn: t, frequency: Frequency::MONTHLY, start: d(2026, 1, 5), end: ScheduleEnd::Never, auto_enter: None }
}

#[test]
fn a_transaction_dated_before_every_other_keeps_every_lookup_by_id_right() {
    let (mut b, chk) = setup();
    let jan = b.add_transaction(&TxnInput::new(chk, d(2026, 1, 10), eur(-10))).unwrap();
    let feb = b.add_transaction(&TxnInput::new(chk, d(2026, 2, 10), eur(-20))).unwrap();

    let older = b.add_transaction(&TxnInput::new(chk, d(2025, 12, 1), eur(-30))).unwrap();

    let order: Vec<_> = b.transactions().iter().map(|t| t.id).collect();
    assert_eq!(order, vec![older, jan, feb], "sorted by date");
    assert_eq!(b.txn(older).unwrap().amount, eur(-30));
    assert_eq!(b.txn(jan).unwrap().amount, eur(-10));
    assert_eq!(b.txn(feb).unwrap().amount, eur(-20));
}

#[test]
fn scheduled_transaction_is_found_by_id() {
    let (mut b, chk) = setup();
    assert!(b.scheduled_by_id(1).is_none());
    let rent_id = b.add_scheduled(&rent(chk)).unwrap();
    let mut salary = rent(chk);
    salary.txn.amount = eur(2_000);
    let salary_id = b.add_scheduled(&salary).unwrap();

    assert_eq!(b.scheduled_by_id(rent_id).unwrap().template.amount, eur(-650));
    assert_eq!(b.scheduled_by_id(salary_id).unwrap().template.amount, eur(2_000));
    b.delete_scheduled(rent_id).unwrap();
    assert!(b.scheduled_by_id(rent_id).is_none());
}

#[test]
fn budget_is_found_by_id() {
    let (mut b, _) = setup();
    let home = b.add_budget("Maison", None).unwrap();
    let holidays = b.add_budget("Vacances", None).unwrap();

    assert_eq!(b.budget_by_id(home).unwrap().name, "Maison");
    assert_eq!(b.budget_by_id(holidays).unwrap().name, "Vacances");
    b.delete_budget(home).unwrap();
    assert!(b.budget_by_id(home).is_none());
}

#[test]
fn every_collection_can_be_read() {
    let (mut b, chk) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-42));
    t.payee = "Carrefour".into();
    b.add_transaction(&t).unwrap();
    b.add_scheduled(&rent(chk)).unwrap();
    b.add_budget("Maison", None).unwrap();
    let air = b.add_security("Air Liquide", "AI").unwrap();
    b.set_price(air, d(2026, 1, 1), 150.0).unwrap();

    assert_eq!(b.accounts().iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Compte courant"]);
    assert!(b.categories().iter().any(|c| c.name == "Alimentation"));
    assert!(b.payees().iter().any(|p| p.name == "Carrefour"));
    assert!(b.currencies().iter().any(|c| c.iso == "EUR"));
    assert!(b.transactions().iter().any(|t| t.amount == eur(-42)));
    assert_eq!(b.scheduled().len(), 1);
    assert_eq!(b.budgets().iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Maison"]);
    assert_eq!(b.securities().iter().map(|s| s.symbol.as_str()).collect::<Vec<_>>(), ["AI"]);
    assert_eq!(b.prices().get(&air).map(Vec::len), Some(1));
    assert!(b.rates().is_empty());
}

#[test]
fn price_history_of_a_security_is_sorted_by_date() {
    let (mut b, _) = setup();
    let air = b.add_security("Air Liquide", "AI").unwrap();
    let total = b.add_security("TotalEnergies", "TTE").unwrap();
    assert!(b.prices_of(air).is_empty());

    b.set_price(air, d(2026, 3, 1), 170.0).unwrap();
    b.set_price(air, d(2026, 1, 1), 150.0).unwrap();
    b.set_price(total, d(2026, 2, 1), 60.0).unwrap();

    assert_eq!(b.prices_of(air), [(d(2026, 1, 1), 150.0), (d(2026, 3, 1), 170.0)]);
    assert_eq!(b.prices_of(total), [(d(2026, 2, 1), 60.0)]);
}

#[test]
fn file_info_is_read_through_an_accessor() {
    let (b, _) = setup();
    assert_eq!(b.info().lcid, Some(0x040C));
    assert!(b.info().default_currency.is_some_and(|c| b.currency(c).is_some()));
}
