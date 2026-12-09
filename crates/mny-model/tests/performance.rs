//! Investment performance: lots, gains, income and annualized return.

use mny_model::performance::{by_year, open_positions, portfolio, positions, totals, valuation_day, xirr};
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
    assert_eq!((p.cost(), p.market_value(), p.unrealized()), (u(735), Some(u(960)), Some(u(225))));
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
    assert!(early[0].sales.is_empty() && early[0].market_value().is_none());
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
    assert!(p.market_value().is_none());
    // Shares held without a price: no return to show.
    assert_eq!(p.xirr(), None);
    let t = totals(&b, &ps);
    assert_eq!(t.unpriced, 1);
    assert_eq!(t.value, u(960) + u(200));
    assert_eq!((t.realized, t.income, t.unrealized), (u(625), u(180), u(225)));
    // The unrealized gain is measured against the cost of priced shares.
    assert_eq!((t.cost, t.priced_cost), (u(935), u(735)));
    // Unpriced shares count at cost in the return too, as in the value.
    let mut flows: Vec<_> = ps.iter().flat_map(|p| p.flows.iter().copied()).collect();
    flows.push((d(2023, 1, 1), 200.0));
    let r = t.xirr.unwrap();
    assert!((r - xirr(&flows).unwrap()).abs() < 1e-9, "{r}");
    assert!((0.0..0.5).contains(&r), "{r}");
    assert_eq!(portfolio(&b, d(2023, 1, 1)).len(), 2);
}

#[test]
fn same_day_order_and_overselling() {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("CTO", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Total", "TTE").unwrap();
    // The sale is entered first, the purchase it sells from second.
    trade(&mut b, (inv, sec), d(2024, 3, 1), InvestAction::Sell, 4.0, 60.0, 0);
    trade(&mut b, (inv, sec), d(2024, 3, 1), InvestAction::Buy, 10.0, 50.0, 0);
    let ps = positions(&b, inv, d(2024, 3, 1));
    let s = ps[0].sales[0];
    assert_eq!((s.basis, s.gain()), (u(200), u(40)));
    assert!((ps[0].quantity - 6.0).abs() < 1e-9);
    // Selling more than held (a purchase missing from the file): none left.
    trade(&mut b, (inv, sec), d(2024, 4, 1), InvestAction::Sell, 9.0, 60.0, 0);
    b.set_price(sec, d(2024, 4, 1), 60.0).unwrap();
    let p = &positions(&b, inv, d(2024, 4, 1))[0];
    assert_eq!(p.quantity, 0.0);
    assert_eq!((p.market_value(), p.cost()), (Some(Amount::ZERO), Amount::ZERO));
    assert_eq!(p.sales[1].basis, u(300));
}

#[test]
fn foreign_positions_and_stale_files() {
    let mut b = Book::new_empty(0x040C);
    let mut a = AccountInput::new("Broker US", AccountKind::Investment);
    a.currency = Some(2);
    let inv = b.add_account(&a).unwrap();
    let sec = b.add_security("Apple", "AAPL").unwrap();
    trade(&mut b, (inv, sec), d(2023, 1, 2), InvestAction::Buy, 10.0, 100.0, 0);
    b.set_price(sec, d(2024, 1, 2), 150.0).unwrap();
    let ps = positions(&b, inv, d(2024, 1, 2));
    // No dollar rate: counted without conversion, and said so.
    let t = totals(&b, &ps);
    assert_eq!((t.unconverted, t.value), (1, u(1500)));
    b.rates.insert((2, 1), (d(2024, 1, 2), 0.9));
    let t = totals(&b, &ps);
    assert_eq!((t.unconverted, t.value, t.unrealized), (0, u(1350), u(450)));
    // A file whose last entry is older than its latest quote is valued
    // with that quote, as its holdings are.
    assert_eq!(valuation_day(&b, d(2023, 1, 2)), d(2024, 1, 2));
    assert_eq!(valuation_day(&b, d(2025, 1, 1)), d(2025, 1, 1));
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
fn portfolio_of_money_sample() {
    if !std::path::Path::new(SAMPLE).exists() {
        return;
    }
    let db = mny_jet::Database::open(SAMPLE, None).unwrap();
    let book = Book::from_database(&db).unwrap();
    let day = valuation_day(&book, book.date_range().unwrap().1);
    let ps = portfolio(&book, day);
    assert!(!ps.is_empty());
    let t = totals(&book, &ps);
    assert!(t.value > Amount::ZERO);
}

#[test]
fn open_positions_use_fifo_cost_and_the_price_on_the_day() {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Air Liquide", "AI").unwrap();
    trade(&mut b, (inv, sec), d(2024, 1, 10), InvestAction::Buy, 10.0, 100.0, 0);
    trade(&mut b, (inv, sec), d(2024, 2, 10), InvestAction::Buy, 10.0, 130.0, 0);
    trade(&mut b, (inv, sec), d(2024, 3, 10), InvestAction::Sell, 12.0, 150.0, 0);
    b.set_price(sec, d(2024, 3, 31), 140.0).unwrap();
    b.set_price(sec, d(2024, 5, 31), 999.0).unwrap();
    let ps = open_positions(&b, inv, d(2024, 4, 1));
    assert_eq!(ps.len(), 1);
    let p = &ps[0];
    assert!((p.quantity - 8.0).abs() < 1e-9);
    // The first lot (1 000) is sold whole, then 2 of the second: 8 × 130 left.
    assert_eq!(p.cost(), u(1040));
    // Valued at the price of 31 March, not the later one.
    assert_eq!((p.value(), p.market_value()), (u(1120), Some(u(1120))));
    assert_eq!(b.securities_value(inv, d(2024, 4, 1)), u(1120));
}

#[test]
fn trades_after_the_day_are_left_out() {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Total", "TTE").unwrap();
    trade(&mut b, (inv, sec), d(2024, 1, 10), InvestAction::Buy, 10.0, 50.0, 0);
    trade(&mut b, (inv, sec), d(2024, 6, 10), InvestAction::Buy, 90.0, 50.0, 0);
    b.set_price(sec, d(2024, 1, 10), 50.0).unwrap();
    let ps = open_positions(&b, inv, d(2024, 3, 1));
    assert!((ps[0].quantity - 10.0).abs() < 1e-9);
    assert_eq!(b.securities_value(inv, d(2024, 3, 1)), u(500));
    assert_eq!(b.securities_value(inv, d(2024, 6, 10)), u(5000));
    // Before the first trade there is nothing held.
    assert!(open_positions(&b, inv, d(2023, 12, 31)).is_empty());
}

#[test]
fn a_sale_entered_before_a_same_day_purchase_still_finds_shares() {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("CTO", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Total", "TTE").unwrap();
    trade(&mut b, (inv, sec), d(2024, 3, 1), InvestAction::Sell, 4.0, 60.0, 0);
    trade(&mut b, (inv, sec), d(2024, 3, 1), InvestAction::Buy, 10.0, 50.0, 0);
    let ps = open_positions(&b, inv, d(2024, 3, 1));
    assert!((ps[0].quantity - 6.0).abs() < 1e-9);
    assert_eq!(ps[0].cost(), u(300));
}

#[test]
fn a_security_without_a_price_is_valued_at_cost() {
    let mut b = Book::new_empty(0x040C);
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Fonds", "").unwrap();
    trade(&mut b, (inv, sec), d(2024, 1, 10), InvestAction::Buy, 10.0, 20.0, 5);
    let p = &open_positions(&b, inv, d(2024, 2, 1))[0];
    assert_eq!((p.market_value(), p.value(), p.cost()), (None, u(205), u(205)));
    assert_eq!(b.securities_value(inv, d(2024, 2, 1)), u(205));
}

#[test]
fn holdings_and_performance_agree_on_cost() {
    let (b, inv, _) = fixture();
    let day = d(2023, 1, 1);
    let held: Amount = open_positions(&b, inv, day).iter().map(|p| p.cost()).sum();
    let t = totals(&b, &positions(&b, inv, day));
    // 5 shares of the second lot (605) and the reinvested one (130).
    assert_eq!((held, t.cost), (u(735), u(735)));
    assert_eq!(b.securities_value(inv, day), t.value);
}

#[test]
fn shares_times_price_rounds_half_away_from_zero() {
    assert_eq!(Amount::of_shares(3.0, 33.3333), Amount(999_999));
    assert_eq!(Amount::of_shares(2.5, 0.0001), Amount(3));
    assert_eq!(Amount::of_shares(-2.5, 0.0001), Amount(-3));
    assert_eq!(Amount::of_shares(0.0, 12.0), Amount::ZERO);
}
