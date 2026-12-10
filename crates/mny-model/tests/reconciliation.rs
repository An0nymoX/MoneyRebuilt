//! A Reconciliation matches an account against one statement: it ticks the
//! transactions on the statement, answers the opening balance, the cleared
//! total and the difference, and finishing it marks the ticked ones
//! Reconciled. The account balances query agrees with it.

mod common;

use common::{d, eur, reconcile};
use mny_model::reconcile::Reconciliation;
use mny_model::{AccountInput, AccountKind, Book, Status, TxnInput};

/// Checking (1 000 € opening) with a Reconciled 100 € rent, a Cleared 42 €
/// grocery bill, and an uncleared 80 € power bill; savings has a Cleared
/// 7 € fee. Returns the book, checking, and the three checking ids.
fn setup() -> (Book, i32, [i32; 3], i32) {
    let mut b = Book::new_empty(0x040C);
    let mut a = AccountInput::new("Compte courant", AccountKind::Bank);
    a.opening_balance = eur(1_000);
    let chk = b.add_account(&a).unwrap();
    let mut s = AccountInput::new("Livret A", AccountKind::Bank);
    s.opening_balance = eur(500);
    let sav = b.add_account(&s).unwrap();
    let mut add = |acct, day, amount, payee: &str, status| {
        let mut t = TxnInput::new(acct, d(2026, 1, day), eur(amount));
        t.payee = payee.into();
        t.status = status;
        b.add_transaction(&t).unwrap()
    };
    let rent = add(chk, 2, -100, "Loyer", Status::Cleared);
    let food = add(chk, 5, -42, "Carrefour", Status::Cleared);
    let power = add(chk, 9, -80, "EDF", Status::Uncleared);
    let fee = add(sav, 6, -7, "Banque", Status::Cleared);
    reconcile(&mut b, &[rent]);
    (b, chk, [rent, food, power], fee)
}

#[test]
fn starting_ticks_the_cleared_transactions() {
    let (b, chk, [rent, food, power], _) = setup();
    let r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(778));
    assert!(r.is_ticked(food));
    assert!(!r.is_ticked(power));
    assert!(!r.is_ticked(rent), "a Reconciled transaction is already in the opening balance");
    assert_eq!(r.opening_balance(&b), eur(900));
    assert_eq!(r.cleared_total(&b), eur(858));
    assert_eq!(r.difference(&b), eur(778 - 858));
}

#[test]
fn the_difference_follows_the_ticks() {
    let (b, chk, [_, food, power], _) = setup();
    let mut r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(778));
    r.tick(&b, power).unwrap();
    assert_eq!((r.cleared_total(&b), r.difference(&b)), (eur(778), eur(0)));
    r.untick(food);
    assert!(!r.is_ticked(food));
    assert_eq!((r.cleared_total(&b), r.difference(&b)), (eur(820), eur(-42)));
}

#[test]
fn ticking_another_accounts_or_a_reconciled_transaction_is_refused() {
    let (b, chk, [rent, _, _], fee) = setup();
    let mut r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(778));
    let before = r.clone();
    assert!(r.tick(&b, fee).is_err(), "not in the account");
    assert!(r.tick(&b, rent).is_err(), "already Reconciled");
    assert!(r.tick(&b, 9_999).is_err(), "unknown");
    assert_eq!(r, before);
}

#[test]
fn finishing_with_a_difference_is_refused() {
    let (mut b, chk, [rent, food, power], _) = setup();
    let r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(778));
    assert!(r.finish(&mut b).is_err());
    let statuses: Vec<Status> = [rent, food, power].iter().map(|&id| b.txn(id).unwrap().status).collect();
    assert_eq!(statuses, [Status::Reconciled, Status::Cleared, Status::Uncleared]);
}

#[test]
fn finishing_at_zero_marks_exactly_the_ticked_transactions_reconciled() {
    let (mut b, chk, [_, food, power], fee) = setup();
    let mut r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(820));
    r.untick(food);
    r.tick(&b, power).unwrap();
    assert_eq!(r.finish(&mut b), Ok(1));
    assert_eq!(b.txn(power).unwrap().status, Status::Reconciled);
    assert_eq!(b.txn(food).unwrap().status, Status::Cleared, "not ticked, so not on this statement");
    assert_eq!(b.txn(fee).unwrap().status, Status::Cleared, "another account");
    assert_eq!(b.balances(chk).reconciled, eur(820));
}

#[test]
fn the_balances_agree_with_a_new_reconciliation() {
    let (b, chk, _, _) = setup();
    let bal = b.balances(chk);
    assert_eq!((bal.current, bal.cleared, bal.reconciled), (eur(778), eur(858), eur(900)));
    let r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(0));
    assert_eq!(r.opening_balance(&b), bal.reconciled);
    assert_eq!(r.cleared_total(&b), bal.cleared, "the register's cleared balance and the dialog's agree");
}

#[test]
fn postponing_marks_the_ticked_transactions_cleared() {
    let (mut b, chk, [rent, food, power], _) = setup();
    let mut r = Reconciliation::start(&b, chk, d(2026, 1, 31), eur(0));
    r.tick(&b, power).unwrap();
    assert_eq!(r.postpone(&mut b), Ok(1), "only the uncleared one changes");
    let statuses: Vec<Status> = [rent, food, power].iter().map(|&id| b.txn(id).unwrap().status).collect();
    assert_eq!(statuses, [Status::Reconciled, Status::Cleared, Status::Cleared]);
}
