//! Cash-flow forecast.

use mny_model::forecast::{default_accounts, forecast};
use mny_model::{AccountInput, AccountKind, Amount, Book, Frequency, NaiveDate, ScheduleEnd, ScheduleInput, Target, TxnInput};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn bill(book: &mut Book, account: i32, start: NaiveDate, units: i64, payee: &str, target: Target, end: ScheduleEnd) {
    let mut t = TxnInput::new(account, start, Amount::from_units(units));
    t.payee = payee.into();
    t.target = target;
    book.add_scheduled(&ScheduleInput { txn: t, frequency: Frequency::MONTHLY, start, end, auto_enter: None }).unwrap();
}

/// Checking 1 000 €, savings 0; today = 2026-11-08.
fn setup() -> (Book, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = Amount::from_units(1000);
    let chk = b.add_account(&chk).unwrap();
    let sav = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    // A past transaction, and one dated in the future.
    b.add_transaction(&TxnInput::new(chk, d(2026, 11, 2), Amount::from_units(-100))).unwrap();
    let mut later = TxnInput::new(chk, d(2026, 11, 20), Amount::from_units(-50));
    later.payee = "Garage".into();
    b.add_transaction(&later).unwrap();
    // Rent on the 5th (the November one is overdue), salary on the 25th,
    // 300 € to savings on the 28th for two months.
    bill(&mut b, chk, d(2026, 11, 5), -800, "Loyer", Target::None, ScheduleEnd::Never);
    bill(&mut b, chk, d(2026, 11, 25), 1500, "Salaire", Target::None, ScheduleEnd::Never);
    bill(&mut b, chk, d(2026, 11, 28), -300, "Épargne", Target::Transfer(sav), ScheduleEnd::AfterCount(2));
    (b, chk, sav)
}

#[test]
fn projects_bills_transfers_and_future_entries() {
    let (b, chk, _) = setup();
    let today = d(2026, 11, 8);
    let f = forecast(&b, &[chk], today, d(2027, 1, 31));
    assert_eq!(f.opening, Amount::from_units(900));
    // The overdue rent counts today.
    let first = &f.events[0].0;
    assert!(first.overdue && first.date == today && first.amount == Amount::from_units(-800));
    assert_eq!(f.balance_on(today), Amount::from_units(100));
    assert_eq!(f.balance_on(d(2026, 11, 20)), Amount::from_units(50)); // garage
    assert_eq!(f.balance_on(d(2026, 11, 25)), Amount::from_units(1550)); // salary
    assert_eq!(f.balance_on(d(2026, 11, 28)), Amount::from_units(1250)); // savings
    assert_eq!(f.balance_on(d(2026, 12, 5)), Amount::from_units(450)); // rent
    assert_eq!(f.balance_on(d(2027, 1, 31)), Amount::from_units(450 + 1500 - 300 - 800 + 1500));
    // Only two savings transfers.
    assert_eq!(f.events.iter().filter(|(e, _)| e.label == "Épargne").count(), 2);
    assert_eq!(f.lowest, (d(2026, 11, 20), Amount::from_units(50)));
    assert_eq!(f.first_negative, None);
}

#[test]
fn transfers_between_selected_accounts_cancel_out() {
    let (b, chk, sav) = setup();
    let f = forecast(&b, &[chk, sav], d(2026, 11, 8), d(2027, 1, 31));
    let only_chk = forecast(&b, &[chk], d(2026, 11, 8), d(2027, 1, 31));
    // The savings transfers move money within the selection.
    assert_eq!(f.balance_on(d(2027, 1, 31)) - only_chk.balance_on(d(2027, 1, 31)), Amount::from_units(600));
    assert_eq!(default_accounts(&b), vec![chk, sav]);
}

#[test]
fn warns_before_the_balance_goes_negative() {
    let (mut b, chk, _) = setup();
    bill(&mut b, chk, d(2026, 11, 15), -400, "Impôts", Target::None, ScheduleEnd::AfterCount(1));
    let f = forecast(&b, &[chk], d(2026, 11, 8), d(2026, 12, 31));
    assert_eq!(f.first_negative, Some(d(2026, 11, 15)));
    assert_eq!(f.lowest, (d(2026, 11, 20), Amount::from_units(-350)));
}
