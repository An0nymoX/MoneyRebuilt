//! Invariant checks against Money 2005's bundled sample file (run with
//! `--include-ignored`).

mod common;

use std::collections::HashMap;

use common::sample_book;
use mny_model::performance::{open_positions, valuation_day};
use mny_model::{Amount, Book, NaiveDate};

/// The day the sample is valued on: its last entry or latest quote.
fn as_of(book: &Book) -> NaiveDate {
    valuation_day(book, book.posted_period().unwrap().end)
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn loads_expected_shape() {
    let book = sample_book();
    assert_eq!(book.accounts().len(), 16);
    assert!(book.transactions().len() > 200);
    assert!(book.categories().iter().any(|c| c.name == "DÉPENSES"));
    assert_eq!(book.currency(44).map(|c| c.iso.as_str()), Some("EUR"));
    assert_eq!(book.currency(44).map(|c| c.symbol()), Some("€"));
    assert_eq!(book.currency(45).map(|c| c.symbol()), Some("$"));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn converts_currencies() {
    let book = sample_book();
    // 1 EUR = 1.21 USD in the sample; 121 USD -> 100 EUR.
    let eur = book.convert(Amount::from_units(121), 45, 44).unwrap();
    assert_eq!(eur, Amount::from_units(100));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn split_parents_equal_sum_of_children() {
    let book = sample_book();
    let splits: Vec<_> = book.transactions().iter().filter(|t| t.is_split()).collect();
    assert!(!splits.is_empty());
    for t in splits {
        let sum: Amount = t.splits.iter().map(|s| s.amount).sum();
        assert_eq!(sum, t.amount, "split {} does not add up", t.id);
    }
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn transfers_balance_out() {
    let book = sample_book();
    // Sum of all transfer legs between each unordered account pair is zero.
    let mut net: HashMap<(i32, i32), i64> = HashMap::new();
    for t in book.transactions().iter().filter(|t| t.is_transfer()) {
        let other = t.transfer.unwrap();
        let key = (t.account.min(other), t.account.max(other));
        *net.entry(key).or_default() += t.amount.0;
    }
    for (pair, v) in net {
        assert_eq!(v, 0, "transfers between {pair:?} do not net to zero");
    }
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn investment_holdings() {
    let book = sample_book();
    // "Actions USA" (account 10): one buy of 100 shares of security 10 at 73.00.
    let h = open_positions(&book, 10, as_of(&book));
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].security, 10);
    assert!((h[0].quantity - 100.0).abs() < 1e-9);
    // "Actions Europe" (account 8): security 5 bought 100 + 120, sold 100.
    let h8 = open_positions(&book, 8, as_of(&book));
    let s5 = h8.iter().find(|h| h.security == 5).expect("holds security 5");
    assert!((s5.quantity - 120.0).abs() < 1e-9);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn loan_patterns_are_not_posted() {
    let book = sample_book();
    // "Crédit Auto" (16): opened at -12 000 with no real payments yet.
    assert_eq!(book.balance(16), Amount::from_units(-12_000));
    // "Prêt Jean-Louis" (14): -762 + three quarterly payments of 152.40.
    assert_eq!(book.balance(14), Amount(-3_048_000));
    assert_eq!(book.skipped(), 0, "no unexplained orphan lines");
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn scheduled_series() {
    let book = sample_book();
    assert_eq!(book.scheduled().len(), 10);
    assert!(book.scheduled().iter().all(|s| !s.finished));
    // "Crédit National": 36 monthly payments starting 2004-09-01.
    let car = book.scheduled().iter().find(|s| s.id == 4).unwrap();
    assert_eq!(car.next_date, mny_model::NaiveDate::from_ymd_opt(2004, 9, 1));
    assert_eq!(car.remaining(), Some(36));
    assert_eq!(car.end_date, mny_model::NaiveDate::from_ymd_opt(2007, 8, 1));
    // Its 36th occurrence (index 35) is exactly the stored end date.
    assert_eq!(car.frequency.occurrence(car.start.unwrap(), 35), car.end_date);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn investment_accounts_include_their_cash() {
    let book = sample_book();
    // "Actions Europe" (8) owns "Actions Europe (Liquidités)" (9).
    assert_eq!(book.investment_cash(8), Some(9));
    assert_eq!(book.cash_owner(9), Some(8));
    assert_eq!(book.account_value(8, as_of(&book)), Amount(207_860_200)); // 19 220,90 securities + 1 565,12 cash
    let top: Vec<i32> = book.top_level_accounts().iter().map(|a| a.id).collect();
    for cash in [9, 11, 13] {
        assert!(!top.contains(&cash), "cash component {cash} is folded into its investment account");
    }
    // The watch list holds no money.
    assert!(book.account(1).unwrap().is_watch_list());
    assert_eq!(book.account_value(1, as_of(&book)), Amount::ZERO);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn budgets_include_scheduled_bills() {
    use mny_model::report::{AccountFilter, Period, budget_report};
    let book = sample_book();
    let b = book.default_budget().unwrap();
    assert_eq!(b.id, 3, "lowest advanced budget, not the simple one");
    // August 2004: the monthly rent bill (904,34) is planned under Loyer.
    let r = budget_report(&book, b, Period::month(2004, 8), &AccountFilter::default());
    let loyer = r.lines.iter().find(|l| l.label.ends_with("Loyer")).expect("Loyer line");
    assert_eq!(loyer.from_bills, Amount(9_043_400));
    assert_eq!(loyer.budgeted, Amount(9_043_400));
    // Remaining is income minus spending, as in Money.
    assert_eq!(r.remaining_budgeted(), r.income_budgeted - r.expense_budgeted);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn transfers_are_linked_to_their_other_leg() {
    let book = sample_book();
    for t in book.transactions().iter().filter(|t| t.transfer.is_some()) {
        let other = t.other_leg.or(t.split_parent).and_then(|p| book.txn(p)).unwrap_or_else(|| panic!("transfer {} has no other leg", t.id));
        assert!(other.other_leg == Some(t.id) || other.splits.iter().any(|s| s.other_leg == Some(t.id)), "other leg of {} links back", t.id);
    }
    // Loan payment: the transfer line of a split points at the loan-side leg.
    let lines = book.transactions().iter().flat_map(|t| &t.splits).filter(|s| s.transfer.is_some()).count();
    let linked = book.transactions().iter().flat_map(|t| &t.splits).filter(|s| s.other_leg.is_some()).count();
    assert_eq!(lines, linked);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn converts_to_native_and_back() {
    let book = sample_book();
    let bytes = mny_model::store::to_bytes(&book, None).unwrap();
    let back = mny_model::store::from_bytes(&bytes, None).unwrap();
    assert_eq!(back.transactions().len(), book.transactions().len());
    for a in book.accounts() {
        assert_eq!(back.account_value(a.id, as_of(&book)), book.account_value(a.id, as_of(&book)), "{}", a.name);
    }
    assert_eq!(back.scheduled().len(), book.scheduled().len());
    assert_eq!(back.default_budget().map(|b| b.id), book.default_budget().map(|b| b.id));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn register_running_balance_ends_at_balance() {
    let book = sample_book();
    for a in book.accounts() {
        let reg = book.register(a.id);
        let end = reg.last().map_or(a.opening_balance, |(_, b)| *b);
        assert_eq!(end, book.balance(a.id));
    }
}
