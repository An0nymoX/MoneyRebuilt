//! Investment performance: lots (first in, first out), realized and
//! unrealized gains, income, and the annualized return (XIRR) of each
//! position, account and of the whole portfolio.
//!
//! Amounts of a position are in its account's currency; portfolio totals
//! are converted to the file's default currency.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

use crate::*;

/// Shares bought together, still held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lot {
    pub date: NaiveDate,
    pub quantity: f64,
    /// What they cost, commission included.
    pub cost: Amount,
}

/// Shares sold, matched with the oldest lots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sale {
    pub date: NaiveDate,
    pub quantity: f64,
    /// Received, net of commission.
    pub proceeds: Amount,
    /// Cost of the lots sold.
    pub basis: Amount,
    /// Date of the oldest lot sold from.
    pub bought: NaiveDate,
}

impl Sale {
    pub fn gain(&self) -> Amount {
        self.proceeds - self.basis
    }
}

/// One security in one investment account.
#[derive(Debug, Clone)]
pub struct Position {
    pub account: AccountId,
    pub security: SecurityId,
    pub quantity: f64,
    pub lots: Vec<Lot>,
    pub sales: Vec<Sale>,
    /// Dividends and interest, paid or reinvested: (date, amount).
    pub income: Vec<(NaiveDate, Amount)>,
    /// Price used for the value, and its date.
    pub price: Option<(NaiveDate, f64)>,
    /// Valuation day.
    pub day: NaiveDate,
    /// Money in (negative) and out (positive) of the position, the last
    /// one being its value on the valuation day (when it has a price).
    pub flows: Vec<(NaiveDate, f64)>,
}

impl Position {
    /// Cost of the shares held.
    pub fn cost(&self) -> Amount {
        self.lots.iter().map(|l| l.cost).sum()
    }

    /// Value at the price on or before the valuation day; `None` while
    /// shares are held without a price.
    pub fn market_value(&self) -> Option<Amount> {
        if !self.is_open() {
            return Some(Amount::ZERO);
        }
        self.price.map(|(_, p)| Amount::of_shares(self.quantity, p))
    }

    /// Value on the valuation day, at **Cost** when there is no price yet.
    pub fn value(&self) -> Amount {
        self.market_value().unwrap_or_else(|| self.cost())
    }

    pub fn unrealized(&self) -> Option<Amount> {
        self.market_value().map(|v| v - self.cost())
    }

    pub fn realized(&self) -> Amount {
        self.sales.iter().map(Sale::gain).sum()
    }

    pub fn income_total(&self) -> Amount {
        self.income.iter().map(|(_, a)| *a).sum()
    }

    /// Realized + unrealized gains + income.
    pub fn total_return(&self) -> Amount {
        self.realized() + self.unrealized().unwrap_or(Amount::ZERO) + self.income_total()
    }

    /// Annualized return, all flows considered. `None` while shares held
    /// have no price: their value is unknown.
    pub fn xirr(&self) -> Option<f64> {
        if self.is_open() && self.price.is_none() {
            return None;
        }
        xirr(&self.flows)
    }

    pub fn is_open(&self) -> bool {
        self.quantity.abs() > 1e-9
    }
}

/// Positions of an investment account valued on `day` (sold-out ones
/// included, for their realized gains), by security.
pub fn positions(book: &Book, acct: AccountId, day: NaiveDate) -> Vec<Position> {
    let mut txns: Vec<&Transaction> = book.transactions_for(acct).filter(|t| t.date <= day && t.security.is_some() && t.trade.is_some()).collect();
    // On one day, shares come in before they go out, whatever order they
    // were entered in: a sale entered before that day's purchase still
    // takes the oldest lots, and never finds none.
    txns.sort_by_key(|t| (t.date, t.trade.map_or(0, |tr| -tr.action.share_direction()), t.id));
    let mut map: BTreeMap<SecurityId, Position> = BTreeMap::new();
    for t in txns {
        let (Some(sec), Some(tr)) = (t.security, t.trade) else { continue };
        let p = map.entry(sec).or_insert_with(|| Position {
            account: acct,
            security: sec,
            quantity: 0.0,
            lots: Vec::new(),
            sales: Vec::new(),
            income: Vec::new(),
            price: None,
            day,
            flows: Vec::new(),
        });
        let amount = t.amount;
        match tr.action {
            InvestAction::Buy | InvestAction::AddShares => {
                p.lots.push(Lot { date: t.date, quantity: tr.quantity, cost: amount });
                p.quantity += tr.quantity;
                p.flows.push((t.date, -amount.to_f64()));
            }
            InvestAction::ReinvestDividend | InvestAction::ReinvestInterest => {
                // Income received and bought back at once: no money in or out.
                p.lots.push(Lot { date: t.date, quantity: tr.quantity, cost: amount });
                p.quantity += tr.quantity;
                p.income.push((t.date, amount));
            }
            InvestAction::Sell | InvestAction::RemoveShares => {
                let (basis, bought) = take_lots(&mut p.lots, tr.quantity);
                // Selling more than held (an entry missing in the file)
                // leaves none, not a negative holding.
                p.quantity = (p.quantity - tr.quantity).max(0.0);
                let out = -amount;
                // Shares moved out are not sold: no gain.
                let proceeds = if tr.action == InvestAction::Sell { out } else { basis };
                p.sales.push(Sale { date: t.date, quantity: tr.quantity, proceeds, basis, bought: bought.unwrap_or(t.date) });
                p.flows.push((t.date, out.to_f64()));
            }
            InvestAction::Dividend | InvestAction::Interest => {
                p.income.push((t.date, -amount));
                p.flows.push((t.date, (-amount).to_f64()));
            }
            InvestAction::ReturnOfCapital => {
                let back = -amount;
                let excess = reduce_cost(&mut p.lots, back);
                if !excess.is_zero() {
                    p.sales.push(Sale { date: t.date, quantity: 0.0, proceeds: excess, basis: Amount::ZERO, bought: t.date });
                }
                p.flows.push((t.date, back.to_f64()));
            }
            InvestAction::Other(_) => {}
        }
    }
    let mut out: Vec<Position> = map.into_values().collect();
    for p in &mut out {
        if p.quantity.abs() < 1e-9 {
            p.quantity = 0.0;
        }
        p.price = book.prices.get(&p.security).and_then(|v| {
            let i = v.partition_point(|(d, _)| *d <= day);
            (i > 0).then(|| v[i - 1])
        });
        if let Some(v) = p.market_value().filter(|_| p.is_open()) {
            p.flows.push((day, v.to_f64()));
        }
    }
    out
}

/// What an investment account holds on `day`: its open positions, by
/// security.
pub fn open_positions(book: &Book, acct: AccountId, day: NaiveDate) -> Vec<Position> {
    positions(book, acct, day).into_iter().filter(Position::is_open).collect()
}

/// Removes `quantity` shares from the oldest lots; returns their cost and
/// the date of the oldest one.
fn take_lots(lots: &mut Vec<Lot>, quantity: f64) -> (Amount, Option<NaiveDate>) {
    let mut left = quantity;
    let mut basis = Amount::ZERO;
    let first = lots.first().map(|l| l.date);
    while left > 1e-9 && !lots.is_empty() {
        let lot = &mut lots[0];
        if lot.quantity <= left + 1e-9 {
            left -= lot.quantity;
            basis += lot.cost;
            lots.remove(0);
        } else {
            let part = Amount((lot.cost.0 as f64 * left / lot.quantity).round() as i64);
            lot.cost -= part;
            lot.quantity -= left;
            basis += part;
            left = 0.0;
        }
    }
    (basis, first)
}

/// Lowers the cost of the lots held by `back` (pro rata); returns what goes
/// beyond their cost (a gain).
fn reduce_cost(lots: &mut [Lot], back: Amount) -> Amount {
    let total: Amount = lots.iter().map(|l| l.cost).sum();
    if total <= Amount::ZERO {
        return back;
    }
    let applied = back.min(total);
    let mut done = Amount::ZERO;
    let n = lots.len();
    for (i, l) in lots.iter_mut().enumerate() {
        let part = if i + 1 == n { applied - done } else { Amount((applied.0 as f64 * l.cost.0 as f64 / total.0 as f64).round() as i64) };
        l.cost -= part;
        done += part;
    }
    back - applied
}

/// Annualized internal rate of return of dated flows (XIRR, actual/365).
/// `None` without both money in and out, over less than a month, or when
/// it does not converge.
pub fn xirr(flows: &[(NaiveDate, f64)]) -> Option<f64> {
    let first = flows.iter().map(|f| f.0).min()?;
    let last = flows.iter().map(|f| f.0).max()?;
    if (last - first).num_days() < 30 || !flows.iter().any(|f| f.1 < 0.0) || !flows.iter().any(|f| f.1 > 0.0) {
        return None;
    }
    let years: Vec<(f64, f64)> = flows.iter().map(|(d, v)| ((*d - first).num_days() as f64 / 365.0, *v)).collect();
    let npv = |r: f64| years.iter().map(|(t, v)| v / (1.0 + r).powf(*t)).sum::<f64>();
    // Bisection on (-99.99 %, +10 000 %): NPV falls as the rate rises when
    // money goes in first.
    let (mut lo, mut hi) = (-0.9999, 100.0);
    let (flo, fhi) = (npv(lo), npv(hi));
    if !flo.is_finite() || !fhi.is_finite() || flo.signum() == fhi.signum() {
        return None;
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        let f = npv(mid);
        if f.abs() < 1e-7 || (hi - lo) < 1e-10 {
            return Some(mid);
        }
        if f.signum() == flo.signum() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

/// Totals of several positions, in one currency.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub value: Amount,
    pub cost: Amount,
    /// Cost of the positions with a price, which the unrealized gain is
    /// measured against.
    pub priced_cost: Amount,
    pub unrealized: Amount,
    pub realized: Amount,
    pub income: Amount,
    /// Positions without a price (valued at cost).
    pub unpriced: usize,
    /// Positions in a currency without an exchange rate to the default
    /// one (counted without conversion).
    pub unconverted: usize,
    pub xirr: Option<f64>,
}

impl Totals {
    pub fn total_return(&self) -> Amount {
        self.unrealized + self.realized + self.income
    }
}

/// Every investment account's positions on `day`, with the account's
/// currency.
pub fn portfolio(book: &Book, day: NaiveDate) -> Vec<Position> {
    book.accounts.iter().filter(|a| a.kind == AccountKind::Investment && !a.is_watch_list()).flat_map(|a| positions(book, a.id, day)).collect()
}

/// Totals of `positions` in the default currency.
pub fn totals(book: &Book, positions: &[Position]) -> Totals {
    let mut t = Totals::default();
    let mut flows = Vec::new();
    for p in positions {
        let rate = factor(book, p.account);
        if rate.is_none() {
            t.unconverted += 1;
        }
        let conv = |a: Amount| to_default(book, p.account, a).unwrap_or(a);
        let cost = conv(p.cost());
        t.cost += cost;
        match p.market_value() {
            Some(v) => {
                let v = conv(v);
                t.value += v;
                t.unrealized += v - cost;
                t.priced_cost += cost;
            }
            None => {
                // Counted at cost, in the value and the return alike.
                t.value += cost;
                t.unpriced += 1;
                flows.push((p.day, cost.to_f64()));
            }
        }
        t.realized += conv(p.realized());
        t.income += conv(p.income_total());
        let rate = rate.unwrap_or(1.0);
        flows.extend(p.flows.iter().map(|(d, v)| (*d, v * rate)));
    }
    t.xirr = xirr(&flows);
    t
}

/// `a`, in `acct`'s currency, converted to the default currency; `None`
/// without an exchange rate.
fn to_default(book: &Book, acct: AccountId, a: Amount) -> Option<Amount> {
    match (book.account_currency(acct).map(|c| c.id), book.info.default_currency) {
        (Some(from), Some(to)) if from != to => book.convert(a, from, to),
        _ => Some(a),
    }
}

/// Exchange rate from an account's currency to the default currency.
fn factor(book: &Book, acct: AccountId) -> Option<f64> {
    let unit = Amount::from_units(1_000_000);
    to_default(book, acct, unit).map(|a| a.to_f64() / unit.to_f64())
}

/// Realized gains and income per calendar year, in the default currency.
pub fn by_year(book: &Book, positions: &[Position]) -> BTreeMap<i32, (Amount, Amount)> {
    let mut out: BTreeMap<i32, (Amount, Amount)> = BTreeMap::new();
    for p in positions {
        let conv = |a: Amount| to_default(book, p.account, a).unwrap_or(a);
        for s in &p.sales {
            out.entry(s.date.year()).or_default().0 += conv(s.gain());
        }
        for (d, a) in &p.income {
            out.entry(d.year()).or_default().1 += conv(*a);
        }
    }
    out
}

/// The day to value investments on when the data stops at `last`: the
/// newest price, if later, so that a file not updated for a while is
/// valued with its latest quotes, as its holdings are.
pub fn valuation_day(book: &Book, last: NaiveDate) -> NaiveDate {
    book.prices.values().filter_map(|v| v.last()).map(|p| p.0).max().map_or(last, |p| p.max(last))
}
