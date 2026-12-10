//! Editing operations: invariants of transfers, splits, schedules, budgets,
//! categories, payees, investments, and the native file format.

mod common;

use common::{cat, d, eur};
use mny_model::edit::EditError;
use mny_model::performance::open_positions;
use mny_model::report::{AccountFilter, Period, budget_report};
use mny_model::{
    AccountInput, AccountKind, Amount, Book, Frequency, InvestAction, LineInput, ScheduleEnd, ScheduleInput, Status, Target, TradeInput, TxnInput,
    store,
};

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

#[test]
fn simple_transaction_and_payee_creation() {
    let (mut b, chk, _) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-42));
    t.payee = "Carrefour".into();
    t.target = Target::Category(cat(&b, "Alimentation : Courses"));
    let id = b.add_transaction(&t).unwrap();
    assert_eq!(b.balance(chk), eur(958));
    assert_eq!(b.payee_name(b.txn(id).unwrap().payee), "Carrefour");
    // Same payee, different case: reused, not duplicated.
    t.payee = "carrefour".into();
    b.add_transaction(&t).unwrap();
    assert_eq!(b.payees().len(), 1);
    assert_eq!(b.balance(chk), eur(916));
}

#[test]
fn transfer_legs_stay_in_sync() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), eur(-200));
    t.target = Target::Transfer(sav);
    let id = b.add_transaction(&t).unwrap();
    let leg = b.txn(id).unwrap().other_leg.unwrap();
    assert_eq!(b.txn(leg).unwrap().other_leg, Some(id));
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(800), eur(700)));

    // Edit the amount from the savings side: both legs follow, ids kept.
    b.set_status(leg, Status::Cleared).unwrap();
    let mut from_savings = b.input_for(leg).unwrap();
    assert_eq!(from_savings.account, sav);
    from_savings.amount = eur(250);
    b.update_transaction(leg, &from_savings).unwrap();
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(750), eur(750)));
    assert_eq!(b.txn(leg).unwrap().status, Status::Cleared, "status of the edited leg is kept");
    assert!(b.txn(id).is_some(), "the other leg keeps its id");

    // Deleting from either side removes both legs.
    b.delete_transaction(id).unwrap();
    assert!(b.transactions().is_empty());
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(1_000), eur(500)));
}

#[test]
fn retargeting_a_transfer_moves_the_other_leg() {
    let (mut b, chk, sav) = setup();
    let third = b.add_account(&AccountInput::new("Compte joint", AccountKind::Bank)).unwrap();
    let mut t = TxnInput::new(chk, d(2026, 2, 1), eur(-100));
    t.target = Target::Transfer(sav);
    let id = b.add_transaction(&t).unwrap();
    t.target = Target::Transfer(third);
    b.update_transaction(id, &t).unwrap();
    assert_eq!(b.balance(sav), eur(500));
    assert_eq!(b.balance(third), eur(100));
    assert_eq!(b.transactions().len(), 2);
    // And back to a plain category: the leg disappears.
    t.target = Target::Category(cat(&b, "Divers"));
    b.update_transaction(id, &t).unwrap();
    assert_eq!(b.transactions().len(), 1);
    assert_eq!(b.balance(third), Amount::ZERO);
}

#[test]
fn split_with_a_transfer_line() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 3, 3), Amount::ZERO);
    t.payee = "Banque".into();
    t.lines = vec![
        LineInput { target: Target::Transfer(sav), amount: eur(-300), memo: "capital".into() },
        LineInput { target: Target::Category(cat(&b, "Frais bancaires : Intérêts payés")), amount: eur(-20), memo: String::new() },
    ];
    let id = b.add_transaction(&t).unwrap();
    let p = b.txn(id).unwrap();
    assert_eq!(p.amount, eur(-320), "parent total = sum of lines");
    let leg = p.splits[0].other_leg.unwrap();
    assert_eq!(b.txn(leg).unwrap().split_parent, Some(id));
    assert_eq!(b.editable_root(leg), Some(id), "the leg is edited through its parent");
    assert_eq!((b.balance(chk), b.balance(sav)), (eur(680), eur(800)));
    // Interest counts as spending; the transfer line does not.
    let lines = mny_model::report::category_lines(b.txn(id).unwrap());
    assert_eq!(lines.len(), 1);
    // Deleting through the leg removes the whole payment.
    b.delete_transaction(leg).unwrap();
    assert!(b.transactions().is_empty());
}

#[test]
fn cross_currency_transfer_needs_rate_or_amount() {
    let (mut b, chk, _) = setup();
    let mut usd = AccountInput::new("US account", AccountKind::Bank);
    usd.currency = Some(2);
    let us = b.add_account(&usd).unwrap();
    let mut t = TxnInput::new(chk, d(2026, 1, 1), eur(-100));
    t.target = Target::Transfer(us);
    assert!(matches!(b.add_transaction(&t), Err(EditError::Invalid(_))));
    t.transfer_amount = Some(Amount::from_units(108));
    b.add_transaction(&t).unwrap();
    assert_eq!(b.balance(us), Amount::from_units(108));
    b.set_rate(1, 2, d(2026, 1, 1), 1.10).unwrap();
    t.transfer_amount = None;
    b.add_transaction(&t).unwrap();
    assert_eq!(b.balance(us), Amount::from_units(218));
}

#[test]
fn failed_edit_restores_the_transaction() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), eur(-50));
    t.target = Target::Transfer(sav);
    let id = b.add_transaction(&t).unwrap();
    let before = b.transactions().len();
    t.target = Target::Transfer(chk); // invalid: same account
    assert!(b.update_transaction(id, &t).is_err());
    assert_eq!(b.transactions().len(), before);
    assert_eq!(b.balance(sav), eur(550));
}

#[test]
fn autocomplete_from_last_payee_transaction() {
    let (mut b, chk, _) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-61));
    t.payee = "EDF".into();
    t.target = Target::Category(cat(&b, "Factures : Électricité"));
    b.add_transaction(&t).unwrap();
    let guess = b.last_for_payee("edf", chk).unwrap();
    assert_eq!(guess.amount, eur(-61));
    assert_eq!(guess.target, Target::Category(cat(&b, "Factures : Électricité")));
}

#[test]
fn accounts_lifecycle() {
    let (mut b, chk, _) = setup();
    assert!(b.add_account(&AccountInput::new("compte COURANT", AccountKind::Bank)).is_err(), "unique names");
    // An investment account comes with its cash account.
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(pea).unwrap();
    assert_eq!(b.account(cash).unwrap().name, "PEA (Liquidités)");
    assert_eq!(b.cash_owner(cash), Some(pea));
    // An account with transactions can be closed, not deleted.
    b.add_transaction(&TxnInput::new(chk, d(2026, 1, 1), eur(-1))).unwrap();
    assert!(b.delete_account(chk).is_err());
    b.set_account_closed(chk, true).unwrap();
    assert!(b.account(chk).unwrap().closed);
    b.delete_account(pea).unwrap();
    assert!(b.account(cash).is_none(), "the cash account goes with it");
    // Renaming keeps the opening balance editable.
    let mut edit = AccountInput::from_account(b.account(chk).unwrap());
    edit.name = "Compte principal".into();
    edit.opening_balance = eur(2_000);
    b.update_account(chk, &edit).unwrap();
    assert_eq!(b.balance(chk), eur(1_999));
}

#[test]
fn categories_add_move_delete() {
    let (mut b, chk, _) = setup();
    let food = cat(&b, "Alimentation");
    let bakery = b.add_category(food, "Boulangerie").unwrap();
    assert_eq!(b.category_path(bakery), "Alimentation : Boulangerie");
    assert!(b.add_category(food, "boulangerie").is_err(), "no duplicate siblings");
    let mut t = TxnInput::new(chk, d(2026, 1, 2), eur(-3));
    t.target = Target::Category(bakery);
    let id = b.add_transaction(&t).unwrap();
    // Move under another parent: levels follow.
    let leisure = cat(&b, "Loisirs");
    b.move_category(bakery, leisure).unwrap();
    assert_eq!(b.category_path(bakery), "Loisirs : Boulangerie");
    assert!(b.move_category(leisure, bakery).is_err(), "no cycles");
    // Delete with reassignment.
    b.delete_category(bakery, Some(food)).unwrap();
    assert_eq!(b.txn(id).unwrap().category, Some(food));
    assert!(b.category(bakery).is_none());
}

#[test]
fn payees_rename_merge_delete() {
    let (mut b, chk, _) = setup();
    for p in ["Lidl", "LIDL France", "Aldi"] {
        let mut t = TxnInput::new(chk, d(2026, 1, 2), eur(-10));
        t.payee = p.into();
        b.add_transaction(&t).unwrap();
    }
    let id = |b: &Book, n: &str| b.payees().iter().find(|p| p.name == n).unwrap().id;
    assert!(b.rename_payee(id(&b, "LIDL France"), "lidl").is_err());
    b.merge_payees(id(&b, "LIDL France"), id(&b, "Lidl")).unwrap();
    assert_eq!(b.payees().len(), 2);
    assert_eq!(b.transactions().iter().filter(|t| b.payee_name(t.payee) == "Lidl").count(), 2);
    b.delete_payee(id(&b, "Aldi")).unwrap();
    assert_eq!(b.transactions().iter().filter(|t| t.payee.is_none()).count(), 1);
}

#[test]
fn bills_record_skip_and_finish() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-650));
    t.payee = "Propriétaire".into();
    t.target = Target::Category(cat(&b, "Logement : Loyer"));
    let input = ScheduleInput { txn: t, frequency: Frequency::MONTHLY, start: d(2026, 1, 5), end: ScheduleEnd::AfterCount(3), auto_enter: None };
    let id = b.add_scheduled(&input).unwrap();
    let s = |b: &Book| b.scheduled().iter().find(|s| s.id == id).unwrap().clone();
    assert_eq!(s(&b).next_date, Some(d(2026, 1, 5)));
    // Record the first occurrence with an edited amount.
    let mut occ = b.next_occurrence_input(id).unwrap();
    occ.amount = eur(-655);
    b.record_occurrence(id, &occ).unwrap();
    assert_eq!(b.balance(chk), eur(345));
    assert_eq!(s(&b).next_date, Some(d(2026, 2, 5)));
    b.skip_occurrence(id).unwrap();
    assert_eq!(s(&b).next_date, Some(d(2026, 3, 5)));
    b.record_occurrence(id, &b.next_occurrence_input(id).unwrap()).unwrap();
    assert!(s(&b).finished, "three occurrences done");
    assert!(b.skip_occurrence(id).is_err());
    // A transfer bill records both legs.
    let mut tr = TxnInput::new(chk, d(2026, 1, 26), eur(-100));
    tr.target = Target::Transfer(sav);
    let sid = b
        .add_scheduled(&ScheduleInput { txn: tr, frequency: Frequency::MONTHLY, start: d(2026, 1, 26), end: ScheduleEnd::Never, auto_enter: None })
        .unwrap();
    b.record_occurrence(sid, &b.next_occurrence_input(sid).unwrap()).unwrap();
    assert_eq!(b.balance(sav), eur(600));
    // Round trip through the form.
    let back = b.schedule_input(id).unwrap();
    assert_eq!(back.end, ScheduleEnd::AfterCount(3));
    b.delete_scheduled(id).unwrap();
    assert_eq!(b.scheduled().len(), 1);
}

#[test]
fn budget_editing_with_bills() {
    let (mut b, chk, _) = setup();
    let bid = b.add_budget("Mon budget", None).unwrap();
    let groceries = cat(&b, "Alimentation : Courses");
    let rent = cat(&b, "Logement : Loyer");
    b.set_budget_item(bid, groceries, eur(100), Frequency::WEEKLY).unwrap();
    b.set_budget_item(bid, rent, Amount::ZERO, Frequency::MONTHLY).unwrap();
    let mut t = TxnInput::new(chk, d(2026, 1, 5), eur(-650));
    t.target = Target::Category(rent);
    b.add_scheduled(&ScheduleInput { txn: t, frequency: Frequency::MONTHLY, start: d(2026, 1, 5), end: ScheduleEnd::Never, auto_enter: None })
        .unwrap();
    let budget = b.budgets().iter().find(|x| x.id == bid).unwrap();
    assert_eq!(budget.items[0].amount_per_period, eur(-100), "expense items are stored negative");
    let r = budget_report(&b, budget, Period::month(2026, 3), &AccountFilter::default());
    let line = |l: &str| r.lines.iter().find(|x| x.label == l).unwrap().budgeted;
    assert_eq!(line("Alimentation : Courses"), Amount(4_333_333));
    assert_eq!(line("Logement : Loyer"), eur(650));
    b.remove_budget_item(bid, groceries).unwrap();
    assert_eq!(b.budgets()[0].items.len(), 1);
}

#[test]
fn investments_trades_and_prices() {
    let (mut b, chk, _) = setup();
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(pea).unwrap();
    let mut fund = TxnInput::new(chk, d(2026, 1, 2), eur(-1_000));
    fund.target = Target::Transfer(cash);
    b.add_transaction(&fund).unwrap();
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
    assert_eq!(b.balance(cash), eur(248));
    b.set_price(sec, d(2026, 2, 1), 160.0).unwrap();
    assert_eq!(b.account_value(pea, d(2026, 2, 1)), eur(800 + 248));
    // Edit the trade: 4 shares instead of 5.
    let mut edit = b.trade_input(id).unwrap();
    edit.quantity = 4.0;
    b.update_trade(id, &edit).unwrap();
    assert_eq!(b.balance(cash), eur(398));
    // Dividend: cash in, shares unchanged.
    b.add_trade(&TradeInput {
        action: InvestAction::Dividend,
        quantity: 0.0,
        price: 0.0,
        commission: Amount::ZERO,
        amount: Some(eur(12)),
        category: b.category_from_path("Placements : Dividendes"),
        ..buy.clone()
    })
    .unwrap();
    assert_eq!(b.balance(cash), eur(410));
    assert!((open_positions(&b, pea, d(2026, 2, 1))[0].quantity - 4.0).abs() < 1e-9);
    // Sell everything.
    b.add_trade(&TradeInput { action: InvestAction::Sell, quantity: 4.0, price: 170.0, ..buy.clone() }).unwrap();
    assert!(open_positions(&b, pea, d(2026, 2, 1)).is_empty());
    assert_eq!(b.balance(cash), eur(410 + 680 - 2));
    // Deleting a trade from the cash side removes both legs.
    b.delete_transaction(b.txn(id).unwrap().other_leg.unwrap()).unwrap();
    assert!(b.txn(id).is_none());
}

#[test]
fn native_file_round_trip_plain_and_encrypted() {
    let (mut b, chk, sav) = setup();
    let mut t = TxnInput::new(chk, d(2026, 1, 10), eur(-200));
    t.target = Target::Transfer(sav);
    b.add_transaction(&t).unwrap();
    let dir = std::env::temp_dir().join(format!("mrb-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let plain = dir.join("plain.mrb");
    store::save(&b, &plain, None).unwrap();
    assert!(!store::is_encrypted(&plain).unwrap());
    let back = store::load(&plain, None).unwrap();
    assert_eq!(back.balance(chk), b.balance(chk));
    assert_eq!(back.transactions().len(), 2);
    assert_eq!(back.txn(back.transactions()[0].other_leg.unwrap()).unwrap().other_leg, Some(back.transactions()[0].id));

    let secret = dir.join("secret.mrb");
    store::save(&b, &secret, Some("hunter2")).unwrap();
    assert!(store::is_encrypted(&secret).unwrap());
    assert!(matches!(store::load(&secret, None), Err(store::StoreError::PasswordRequired)));
    assert!(matches!(store::load(&secret, Some("wrong")), Err(store::StoreError::BadPassword)));
    assert_eq!(store::load(&secret, Some("hunter2")).unwrap().balance(sav), eur(700));

    // New ids continue after a reload.
    let mut again = store::load(&plain, None).unwrap();
    let id = again.add_transaction(&TxnInput::new(chk, d(2026, 2, 1), eur(-1))).unwrap();
    assert!(b.transactions().iter().all(|t| t.id != id));
    std::fs::remove_dir_all(&dir).ok();
}

/// A bank account, a closed account, an investment account with its cash
/// account, and a credit card: (book, bank, closed, investment, cash, card).
fn transfer_book() -> (Book, i32, i32, i32, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let bank = b.add_account(&AccountInput::new("Compte courant", AccountKind::Bank)).unwrap();
    let closed = b.add_account(&AccountInput::new("Ancien livret", AccountKind::Bank)).unwrap();
    b.set_account_closed(closed, true).unwrap();
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(inv).unwrap();
    let card = b.add_account(&AccountInput::new("Visa", AccountKind::CreditCard)).unwrap();
    (b, bank, closed, inv, cash, card)
}

#[test]
fn transfer_targets_are_open_money_accounts_other_than_the_source() {
    let (b, bank, closed, inv, cash, card) = transfer_book();
    let ids = |from| b.transfer_targets(from).iter().map(|a| a.id).collect::<Vec<_>>();
    // Banking accounts first, by name, then credit cards.
    assert_eq!(ids(bank), vec![cash, card]);
    assert_eq!(ids(cash), vec![bank, card]);
    assert_eq!(ids(card), vec![bank, cash]);
    // An investment account is reached through its cash account; a closed one never.
    assert_eq!(ids(inv), vec![bank, cash, card]);
    assert_eq!(ids(closed), vec![bank, cash, card]);
}

#[test]
fn a_transfer_to_the_same_account_or_an_investment_account_is_refused() {
    let (mut b, bank, _, inv, _, _) = transfer_book();
    let mut t = TxnInput::new(bank, d(2026, 1, 5), eur(-10));
    t.target = Target::Transfer(bank);
    assert!(matches!(b.add_transaction(&t), Err(EditError::Invalid(_))));
    t.target = Target::Transfer(inv);
    assert!(matches!(b.add_transaction(&t), Err(EditError::Invalid(_))));
    assert!(b.transactions().is_empty());
}

#[test]
fn frequency_labels_name_the_unit_and_the_multiplier() {
    let label = |code, count| Frequency { code, count }.label();
    assert_eq!(label(0, 1.0), "Once");
    assert_eq!(label(2, 1.0), "Weekly");
    assert_eq!(label(2, 2.0), "Every 2 weeks");
    assert_eq!(label(3, 1.0), "Monthly");
    assert_eq!(label(3, 6.0), "Every 6 months");
    assert_eq!(label(4, 1.0), "Quarterly");
    assert_eq!(label(5, 2.0), "Every 2 years");
    assert_eq!(label(2, 3.0), "Every 3 × weekly");
}

#[test]
fn an_exchange_rate_is_set_between_two_known_currencies() {
    let mut b = Book::new_empty(0x040C);
    b.set_rate(2, 1, d(2026, 1, 1), 0.9).unwrap();
    b.set_rate(2, 1, d(2026, 2, 1), 0.92).unwrap();
    assert_eq!(b.rates().get(&(2, 1)), Some(&(d(2026, 2, 1), 0.92)), "the newer rate replaces the older one");
    assert!(matches!(b.set_rate(2, 99, d(2026, 1, 1), 0.9), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_rate(2, 2, d(2026, 1, 1), 1.0), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_rate(2, 1, d(2026, 1, 1), 0.0), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_rate(2, 1, d(2026, 1, 1), f64::NAN), Err(EditError::Invalid(_))));
    assert_eq!(b.rates().len(), 1);
}

#[test]
fn an_investment_account_becomes_a_watch_list_and_back() {
    let (mut b, chk, _) = setup();
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    b.set_watch_list(pea, true).unwrap();
    assert!(b.account(pea).unwrap().is_watch_list());
    b.set_watch_list(pea, false).unwrap();
    assert!(!b.account(pea).unwrap().is_watch_list());
    // Only an investment account follows securities.
    assert!(matches!(b.set_watch_list(chk, true), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_watch_list(9_999, true), Err(EditError::UnknownAccount)));
}

#[test]
fn a_category_is_marked_tax_related() {
    let mut b = Book::new_empty(0x040C);
    let food = cat(&b, "Alimentation");
    b.set_category_tax_related(food, true).unwrap();
    assert!(b.category(food).unwrap().tax_related);
    b.set_category_tax_related(food, false).unwrap();
    assert!(!b.category(food).unwrap().tax_related);
    assert!(matches!(b.set_category_tax_related(9_999, true), Err(EditError::UnknownCategory)));
}

#[test]
fn a_budget_gets_its_dates_and_a_different_amount_for_one_month() {
    let mut b = Book::new_empty(0x040C);
    let bid = b.add_budget("Mon budget", None).unwrap();
    let food = cat(&b, "Alimentation");
    let salary = cat(&b, "Salaires");
    b.set_budget_item(bid, food, eur(300), Frequency::MONTHLY).unwrap();
    b.set_budget_item(bid, salary, eur(2_000), Frequency::MONTHLY).unwrap();

    b.set_budget_period(bid, Some(d(2026, 1, 1)), Some(d(2026, 12, 31))).unwrap();
    // December costs more; the salary has a bonus. Amounts are positive,
    // signed by the category's kind as for the budget line.
    b.set_budget_month(bid, food, 12, Some(eur(450))).unwrap();
    b.set_budget_month(bid, salary, 12, Some(eur(3_000))).unwrap();

    let budget = b.budget_by_id(bid).unwrap();
    assert_eq!((budget.start, budget.end), (Some(d(2026, 1, 1)), Some(d(2026, 12, 31))));
    let item = |c| budget.items.iter().find(|i| i.category == Some(c)).unwrap();
    assert_eq!(item(food).for_month(12), eur(-450));
    assert_eq!(item(food).for_month(11), eur(-300));
    assert_eq!(item(salary).for_month(12), eur(3_000));

    // Back to the line's amount.
    b.set_budget_month(bid, food, 12, None).unwrap();
    let food_item = b.budget_by_id(bid).unwrap().items.iter().find(|i| i.category == Some(food)).unwrap().clone();
    assert_eq!(food_item.for_month(12), eur(-300));

    assert!(matches!(b.set_budget_period(bid, Some(d(2026, 12, 31)), Some(d(2026, 1, 1))), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_budget_month(bid, food, 13, Some(eur(1))), Err(EditError::Invalid(_))));
    assert!(matches!(b.set_budget_month(bid, food, 0, Some(eur(1))), Err(EditError::Invalid(_))));
    let rent = cat(&b, "Logement : Loyer");
    assert!(matches!(b.set_budget_month(bid, rent, 1, Some(eur(1))), Err(EditError::Invalid(_))), "no budget line for rent");
    assert!(matches!(b.set_budget_period(9_999, None, None), Err(EditError::UnknownBudget)));
}
