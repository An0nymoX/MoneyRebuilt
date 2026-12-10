//! Reconciled is final: only an explicit Unreconcile takes a transaction
//! back to Cleared, and nothing else may move the reconciled balance.

mod common;

use common::{d, eur, reconcile};
use mny_model::edit::EditError;
use mny_model::{AccountInput, AccountKind, Amount, Book, LineInput, Status, Target, TxnInput};

/// A French book with a checking account (1 000 €) and savings (500 €).
fn setup() -> (Book, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let mut a = AccountInput::new("Compte courant", AccountKind::Bank);
    a.opening_balance = eur(1_000);
    let checking = b.add_account(&a).unwrap();
    let mut s = AccountInput::new("Livret A", AccountKind::Bank);
    s.opening_balance = eur(500);
    let savings = b.add_account(&s).unwrap();
    (b, checking, savings)
}

/// A 42 € grocery purchase in checking, Reconciled.
fn reconciled_purchase(b: &mut Book, chk: i32) -> i32 {
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-42));
    t.payee = "Carrefour".into();
    let id = b.add_transaction(&t).unwrap();
    reconcile(b, &[id]);
    id
}

#[test]
fn a_reconciled_transaction_keeps_its_status() {
    let (mut b, chk, _) = setup();
    let id = reconciled_purchase(&mut b, chk);
    assert_eq!(b.set_status(id, Status::Cleared), Err(EditError::Reconciled));
    assert_eq!(b.txn(id).unwrap().status, Status::Reconciled);
}

#[test]
fn a_reconciled_transaction_keeps_its_amount_account_and_status_in_an_edit() {
    let (mut b, chk, sav) = setup();
    let id = reconciled_purchase(&mut b, chk);
    let before = b.input_for(id).unwrap();

    let mut amount = before.clone();
    amount.amount = eur(-43);
    let mut account = before.clone();
    account.account = sav;
    let mut status = before.clone();
    status.status = Status::Cleared;
    for edit in [amount, account, status] {
        assert_eq!(b.update_transaction(id, &edit), Err(EditError::Reconciled));
    }
    assert_eq!(b.input_for(id).unwrap(), before);
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(958), eur(500)));
}

#[test]
fn payee_category_memo_and_number_stay_editable_when_reconciled() {
    let (mut b, chk, _) = setup();
    let id = reconciled_purchase(&mut b, chk);
    let mut edit = b.input_for(id).unwrap();
    edit.payee = "Monoprix".into();
    edit.target = Target::Category(b.category_from_path("Alimentation : Courses").unwrap());
    edit.memo = "pain".into();
    edit.number = "12".into();
    b.update_transaction(id, &edit).unwrap();
    assert_eq!(b.input_for(id).unwrap(), edit);
    assert_eq!(b.txn(id).unwrap().status, Status::Reconciled);
}

#[test]
fn deleting_a_reconciled_transaction_is_refused() {
    let (mut b, chk, _) = setup();
    let id = reconciled_purchase(&mut b, chk);
    assert_eq!(b.delete_transaction(id), Err(EditError::Reconciled));
    assert!(b.txn(id).is_some());
    b.unreconcile(id).unwrap();
    b.delete_transaction(id).unwrap();
    assert!(b.txn(id).is_none());
}

#[test]
fn a_transfer_whose_mirror_leg_is_reconciled_is_protected() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), eur(-200));
    t.target = Target::Transfer(sav);
    let id = b.add_transaction(&t).unwrap();
    let mirror = b.txn(id).unwrap().other_leg.unwrap();
    reconcile(&mut b, &[mirror]);
    assert_eq!(b.reconciled_legs(id), vec![mirror]);

    let mut more = b.input_for(id).unwrap();
    more.amount = eur(-250);
    assert_eq!(b.update_transaction(id, &more), Err(EditError::Reconciled));
    let mut elsewhere = b.input_for(id).unwrap();
    elsewhere.target = Target::None;
    assert_eq!(b.update_transaction(id, &elsewhere), Err(EditError::Reconciled));
    assert_eq!(b.delete_transaction(id), Err(EditError::Reconciled));
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(800), eur(700)));

    // The entered leg's own status is free: it is not reconciled.
    let mut cleared = b.input_for(id).unwrap();
    cleared.status = Status::Cleared;
    cleared.memo = "épargne".into();
    b.update_transaction(id, &cleared).unwrap();
    assert_eq!(b.txn(mirror).unwrap().status, Status::Reconciled);

    b.unreconcile(mirror).unwrap();
    b.update_transaction(id, &more).unwrap();
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(750), eur(750)));
    assert_eq!(b.txn(mirror).unwrap().status, Status::Cleared);
}

#[test]
fn a_split_whose_transfer_leg_is_reconciled_is_protected() {
    let (mut b, chk, sav) = setup();
    let food = b.category_from_path("Alimentation : Courses").unwrap();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), Amount::ZERO);
    t.lines = vec![
        LineInput { target: Target::Category(food), amount: eur(-30), memo: String::new() },
        LineInput { target: Target::Transfer(sav), amount: eur(-100), memo: String::new() },
    ];
    let id = b.add_transaction(&t).unwrap();
    let leg = b.txn(id).unwrap().splits[1].other_leg.unwrap();
    reconcile(&mut b, &[leg]);

    let mut edit = b.input_for(id).unwrap();
    edit.lines[1].amount = eur(-120);
    assert_eq!(b.update_transaction(leg, &edit), Err(EditError::Reconciled));
    assert_eq!(b.delete_transaction(id), Err(EditError::Reconciled));
    // The category line moves only the checking account, which is not reconciled.
    let mut food_only = b.input_for(id).unwrap();
    food_only.lines[0].amount = eur(-35);
    b.update_transaction(id, &food_only).unwrap();
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(865), eur(600)));
}

#[test]
fn bulk_status_change_and_delete_skip_reconciled_ones_and_count_them() {
    let (mut b, chk, _) = setup();
    let open = b.add_transaction(&TxnInput::new(chk, d(2026, 1, 4), eur(-10))).unwrap();
    let done: Vec<i32> = (0..3).map(|_| reconciled_purchase(&mut b, chk)).collect();
    let all: Vec<i32> = std::iter::once(open).chain(done.iter().copied()).collect();

    let r = b.bulk_set_status(&all, Status::Cleared).unwrap();
    assert_eq!((r.changed, r.reconciled), (1, 3));
    assert!(done.iter().all(|&id| b.txn(id).unwrap().status == Status::Reconciled));

    let r = b.bulk_delete(&all).unwrap();
    assert_eq!((r.changed, r.reconciled), (1, 3));
    assert!(b.txn(open).is_none());
    assert!(done.iter().all(|&id| b.txn(id).is_some()));
}

#[test]
fn unreconcile_puts_it_back_to_cleared_and_frees_it() {
    let (mut b, chk, _) = setup();
    let id = reconciled_purchase(&mut b, chk);
    b.unreconcile(id).unwrap();
    assert_eq!(b.txn(id).unwrap().status, Status::Cleared);
    b.set_status(id, Status::Uncleared).unwrap();
    assert_eq!(b.txn(id).unwrap().status, Status::Uncleared);
}

#[test]
fn only_a_reconciled_transaction_can_be_unreconciled() {
    let (mut b, chk, _) = setup();
    let id = b.add_transaction(&TxnInput::new(chk, d(2026, 1, 5), eur(-42))).unwrap();
    assert!(matches!(b.unreconcile(id), Err(EditError::Invalid(_))));
    assert_eq!(b.txn(id).unwrap().status, Status::Uncleared);
}

#[test]
fn setting_the_status_to_reconciled_is_refused() {
    let (mut b, chk, _) = setup();
    let id = b.add_transaction(&TxnInput::new(chk, d(2026, 1, 5), eur(-42))).unwrap();
    assert_eq!(b.set_status(id, Status::Reconciled), Err(EditError::NeedsReconciliation));
    assert_eq!(b.txn(id).unwrap().status, Status::Uncleared);
}

#[test]
fn adding_or_editing_a_transaction_as_reconciled_is_refused() {
    let (mut b, chk, _) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-42));
    t.status = Status::Reconciled;
    assert_eq!(b.add_transaction(&t), Err(EditError::NeedsReconciliation));
    assert!(b.transactions().is_empty());

    t.status = Status::Cleared;
    let id = b.add_transaction(&t).unwrap();
    t.status = Status::Reconciled;
    assert_eq!(b.update_transaction(id, &t), Err(EditError::NeedsReconciliation));
    assert_eq!(b.txn(id).unwrap().status, Status::Cleared);
}

#[test]
fn bulk_status_change_to_reconciled_is_refused() {
    let (mut b, chk, _) = setup();
    let id = b.add_transaction(&TxnInput::new(chk, d(2026, 1, 5), eur(-42))).unwrap();
    assert_eq!(b.bulk_set_status(&[id], Status::Reconciled), Err(EditError::NeedsReconciliation));
    assert_eq!(b.txn(id).unwrap().status, Status::Uncleared);
}
