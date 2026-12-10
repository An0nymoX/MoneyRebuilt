//! Generates the large fixture, writes it, reads it back through `mny-model`
//! and checks every expected result. Its template is Money 2005's sample
//! file: run with `--include-ignored` where Money is installed.

use std::sync::OnceLock;

use mny_fixture::{self as fx, CARD, CASH, CHECKING, Expected, MORTGAGE, PEA, PEA_CASH, USD_CASH, USD_INV, WATCH, cat};
use mny_model::performance::{open_positions, valuation_day};
use mny_model::report::{AccountFilter, Period, budget_report, monthly_cash_flow};
use mny_model::{Amount, Book, NaiveDate};

/// The day the fixture is valued on: its last entry or latest quote.
fn as_of(book: &Book) -> NaiveDate {
    valuation_day(book, book.posted_period().unwrap().end)
}

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn fixture() -> &'static (Book, Expected) {
    static F: OnceLock<(Book, Expected)> = OnceLock::new();
    F.get_or_init(|| {
        let db = mny_jet::Database::open(SAMPLE, None).expect("Money 2005's sample.mny is installed");
        let f = fx::generate(&db);
        let dir = std::env::temp_dir().join(format!("mny-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.mny");
        std::fs::write(&path, &f.bytes).unwrap();
        let db = mny_jet::Database::open(&path, None).expect("fixture opens");
        let book = mny_model::money::open(&db).expect("fixture reads");
        (book, f.expected)
    })
}

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn size_and_shape() {
    let (book, exp) = fixture();
    assert_eq!(book.transactions().len(), exp.posted);
    assert!(exp.posted > 5_000, "a big file: {} posted transactions", exp.posted);
    assert_eq!(book.transactions().iter().filter(|t| t.is_split()).count(), exp.split_parents);
    assert_eq!(book.skipped(), 0);
    assert_eq!(book.accounts().len(), exp.balances.len());
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn native_round_trip_and_edit_after_import() {
    let (book, exp) = fixture();
    let mut b = mny_model::store::from_bytes(&mny_model::store::to_bytes(book, None).unwrap(), None).unwrap();
    for (id, bal) in &exp.balances {
        assert_eq!(b.balance(*id), Amount(*bal), "{}", exp.names[id]);
    }
    // Every transfer in the imported data is linked, so it can be edited.
    let t = b.transactions().iter().rev().find(|t| t.transfer.is_some() && t.splits.is_empty() && t.trade.is_none()).unwrap().id;
    let mut input = b.input_for(t).unwrap();
    let before = (
        b.balance(input.account),
        b.balance(match input.target {
            mny_model::Target::Transfer(a) => a,
            _ => unreachable!(),
        }),
    );
    input.amount += Amount::from_units(-1);
    b.update_transaction(t, &input).unwrap();
    let other = match input.target {
        mny_model::Target::Transfer(a) => a,
        _ => unreachable!(),
    };
    assert_eq!(b.balance(input.account), before.0 + Amount::from_units(-1));
    assert_eq!(b.balance(other), before.1 + Amount::from_units(1));
    // Mortgage payments (split with a transfer line) delete as one unit
    // (a Reconciled one is final, so take one that is not).
    let pay =
        b.transactions().iter().find(|t| t.splits.iter().any(|s| s.transfer == Some(MORTGAGE)) && b.reconciled_legs(t.id).is_empty()).unwrap().id;
    let n = b.transactions().len();
    b.delete_transaction(pay).unwrap();
    assert_eq!(b.transactions().len(), n - 2);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn every_balance_matches() {
    let (book, exp) = fixture();
    for (id, bal) in &exp.balances {
        assert_eq!(book.balance(*id), Amount(*bal), "balance of {}", exp.names[id]);
    }
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn closed_and_watch_accounts() {
    let (book, _) = fixture();
    let old = book.account(fx::OLD_SAVINGS).unwrap();
    assert!(old.closed);
    assert_eq!(book.balance(old.id), Amount::ZERO);
    assert!(book.account(WATCH).unwrap().is_watch_list());
    assert_eq!(book.account_value(WATCH, as_of(book)), Amount::ZERO);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn investments_hold_the_right_shares_and_include_cash() {
    let (book, exp) = fixture();
    for acct in [PEA, USD_INV] {
        let held = open_positions(book, acct, as_of(book));
        let expected: Vec<_> = exp.holdings.iter().filter(|((a, _), q)| *a == acct && **q > 0.0).collect();
        assert_eq!(held.len(), expected.len(), "positions in account {acct}");
        let mut securities = 0.0;
        for ((_, sec), qty) in expected {
            let h = held.iter().find(|h| h.security == *sec).expect("position present");
            assert!((h.quantity - qty).abs() < 1e-9, "quantity of security {sec}");
            assert_eq!(h.price.map(|p| p.1), Some(exp.last_price[sec]), "last price of {sec}");
            securities += qty * exp.last_price[sec];
        }
        let cash = if acct == PEA { PEA_CASH } else { USD_CASH };
        assert_eq!(book.investment_cash(acct), Some(cash));
        let want = Amount((securities * 10_000.0).round() as i64) + Amount(exp.balances[&cash]);
        assert_eq!(book.account_value(acct, as_of(book)), want, "value of investment account {acct}");
    }
    let top: Vec<i32> = book.top_level_accounts().iter().map(|a| a.id).collect();
    assert!(!top.contains(&PEA_CASH) && !top.contains(&USD_CASH));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn net_worth_converts_dollars() {
    let (book, exp) = fixture();
    let nw = book.net_worth(as_of(book));
    assert!(nw.unconverted.is_empty(), "every account converts");
    let nw = nw.total;
    let usd_value = book.account_value(USD_INV, as_of(book));
    let want: i64 = exp.balances.iter().filter(|(id, _)| !matches!(**id, PEA | PEA_CASH | USD_INV | USD_CASH | WATCH)).map(|(_, b)| *b).sum::<i64>()
        + book.account_value(PEA, as_of(book)).0
        + (usd_value.0 as f64 / fx::EUR_USD).round() as i64;
    assert!((nw.0 - want).abs() <= 1, "net worth {nw} vs {}", Amount(want));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn loan_and_card_balances() {
    let (book, exp) = fixture();
    // Mortgage: -200 000 + principal repaid; every payment is a split of a
    // transfer (principal) and the interest expense.
    let paid = exp.bills[&2].paid as i64;
    assert!(paid > 120);
    assert_eq!(book.balance(MORTGAGE), Amount(exp.balances[&MORTGAGE]));
    let payment = book.transactions_for(CHECKING).filter(|t| t.is_split() && t.splits.iter().any(|s| s.transfer == Some(MORTGAGE))).count() as i64;
    assert_eq!(payment, paid);
    // The card is paid off monthly: only the last month's purchases remain.
    assert!(book.balance(CARD).is_negative());
    assert!(book.balance(CASH).0 != 0);
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn bills_progress_and_end() {
    let (book, exp) = fixture();
    assert_eq!(book.scheduled().len(), exp.bills.len());
    for (id, b) in &exp.bills {
        let s = book.scheduled().iter().find(|s| s.id == *id).expect("bill loaded");
        assert_eq!(s.next_index, b.paid, "{}: paid occurrences", b.name);
        assert_eq!(s.finished, b.finished, "{}: finished", b.name);
        assert_eq!(s.next_date, b.next, "{}: next date", b.name);
    }
    // Spot checks against the calendar.
    assert_eq!(exp.bills[&1].next, Some(d(2026, 11, 25))); // salary
    assert_eq!(exp.bills[&6].next, Some(d(2026, 12, 15))); // quarterly water
    assert_eq!(exp.bills[&7].next, Some(d(2027, 1, 10))); // yearly insurance
    assert_eq!(exp.bills[&12].next, Some(d(2026, 11, 2))); // weekly, from a Monday
    assert!(exp.bills[&10].finished && exp.bills[&11].finished);
    assert_eq!(exp.bills[&16].next, Some(d(2026, 12, 1))); // not started yet
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn monthly_cash_flow_matches() {
    let (book, exp) = fixture();
    let flow = monthly_cash_flow(book, Period { start: fx::start(), end: fx::end() }, &AccountFilter::default());
    assert_eq!(flow.len(), exp.month_flow.len());
    for m in flow {
        let (inc, spend) = exp.month_flow[&(m.year, m.month)];
        assert_eq!((m.income, m.expense), (Amount(inc), Amount(spend)), "{}-{:02}", m.year, m.month);
    }
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn budget_with_bills_for_october_2026() {
    let (book, exp) = fixture();
    let b = book.default_budget().unwrap();
    assert_eq!(b.id, 1);
    let r = budget_report(book, b, Period::month(2026, 10), &AccountFilter::default());
    let line = |label: &str| r.lines.iter().find(|l| l.label == label).unwrap_or_else(|| panic!("line {label}"));
    // Weekly groceries: 90 × 52 / 12.
    assert_eq!(line("Alimentation : Épicerie").budgeted, Amount(3_900_000));
    // Bills under "Abonnement/factures [toutes]": mobile + internet + electricity
    // (water is quarterly in Mar/Jun/Sep/Dec, home insurance in January).
    let factures = line("Abonnement/factures");
    assert_eq!(factures.from_bills, Amount(199_900 + 299_900 + 850_000));
    // Parking has no line, but its siblings do: implicit Auto/moto "other" line.
    assert_eq!(line("Auto/moto : (other)").budgeted, Amount(300_000));
    assert_eq!(line("Auto/moto : Assurance Auto/moto").budgeted, Amount(450_000));
    assert_eq!(line("Impôts : Impôts sur le revenu").budgeted, Amount(1_800_000));
    assert_eq!(line("Frais bancaires : Intérêts versés").budgeted, Amount(-exp.mortgage_template_interest));
    // Salary item is 0: the salary bill supplies the plan.
    assert_eq!(line("Traitements et salaires : Salaire net").budgeted, Amount((fx::salary(2026) * 10_000.0) as i64));
    // Pet insurance has no budgeted relative: not planned, reported as unbudgeted.
    assert!(!r.lines.iter().any(|l| l.category == Some(cat::PET_INSURANCE)));
    assert!(r.unbudgeted_expense.0 > 0);
    assert_eq!(r.remaining_budgeted(), r.income_budgeted - r.expense_budgeted);
}
