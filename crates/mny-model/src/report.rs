//! Report computations over a [`Book`].

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, NaiveDate};

use crate::{AccountId, AccountKind, Amount, Book, Budget, CategoryId, CategoryKind, PayeeId, Transaction, TxnId};

/// Inclusive date range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

impl Period {
    pub fn contains(&self, d: NaiveDate) -> bool {
        d >= self.start && d <= self.end
    }

    pub fn month(year: i32, month: u32) -> Period {
        let start = NaiveDate::from_ymd_opt(year, month, 1).expect("valid month");
        Period { start, end: month_end(start) }
    }

    pub fn year(year: i32) -> Period {
        Period { start: NaiveDate::from_ymd_opt(year, 1, 1).expect("valid year"), end: NaiveDate::from_ymd_opt(year, 12, 31).expect("valid year") }
    }
}

/// A named [`Period`] relative to the as-of date, with one meaning per label
/// on every screen. Screens offer the subset they want.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodPreset {
    ThisMonth,
    LastMonth,
    ThisYear,
    YearToDate,
    LastYear,
    Last12Months,
    /// From the first transaction to the last one or `as_of`, whichever is
    /// later; this year on a Book without transactions.
    AllDates,
}

impl PeriodPreset {
    /// The [`Period`] this preset covers as of `as_of`.
    pub fn period(self, as_of: NaiveDate, book: &Book) -> Period {
        let first_of_month = as_of.with_day(1).unwrap_or(as_of);
        match self {
            Self::ThisMonth => Period::month(as_of.year(), as_of.month()),
            Self::LastMonth => {
                let d = add_months(first_of_month, -1);
                Period::month(d.year(), d.month())
            }
            Self::ThisYear => Period::year(as_of.year()),
            Self::YearToDate => Period { start: Period::year(as_of.year()).start, end: as_of },
            Self::LastYear => Period::year(as_of.year() - 1),
            Self::Last12Months => Period { start: add_months(first_of_month, -11), end: month_end(as_of) },
            Self::AllDates => match book.date_range() {
                Some((first, last)) => Period { start: first, end: last.max(as_of) },
                None => Period::year(as_of.year()),
            },
        }
    }
}

pub fn month_end(d: NaiveDate) -> NaiveDate {
    // The last representable month has no "next month": it ends at MAX.
    d.with_day(1).and_then(|f| f.checked_add_months(chrono::Months::new(1))).and_then(|n| n.pred_opt()).unwrap_or(NaiveDate::MAX)
}

/// `d` moved by `n` months, the day kept or clamped to the month's end;
/// `None` beyond the dates chrono can represent.
pub fn checked_add_months(d: NaiveDate, n: i32) -> Option<NaiveDate> {
    let m = chrono::Months::new(n.unsigned_abs());
    if n >= 0 { d.checked_add_months(m) } else { d.checked_sub_months(m) }
}

/// Like [`checked_add_months`], saturating at the ends of the calendar
/// (dates in a damaged file must not crash the app).
pub fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    checked_add_months(d, n).unwrap_or(if n >= 0 { NaiveDate::MAX } else { NaiveDate::MIN })
}

/// Category-bearing lines of a transaction: the splits, or the whole amount.
/// Transfers are not income or expense and are omitted.
pub fn category_lines(t: &Transaction) -> Vec<(Option<CategoryId>, Amount)> {
    lines_with_memo(t).into_iter().map(|(c, a, _)| (c, a)).collect()
}

/// [`category_lines`] with each line's memo (a split line's own, or else
/// the transaction's).
fn lines_with_memo(t: &Transaction) -> Vec<(Option<CategoryId>, Amount, &str)> {
    if t.is_split() {
        t.splits
            .iter()
            .filter(|s| s.transfer.is_none())
            .map(|s| (s.category, s.amount, if s.memo.is_empty() { t.memo.as_str() } else { s.memo.as_str() }))
            .collect()
    } else if t.transfer.is_some() || t.is_investment() {
        Vec::new()
    } else {
        vec![(t.category, t.amount, t.memo.as_str())]
    }
}

/// Which accounts a report covers.
#[derive(Debug, Clone, Default)]
pub struct AccountFilter {
    /// `None` = Money's default: banking, credit-card and cash accounts
    /// (including investment cash accounts), as listed under "Comptes inclus"
    /// in Money's budget. Assets, loans and investment accounts are left out,
    /// so revaluations and loan principal are not income or spending.
    pub only: Option<HashSet<AccountId>>,
}

impl AccountFilter {
    pub fn includes(&self, book: &Book, a: AccountId) -> bool {
        match &self.only {
            Some(set) => set.contains(&a),
            None => book.account(a).is_some_and(|acc| matches!(acc.kind, AccountKind::Bank | AccountKind::CreditCard | AccountKind::Cash)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CategoryTotal {
    pub category: Option<CategoryId>,
    pub label: String,
    /// Positive = money spent (for expenses) or received (for income).
    pub total: Amount,
    pub count: usize,
}

/// One line counted in a [`CategoryTotal`]: a transaction, or one line of
/// a split.
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryLine {
    /// The total it is counted in (a top-level category when grouped;
    /// `None`: uncategorised).
    pub key: Option<CategoryId>,
    pub txn: TxnId,
    pub date: NaiveDate,
    pub account: AccountId,
    pub payee: Option<PayeeId>,
    /// The line's own category.
    pub category: Option<CategoryId>,
    pub memo: String,
    /// As counted in the total: positive = spent (expenses) or received
    /// (income).
    pub amount: Amount,
}

/// Every income or expense line of `kind` in the period, with the total it
/// belongs to: what [`by_category`] adds up and [`category_detail`] lists.
fn counted_lines(book: &Book, period: Period, filter: &AccountFilter, kind: CategoryKind, rollup: bool) -> Vec<CategoryLine> {
    let mut out = Vec::new();
    for t in book.transactions.iter().filter(|t| period.contains(t.date) && filter.includes(book, t.account)) {
        for (cat, amt, memo) in lines_with_memo(t) {
            let k = cat.and_then(|c| book.category(c)).map(|c| c.kind);
            // Uncategorised lines are classified by sign.
            let line_kind = k.unwrap_or(if amt.is_negative() { CategoryKind::Expense } else { CategoryKind::Income });
            if line_kind != kind {
                continue;
            }
            out.push(CategoryLine {
                key: if rollup { cat.and_then(|c| book.top_category(c)).or(cat) } else { cat },
                txn: t.id,
                date: t.date,
                account: t.account,
                payee: t.payee,
                category: cat,
                memo: memo.to_string(),
                amount: if kind == CategoryKind::Expense { -amt } else { amt },
            });
        }
    }
    out
}

/// The lines behind the totals of [`by_category`] for `keys` (`None`:
/// uncategorised), newest first: what Money shows when a report's category
/// is clicked.
pub fn category_detail(
    book: &Book,
    period: Period,
    filter: &AccountFilter,
    kind: CategoryKind,
    rollup: bool,
    keys: &[Option<CategoryId>],
) -> Vec<CategoryLine> {
    let mut out: Vec<CategoryLine> = counted_lines(book, period, filter, kind, rollup).into_iter().filter(|l| keys.contains(&l.key)).collect();
    out.sort_by(|a, b| b.date.cmp(&a.date).then(b.txn.cmp(&a.txn)));
    out
}

/// Totals per category for one kind, optionally rolled up to top-level categories.
pub fn by_category(book: &Book, period: Period, filter: &AccountFilter, kind: CategoryKind, rollup: bool) -> Vec<CategoryTotal> {
    let mut acc: HashMap<Option<CategoryId>, (Amount, usize)> = HashMap::new();
    for l in counted_lines(book, period, filter, kind, rollup) {
        let e = acc.entry(l.key).or_default();
        e.0 += l.amount;
        e.1 += 1;
    }
    let mut out: Vec<CategoryTotal> = acc
        .into_iter()
        .map(|(category, (total, count))| CategoryTotal {
            category,
            label: category.map(|c| book.category_path(c)).unwrap_or_else(|| "(uncategorised)".into()),
            total,
            count,
        })
        .collect();
    out.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.label.cmp(&b.label)));
    out
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MonthTotals {
    pub year: i32,
    pub month: u32,
    pub income: Amount,
    /// Positive amount spent.
    pub expense: Amount,
}

impl MonthTotals {
    pub fn net(&self) -> Amount {
        self.income - self.expense
    }
}

/// Income and expense per calendar month over a period (every month present).
pub fn monthly_cash_flow(book: &Book, period: Period, filter: &AccountFilter) -> Vec<MonthTotals> {
    let mut map: BTreeMap<(i32, u32), MonthTotals> = BTreeMap::new();
    let mut d = NaiveDate::from_ymd_opt(period.start.year(), period.start.month(), 1).expect("valid");
    while d <= period.end {
        map.insert((d.year(), d.month()), MonthTotals { year: d.year(), month: d.month(), ..Default::default() });
        d = add_months(d, 1);
    }
    for t in book.transactions.iter().filter(|t| period.contains(t.date) && filter.includes(book, t.account)) {
        let Some(m) = map.get_mut(&(t.date.year(), t.date.month())) else { continue };
        for (cat, amt) in category_lines(t) {
            let kind = cat.and_then(|c| book.category(c)).map(|c| c.kind);
            match kind.unwrap_or(if amt.is_negative() { CategoryKind::Expense } else { CategoryKind::Income }) {
                CategoryKind::Income => m.income += amt,
                CategoryKind::Expense => m.expense -= amt,
            }
        }
    }
    map.into_values().collect()
}

/// Month-end net worth of all accounts held in `currency`. Investment
/// accounts are valued at the security price in effect on each date
/// (falling back to net cost when no price is known yet).
pub fn net_worth_series(book: &Book, period: Period, currency: Option<crate::CurrencyId>) -> Vec<(NaiveDate, Amount)> {
    let accts: Vec<&crate::Account> = book.accounts.iter().filter(|a| a.currency.or(book.info.default_currency) == currency).collect();
    let cash_ids: HashSet<AccountId> = accts.iter().filter(|a| a.kind != AccountKind::Investment).map(|a| a.id).collect();
    let inv_ids: HashSet<AccountId> = accts.iter().filter(|a| a.kind == AccountKind::Investment).map(|a| a.id).collect();

    let mut cash: Amount = accts.iter().filter(|a| cash_ids.contains(&a.id)).map(|a| a.opening_balance).sum();
    // (security) -> (quantity, net cost)
    let mut positions: HashMap<crate::SecurityId, (f64, Amount)> = HashMap::new();
    let mut it = book.transactions.iter().filter(|t| cash_ids.contains(&t.account) || inv_ids.contains(&t.account)).peekable();

    let mut points = Vec::new();
    let mut d = month_end(period.start);
    while d <= month_end(period.end) {
        while let Some(t) = it.peek() {
            if t.date > d {
                break;
            }
            if cash_ids.contains(&t.account) {
                cash += t.amount;
            } else if let (Some(sec), Some(trade)) = (t.security, t.trade) {
                let p = positions.entry(sec).or_default();
                match trade.action.share_direction() {
                    1 => p.0 += trade.quantity,
                    -1 => p.0 -= trade.quantity,
                    _ => {}
                }
                if trade.action.share_direction() != 0 {
                    p.1 += t.amount;
                }
            }
            it.next();
        }
        let invested: Amount = positions
            .iter()
            .map(|(&sec, &(qty, cost))| match book.price_on(sec, d) {
                Some(px) => Amount((qty * px * Amount::SCALE as f64).round() as i64),
                None => cost,
            })
            .sum();
        points.push((d, cash + invested));
        d = month_end(add_months(d, 1));
    }
    points
}

#[derive(Debug, Clone)]
pub struct BudgetLine {
    pub category: Option<CategoryId>,
    pub label: String,
    pub kind: CategoryKind,
    /// Budgeted and actual, both positive for the line's natural direction.
    pub budgeted: Amount,
    pub actual: Amount,
    /// Part of `budgeted` that comes from scheduled bills.
    pub from_bills: Amount,
}

impl BudgetLine {
    /// Money's "Écart": favourable when positive.
    pub fn difference(&self) -> Amount {
        match self.kind {
            CategoryKind::Expense => self.budgeted - self.actual,
            CategoryKind::Income => self.actual - self.budgeted,
        }
    }
}

/// Budget versus actual, as Money's "Synthèse budgétaire" computes it.
#[derive(Debug, Clone, Default)]
pub struct BudgetReport {
    pub lines: Vec<BudgetLine>,
    pub income_budgeted: Amount,
    pub income_actual: Amount,
    pub expense_budgeted: Amount,
    pub expense_actual: Amount,
    /// Activity in categories that no budget line covers (not in the totals).
    pub unbudgeted_expense: Amount,
    pub unbudgeted_income: Amount,
}

impl BudgetReport {
    /// Money's "Reste" (income minus spending), budgeted.
    pub fn remaining_budgeted(&self) -> Amount {
        self.income_budgeted - self.expense_budgeted
    }

    /// Money's "Reste", actual.
    pub fn remaining_actual(&self) -> Amount {
        self.income_actual - self.expense_actual
    }
}

/// Budget line covering category `c`: the closest budgeted category at or
/// above it; failing that, the closest non-root ancestor that has budgeted
/// subcategories (Money's implicit "[toutes autres]" line).
fn budget_anchor(book: &Book, budgeted: &HashSet<CategoryId>, groups: &HashSet<CategoryId>, mut c: CategoryId) -> Option<CategoryId> {
    let mut fallback = None;
    for _ in 0..16 {
        if budgeted.contains(&c) {
            return Some(c);
        }
        let cat = book.category(c)?;
        if fallback.is_none() && cat.level >= 1 && groups.contains(&c) {
            fallback = Some(c);
        }
        match cat.parent {
            Some(p) => c = p,
            None => break,
        }
    }
    fallback
}

/// Ancestors (excluding roots) of budgeted categories.
fn budget_groups(book: &Book, budgeted: &HashSet<CategoryId>) -> HashSet<CategoryId> {
    let mut groups = HashSet::new();
    for &b in budgeted {
        let mut cur = book.category(b).and_then(|c| c.parent);
        for _ in 0..16 {
            let Some(p) = cur.and_then(|p| book.category(p)) else { break };
            if p.level >= 1 {
                groups.insert(p.id);
            }
            cur = p.parent;
        }
    }
    groups
}

/// Budgeted vs actual for a period of whole months.
///
/// Rules (matching Money 2005's totals on a real file):
/// * a budget line covers its category and every subcategory without a line
///   of its own (Money's "[toutes]" / "[toutes autres]");
/// * a category whose subcategories are budgeted but which has no line itself
///   gets an implicit "other" line for its remaining subcategories;
/// * planned = item amount per month + every occurrence of a scheduled bill
///   that falls in the period, attributed the same way; bills with no
///   covering line are ignored;
/// * totals and "Reste" are over budget lines only.
pub fn budget_report(book: &Book, budget: &Budget, period: Period, filter: &AccountFilter) -> BudgetReport {
    let budgeted_cats: HashSet<CategoryId> = budget.items.iter().filter_map(|i| i.category).collect();
    let groups = budget_groups(book, &budgeted_cats);
    let anchor = |c: CategoryId| budget_anchor(book, &budgeted_cats, &groups, c);

    // Planned amounts, signed like transactions (expenses negative).
    let mut months = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(period.start.year(), period.start.month(), 1).expect("valid");
    while d <= period.end {
        months.push(d.month());
        d = add_months(d, 1);
    }
    let mut planned: HashMap<CategoryId, Amount> = HashMap::new();
    for item in &budget.items {
        if let Some(c) = item.category {
            *planned.entry(c).or_default() += months.iter().map(|&m| item.for_month(m)).sum::<Amount>();
        }
    }
    let mut from_bills: HashMap<CategoryId, Amount> = HashMap::new();
    for s in &book.scheduled {
        let t = &s.template;
        if !filter.includes(book, t.account) {
            continue;
        }
        let n = s.occurrences_between(period.start, period.end).len() as i64;
        if n == 0 {
            continue;
        }
        for (cat, amt) in category_lines(t) {
            let Some(a) = cat.and_then(anchor) else { continue };
            let total = Amount(amt.0 * n);
            *planned.entry(a).or_default() += total;
            *from_bills.entry(a).or_default() += total;
        }
    }

    // Actuals.
    let mut actual: HashMap<CategoryId, Amount> = HashMap::new();
    let mut report = BudgetReport::default();
    for t in book.transactions.iter().filter(|t| period.contains(t.date) && filter.includes(book, t.account)) {
        for (cat, amt) in category_lines(t) {
            match cat.and_then(anchor) {
                Some(a) => *actual.entry(a).or_default() += amt,
                None => {
                    let kind = cat.and_then(|c| book.category(c)).map(|c| c.kind);
                    match kind.unwrap_or(if amt.is_negative() { CategoryKind::Expense } else { CategoryKind::Income }) {
                        CategoryKind::Expense => report.unbudgeted_expense -= amt,
                        CategoryKind::Income => report.unbudgeted_income += amt,
                    }
                }
            }
        }
    }

    let implicit: HashSet<CategoryId> = planned.keys().chain(actual.keys()).copied().filter(|c| !budgeted_cats.contains(c)).collect();
    for &c in budgeted_cats.iter().chain(implicit.iter()) {
        let Some(cat) = book.category(c) else { continue };
        let p = planned.get(&c).copied().unwrap_or_default();
        let a = actual.get(&c).copied().unwrap_or_default();
        let b = from_bills.get(&c).copied().unwrap_or_default();
        let sign = if cat.kind == CategoryKind::Expense { -1 } else { 1 };
        let label = if budgeted_cats.contains(&c) { book.category_path(c) } else { format!("{} : (other)", book.category_path(c)) };
        let line = BudgetLine {
            category: Some(c),
            label,
            kind: cat.kind,
            budgeted: Amount(p.0 * sign),
            actual: Amount(a.0 * sign),
            from_bills: Amount(b.0 * sign),
        };
        match line.kind {
            CategoryKind::Expense => {
                report.expense_budgeted += line.budgeted;
                report.expense_actual += line.actual;
            }
            CategoryKind::Income => {
                report.income_budgeted += line.budgeted;
                report.income_actual += line.actual;
            }
        }
        if !line.budgeted.is_zero() || !line.actual.is_zero() {
            report.lines.push(line);
        }
    }
    report.lines.sort_by(|a, b| (a.kind == CategoryKind::Expense, &a.label).cmp(&(b.kind == CategoryKind::Expense, &b.label)));
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_math() {
        let d = NaiveDate::from_ymd_opt(2024, 1, 31).unwrap();
        assert_eq!(add_months(d, 1), NaiveDate::from_ymd_opt(2024, 2, 29).unwrap());
        assert_eq!(add_months(d, -2), NaiveDate::from_ymd_opt(2023, 11, 30).unwrap());
        assert_eq!(month_end(d), d);
        assert_eq!(month_end(NaiveDate::from_ymd_opt(2023, 2, 3).unwrap()), NaiveDate::from_ymd_opt(2023, 2, 28).unwrap());
    }

    #[test]
    fn occurrences() {
        use crate::Frequency;
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        let monthly = Frequency { code: 3, count: 1.0 };
        assert_eq!(monthly.occurrence(d(2026, 3, 2), 8), Some(d(2026, 11, 2)));
        // Anchored on the start date, so day 31 is kept where possible.
        assert_eq!(monthly.occurrence(d(2026, 1, 31), 1), Some(d(2026, 2, 28)));
        assert_eq!(monthly.occurrence(d(2026, 1, 31), 2), Some(d(2026, 3, 31)));
        let quarterly = Frequency { code: 4, count: 1.0 };
        assert_eq!(quarterly.occurrence(d(2003, 12, 1), 3), Some(d(2004, 9, 1)));
        let yearly = Frequency { code: 5, count: 1.0 };
        assert_eq!(yearly.occurrence(d(2024, 2, 29), 1), Some(d(2025, 2, 28)));
        let weekly2 = Frequency { code: 2, count: 2.0 };
        assert_eq!(weekly2.occurrence(d(2026, 1, 1), 3), Some(d(2026, 2, 12)));
        let once = Frequency { code: 0, count: 1.0 };
        assert_eq!(once.occurrence(d(2026, 1, 1), 1), None);
    }
}
