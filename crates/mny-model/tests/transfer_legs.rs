//! The facts the model keeps about Transfers and investments: each Leg of a
//! Transfer is the Entered leg or the Mirror leg, and a transaction is an
//! investment when it carries a trade.

mod common;

use common::{cat, d, eur};
use mny_model::{AccountInput, AccountKind, Amount, Book, InvestAction, Leg, LineInput, Target, TradeInput, TxnInput};

/// A French book with a checking account and a savings account.
fn setup() -> (Book, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let checking = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let savings = b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    (b, checking, savings)
}

/// The account of each Leg in the book: (Entered legs, Mirror legs).
fn legs(b: &Book) -> (Vec<i32>, Vec<i32>) {
    let mut entered = Vec::new();
    let mut mirror = Vec::new();
    for t in b.transactions() {
        match t.leg() {
            Some(Leg::Entered) => entered.push(t.account),
            Some(Leg::Mirror) => mirror.push(t.account),
            None => {}
        }
        for s in t.splits.iter() {
            match s.leg() {
                Some(Leg::Entered) => entered.push(t.account),
                Some(Leg::Mirror) => mirror.push(t.account),
                None => {}
            }
        }
    }
    (entered, mirror)
}

#[test]
fn a_transfer_has_one_entered_leg_and_one_mirror_leg() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), eur(-200));
    t.target = Target::Transfer(sav);
    let id = b.add_transaction(&t).unwrap();
    assert_eq!(legs(&b), (vec![chk], vec![sav]));
    assert_eq!(b.txn(id).unwrap().leg(), Some(Leg::Entered));

    // Edited from the Entered leg: the roles stay.
    t.amount = eur(-250);
    b.update_transaction(id, &t).unwrap();
    assert_eq!(legs(&b), (vec![chk], vec![sav]));

    // Retargeted: the Mirror leg moves to the new account.
    let third = b.add_account(&AccountInput::new("Compte joint", AccountKind::Bank)).unwrap();
    t.target = Target::Transfer(third);
    b.update_transaction(id, &t).unwrap();
    assert_eq!(legs(&b), (vec![chk], vec![third]));

    // No longer a Transfer: no Leg left.
    t.target = Target::Category(cat(&b, "Divers"));
    b.update_transaction(id, &t).unwrap();
    assert_eq!(legs(&b), (vec![], vec![]));
    assert_eq!(b.txn(id).unwrap().leg(), None);

    t.target = Target::Transfer(sav);
    b.update_transaction(id, &t).unwrap();
    assert_eq!(legs(&b), (vec![chk], vec![sav]));
    b.delete_transaction(id).unwrap();
    assert_eq!(legs(&b), (vec![], vec![]));
}

#[test]
fn the_transfer_line_of_a_split_is_the_entered_leg() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 3, 3), Amount::ZERO);
    t.lines = vec![
        LineInput { target: Target::Transfer(sav), amount: eur(-300), memo: "capital".into() },
        LineInput { target: Target::Category(cat(&b, "Frais bancaires : Intérêts payés")), amount: eur(-20), memo: String::new() },
    ];
    let id = b.add_transaction(&t).unwrap();
    assert_eq!(legs(&b), (vec![chk], vec![sav]));
    let parent = b.txn(id).unwrap();
    assert_eq!(parent.leg(), None, "the split's parent is not a Leg");
    assert_eq!(parent.splits[1].leg(), None, "a category line is not a Leg");
}

#[test]
fn a_trade_is_an_investment_and_its_cash_movement_the_mirror_leg() {
    let (mut b, chk, _) = setup();
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(pea).unwrap();
    let mut fund = TxnInput::new(chk, d(2026, 1, 2), eur(-1_000));
    fund.target = Target::Transfer(cash);
    let funding = b.add_transaction(&fund).unwrap();
    assert!(!b.txn(funding).unwrap().is_investment());

    let sec = b.add_security("Air Liquide", "ai").unwrap();
    let buy = TradeInput {
        account: pea,
        date: d(2026, 1, 3),
        security: sec,
        action: InvestAction::Buy,
        quantity: 5.0,
        price: 150.0,
        commission: eur(2),
        amount: None,
        category: None,
        memo: String::new(),
    };
    let id = b.add_trade(&buy).unwrap();
    let trade = b.txn(id).unwrap();
    assert!(trade.is_investment());
    assert_eq!(trade.leg(), Some(Leg::Entered));
    let cash_leg = b.txn(trade.other_leg.unwrap()).unwrap();
    assert!(!cash_leg.is_investment());
    assert_eq!((cash_leg.account, cash_leg.leg()), (cash, Some(Leg::Mirror)));
    assert_eq!(legs(&b), (vec![chk, pea], vec![cash, cash]));

    // Shares added without cash: an investment, but no Transfer.
    let added = b.add_trade(&TradeInput { action: InvestAction::AddShares, ..buy }).unwrap();
    assert!(b.txn(added).unwrap().is_investment());
    assert_eq!(b.txn(added).unwrap().leg(), None);
}
