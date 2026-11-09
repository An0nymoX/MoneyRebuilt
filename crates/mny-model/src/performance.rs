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
    /// Money in (negative) and out (positive) of the position, the last
    /// one being its value on the valuation day.
    pub flows: Vec<(NaiveDate, f64)>,
}

impl Position {
    /// Cost of the shares held.
    pub fn cost(&self) -> Amount {
        self.lots.iter().map(|l| l.cost).sum()
    }

    pub fn value(&self) -> Option<Amount> {
        if self.quantity.abs() < 1e-9 {
            return Some(Amount::ZERO);
        }
        self.price.map(|(_, p)| Amount((self.quantity * p * Amount::SCALE as f64).round() as i64))
    }

    pub fn unrealized(&self) -> Option<Amount> {
        self.value().map(|v| v - self.cost())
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

    /// Annualized return, all flows considered.
    pub fn xirr(&self) -> Option<f64> {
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
    txns.sort_by_key(|t| (t.date, t.id));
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
                p.quantity -= tr.quantity;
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
        if let Some(v) = p.value().filter(|_| p.is_open()) {
            p.flows.push((day, v.to_f64()));
        }
    }
    out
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
    pub unrealized: Amount,
    pub realized: Amount,
    pub income: Amount,
    /// Positions without a price (valued at cost).
    pub unpriced: usize,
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
    let to = book.info.default_currency;
    let conv = |acct: AccountId, a: Amount| match (book.account_currency(acct).map(|c| c.id), to) {
        (Some(from), Some(to)) if from != to => book.convert(a, from, to).unwrap_or(a),
        _ => a,
    };
    let mut t = Totals::default();
    let mut flows = Vec::new();
    for p in positions {
        let cost = conv(p.account, p.cost());
        match p.value() {
            Some(v) => {
                t.value += conv(p.account, v);
                t.unrealized += conv(p.account, v) - cost;
            }
            None => {
                t.value += cost;
                t.unpriced += 1;
            }
        }
        t.cost += cost;
        t.realized += conv(p.account, p.realized());
        t.income += conv(p.account, p.income_total());
        let rate = factor(book, p.account);
        flows.extend(p.flows.iter().map(|(d, v)| (*d, v * rate)));
    }
    t.xirr = xirr(&flows);
    t
}

/// Exchange rate from an account's currency to the default currency.
fn factor(book: &Book, acct: AccountId) -> f64 {
    let unit = Amount::from_units(1_000_000);
    match (book.account_currency(acct).map(|c| c.id), book.info.default_currency) {
        (Some(from), Some(to)) if from != to => book.convert(unit, from, to).map_or(1.0, |a| a.to_f64() / unit.to_f64()),
        _ => 1.0,
    }
}

/// Realized gains and income per calendar year, in the default currency.
pub fn by_year(book: &Book, positions: &[Position]) -> BTreeMap<i32, (Amount, Amount)> {
    let to = book.info.default_currency;
    let conv = |acct: AccountId, a: Amount| match (book.account_currency(acct).map(|c| c.id), to) {
        (Some(from), Some(to)) if from != to => book.convert(a, from, to).unwrap_or(a),
        _ => a,
    };
    let mut out: BTreeMap<i32, (Amount, Amount)> = BTreeMap::new();
    for p in positions {
        for s in &p.sales {
            out.entry(s.date.year()).or_default().0 += conv(p.account, s.gain());
        }
        for (d, a) in &p.income {
            out.entry(d.year()).or_default().1 += conv(p.account, *a);
        }
    }
    out
}
