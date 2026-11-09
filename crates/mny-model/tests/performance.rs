//! Investment performance: lots, gains, income and annualized return.

use mny_model::performance::{by_year, portfolio, positions, totals, xirr};
use mny_model::{AccountInput, AccountKind, Amount, Book, InvestAction, NaiveDate, TradeInput};

const SAMPLE: &str = r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny";

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

fn u(n: i64) -> Amount {
    Amount::from_units(n)
}

fn trade(b: &mut Book, (acct, sec): (i32, i32), date: NaiveDate, action: InvestAction, qty: f64, price: f64, commission: i64) {
    let amount = matches!(action, InvestAction::Dividend | InvestAction::Interest | InvestAction::ReturnOfCapital)
        .then(|| Amount((qty * price * 10_000.0) as i64));
    b.add_trade(&TradeInput {
        account: acct,
        date,
        security: sec,
        action,
        quantity: qty,
        price,
        commission: u(commission),
        amount,
        category: None,
        memo: String::new(),
    })
    .unwrap();
}

/// Two buys, a dividend, a partial sale and a reinvested dividend.
fn fixture() -> (Book, i32, i32) {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Air Liquide", "AI").unwrap();
    trade(&mut b, (inv, sec), d(2020, 1, 1), InvestAction::Buy, 10.0, 100.0, 10);
    trade(&mut b, (inv, sec), d(2021, 1, 1), InvestAction::Buy, 10.0, 120.0, 10);
    trade(&mut b, (inv, sec), d(2021, 6, 30), InvestAction::Dividend, 1.0, 50.0, 0);
    trade(&mut b, (inv, sec), d(2022, 1, 1), InvestAction::Sell, 15.0, 150.0, 10);
    trade(&mut b, (inv, sec), d(2022, 6, 30), InvestAction::ReinvestDividend, 1.0, 130.0, 0);
    b.set_price(sec, d(2023, 1, 1), 160.0).unwrap();
    (b, inv, sec)
}

#[test]
fn lots_gains_and_income() {
    let (b, inv, sec) = fixture();
    let ps = positions(&b, inv, d(2023, 1, 1));
    assert_eq!(ps.len(), 1);
    let p = &ps[0];
    assert_eq!(p.security, sec);
    assert!((p.quantity - 6.0).abs() < 1e-9);
    // Selling 15 takes the first lot (1 010) and half of the second (605).
    let s = p.sales[0];
    assert_eq!((s.proceeds, s.basis, s.gain(), s.bought), (u(2240), u(1615), u(625), d(2020, 1, 1)));
    // Left: 5 shares of the second lot and the reinvested one.
    assert_eq!(p.lots.iter().map(|l| (l.date, l.cost)).collect::<Vec<_>>(), vec![(d(2021, 1, 1), u(605)), (d(2022, 6, 30), u(130))]);
    assert_eq!((p.cost(), p.value(), p.unrealized()), (u(735), Some(u(960)), Some(u(225))));
    assert_eq!((p.realized(), p.income_total(), p.total_return()), (u(625), u(180), u(1030)));
    // Annualized return: the flows' net present value is zero at that rate.
    let r = p.xirr().unwrap();
    let npv: f64 = p.flows.iter().map(|(day, v)| v / (1.0 + r).powf((*day - d(2020, 1, 1)).num_days() as f64 / 365.0)).sum();
    assert!(npv.abs() < 1e-4, "npv {npv} at {r}");
    assert!((0.10..0.25).contains(&r), "{r}");
    // Per year: the 2021 dividend, the 2022 sale and reinvested dividend.
    let years = by_year(&b, &ps);
    assert_eq!(years.get(&2021), Some(&(Amount::ZERO, u(50))));
    assert_eq!(years.get(&2022), Some(&(u(625), u(130))));
    // Valued earlier, before the sale: nothing realized yet, no price.
    let early = positions(&b, inv, d(2021, 12, 31));
    assert!(early[0].sales.is_empty() && early[0].value().is_none());
}

#[test]
fn return_of_capital_removals_and_totals() {
    let (mut b, inv, _) = fixture();
    let other = b.add_security("Fonds", "").unwrap();
    trade(&mut b, (inv, other), d(2022, 1, 1), InvestAction::Buy, 10.0, 50.0, 0);
    trade(&mut b, (inv, other), d(2022, 3, 1), InvestAction::ReturnOfCapital, 1.0, 100.0, 0);
    trade(&mut b, (inv, other), d(2022, 6, 1), InvestAction::RemoveShares, 5.0, 60.0, 0);
    let ps = positions(&b, inv, d(2023, 1, 1));
    let p = ps.iter().find(|p| p.security == other).unwrap();
    assert_eq!(p.cost(), u(200), "500 − 100 returned, half removed");
    assert_eq!(p.sales[0].gain(), Amount::ZERO, "shares moved out are not a sale");
    assert!(p.value().is_none());
    let t = totals(&b, &ps);
    assert_eq!(t.unpriced, 1);
    assert_eq!(t.value, u(960) + u(200));
    assert_eq!((t.realized, t.income, t.unrealized), (u(625), u(180), u(225)));
    assert!(t.xirr.is_some());
    assert_eq!(portfolio(&b, d(2023, 1, 1)).len(), 2);
}

#[test]
fn xirr_of_simple_flows() {
    // 10 % over 2021 (365 days).
    let r = xirr(&[(d(2021, 1, 1), -1000.0), (d(2022, 1, 1), 1100.0)]).unwrap();
    assert!((r - 0.10).abs() < 1e-6, "{r}");
    // A loss.
    let r = xirr(&[(d(2021, 1, 1), -1000.0), (d(2023, 1, 1), 810.0)]).unwrap();
    assert!((r - (-0.1)).abs() < 1e-3, "{r}");
    // Not enough to say.
    assert!(xirr(&[(d(2021, 1, 1), -1000.0)]).is_none());
    assert!(xirr(&[(d(2021, 1, 1), -1000.0), (d(2021, 1, 10), 1010.0)]).is_none());
}

#[test]
fn agrees_with_holdings_on_money_sample() {
    if !std::path::Path::new(SAMPLE).exists() {
        return;
    }
    let db = mny_jet::Database::open(SAMPLE, None).unwrap();
    let book = Book::from_database(&db).unwrap();
    let day = book.date_range().unwrap().1;
    let ps = portfolio(&book, day);
    assert!(!ps.is_empty());
    for a in book.accounts.iter().filter(|a| a.kind == AccountKind::Investment && !a.is_watch_list()) {
        for h in book.holdings(a.id) {
            let p = ps.iter().find(|p| p.account == a.id && p.security == h.security).unwrap();
            assert!((p.quantity - h.quantity).abs() < 1e-6, "{} shares", a.name);
        }
    }
    let t = totals(&book, &ps);
    assert!(t.value > Amount::ZERO);
}
