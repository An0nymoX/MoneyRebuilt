//! Cash-flow forecast: projected balances from scheduled transactions, as
//! Money's "Prévisions de trésorerie".

use chrono::NaiveDate;

use crate::*;

/// One expected movement of money.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastEvent {
    pub date: NaiveDate,
    pub account: AccountId,
    /// In the forecast's currency.
    pub amount: Amount,
    /// Payee (or category) of the entry.
    pub label: String,
    /// The bill it comes from (`None`: a transaction already entered with a
    /// future date).
    pub bill: Option<i32>,
    /// A bill occurrence that was due before the forecast's start.
    pub overdue: bool,
}

#[derive(Debug, Clone)]
pub struct Forecast {
    pub start: NaiveDate,
    pub end: NaiveDate,
    /// Currency of every amount (the accounts', or the default currency when
    /// they differ).
    pub currency: Option<CurrencyId>,
    /// Balance at the end of `start`, before any forecast event.
    pub opening: Amount,
    /// Events in date order, with the balance after each.
    pub events: Vec<(ForecastEvent, Amount)>,
    /// Balance at the end of each day with events (first point: `start`).
    pub daily: Vec<(NaiveDate, Amount)>,
    /// Lowest balance and the first day it is reached.
    pub lowest: (NaiveDate, Amount),
    /// First day the balance is below zero.
    pub first_negative: Option<NaiveDate>,
}

impl Forecast {
    /// Balance at the end of `day`.
    pub fn balance_on(&self, day: NaiveDate) -> Amount {
        let i = self.daily.partition_point(|(d, _)| *d <= day);
        if i == 0 { self.opening } else { self.daily[i - 1].1 }
    }
}

/// The accounts a forecast covers by default: open bank, cash and credit
/// card accounts.
pub fn default_accounts(book: &Book) -> Vec<AccountId> {
    book.accounts
        .iter()
        .filter(|a| !a.closed && matches!(a.kind, AccountKind::Bank | AccountKind::Cash | AccountKind::CreditCard))
        .map(|a| a.id)
        .collect()
}

/// Projects the combined balance of `accounts` from `start` (today) to `end`.
pub fn forecast(book: &Book, accounts: &[AccountId], start: NaiveDate, end: NaiveDate) -> Forecast {
    let selected = |a: AccountId| accounts.contains(&a);
    let currencies: Vec<Option<CurrencyId>> = accounts.iter().map(|a| book.account_currency(*a).map(|c| c.id)).collect();
    let currency = match currencies.first() {
        Some(first) if currencies.iter().all(|c| c == first) => *first,
        _ => book.info.default_currency,
    };
    // Amount of `acct` expressed in the forecast's currency.
    let conv = |acct: AccountId, a: Amount| -> Amount {
        match (book.account_currency(acct).map(|c| c.id), currency) {
            (Some(from), Some(to)) if from != to => book.convert(a, from, to).unwrap_or(a),
            _ => a,
        }
    };

    let mut opening = Amount::ZERO;
    for &a in accounts {
        let Some(acct) = book.account(a) else { continue };
        let mut bal = acct.opening_balance;
        for t in book.transactions_for(a).filter(|t| t.date <= start) {
            bal += t.amount;
        }
        opening += conv(a, bal);
    }

    let mut events = Vec::new();
    // Transactions already entered with a future date.
    for t in book.transactions.iter().filter(|t| t.date > start && t.date <= end && selected(t.account)) {
        events.push(ForecastEvent {
            date: t.date,
            account: t.account,
            amount: conv(t.account, t.amount),
            label: label(book, t),
            bill: None,
            overdue: false,
        });
    }
    // Bills not yet recorded; overdue ones count as due today.
    for s in &book.scheduled {
        let t = &s.template;
        for (_, due) in s.unpaid_until(end) {
            let (date, overdue) = if due < start { (start, true) } else { (due, false) };
            let mut push = |account: AccountId, amount: Amount| {
                events.push(ForecastEvent { date, account, amount: conv(account, amount), label: label(book, t), bill: Some(s.id), overdue });
            };
            if selected(t.account) {
                push(t.account, t.amount);
            }
            if let Some(other) = t.transfer.filter(|o| selected(*o)) {
                push(other, other_side(book, t.account, other, -t.amount));
            }
            for line in &t.splits {
                if let Some(other) = line.transfer.filter(|o| selected(*o)) {
                    push(other, other_side(book, t.account, other, -line.amount));
                }
            }
        }
    }
    events.sort_by(|a, b| a.date.cmp(&b.date).then(b.overdue.cmp(&a.overdue)).then(a.amount.cmp(&b.amount).reverse()));

    let mut running = opening;
    let mut daily: Vec<(NaiveDate, Amount)> = vec![(start, opening)];
    let mut with_balance = Vec::with_capacity(events.len());
    for e in events {
        running += e.amount;
        match daily.last_mut() {
            Some(last) if last.0 == e.date => last.1 = running,
            _ => daily.push((e.date, running)),
        }
        with_balance.push((e, running));
    }
    let lowest = daily.iter().copied().min_by_key(|(d, b)| (*b, *d)).unwrap_or((start, opening));
    let first_negative = daily.iter().find(|(_, b)| b.is_negative()).map(|(d, _)| *d);
    Forecast { start, end, currency, opening, events: with_balance, daily, lowest, first_negative }
}

/// What a transfer brings into `to` for `amount` leaving `from` (converted
/// when the currencies differ).
fn other_side(book: &Book, from: AccountId, to: AccountId, amount: Amount) -> Amount {
    match (book.account_currency(from).map(|c| c.id), book.account_currency(to).map(|c| c.id)) {
        (Some(a), Some(b)) if a != b => book.convert(amount, a, b).unwrap_or(amount),
        _ => amount,
    }
}

fn label(book: &Book, t: &Transaction) -> String {
    if t.payee.is_some() { book.payee_name(t.payee).to_string() } else { book.category_label(t) }
}
