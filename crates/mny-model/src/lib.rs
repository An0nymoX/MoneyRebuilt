//! Personal-finance domain model. A Book opens from and saves into a Money
//! (.mny) file only through [`money::open`] and [`money::save`], and into
//! MoneyRebuilt's own file through [`store`].

mod amount;
mod category_tree;
mod defaults;
pub mod edit;
pub mod exchange;
pub mod forecast;
pub mod loan;
pub mod money;
pub mod net_worth;
pub mod performance;
pub mod reconcile;
pub mod report;
pub mod search;
pub mod store;

pub use amount::Amount;
pub use category_tree::{Rollup, category_lines};
pub use chrono::NaiveDate;
pub use edit::{AccountInput, EditError, LineInput, ScheduleEnd, ScheduleInput, Target, TradeInput, TxnInput};
pub use money::LoadError;

pub use net_worth::NetWorth;

use std::collections::HashMap;

pub type AccountId = i32;
pub type CategoryId = i32;
pub type PayeeId = i32;
pub type CurrencyId = i32;
pub type TxnId = i32;
pub type SecurityId = i32;

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AccountKind {
    Bank,
    CreditCard,
    Cash,
    Asset,
    Liability,
    Investment,
    Loan,
    Other(i32),
}

impl AccountKind {
    /// Sort order and grouping used in the account list.
    pub fn group(self) -> AccountGroup {
        match self {
            Self::Bank | Self::Cash => AccountGroup::Banking,
            Self::CreditCard => AccountGroup::Credit,
            Self::Investment => AccountGroup::Investments,
            Self::Asset => AccountGroup::Assets,
            Self::Liability | Self::Loan => AccountGroup::Liabilities,
            Self::Other(_) => AccountGroup::Other,
        }
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AccountGroup {
    Banking,
    Credit,
    Investments,
    Assets,
    Liabilities,
    Other,
}

impl AccountGroup {
    pub const ALL: [AccountGroup; 6] = [Self::Banking, Self::Credit, Self::Investments, Self::Assets, Self::Liabilities, Self::Other];
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Account {
    pub id: AccountId,
    pub name: String,
    pub kind: AccountKind,
    pub opening_balance: Amount,
    pub opened: Option<NaiveDate>,
    pub currency: Option<CurrencyId>,
    pub closed: bool,
    pub favorite: bool,
    /// Linked account (investment ↔ cash, loan ↔ asset).
    pub related: Option<AccountId>,
    pub credit_limit: Option<Amount>,
    pub number: String,
    pub comment: String,
    /// Money's "securities to watch" list: an investment account that holds
    /// no money.
    #[serde(default)]
    pub watch_list: bool,
    /// Terms of a loan (Money's loan wizard).
    #[serde(default)]
    pub loan: Option<loan::LoanTerms>,
}

impl Account {
    /// Money's "securities to watch" list: holds no money.
    pub fn is_watch_list(&self) -> bool {
        self.kind == AccountKind::Investment && self.watch_list
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CategoryKind {
    Income,
    Expense,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub parent: Option<CategoryId>,
    pub level: i32,
    pub kind: CategoryKind,
    pub hidden: bool,
    pub tax_related: bool,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Payee {
    pub id: PayeeId,
    pub name: String,
    pub hidden: bool,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Currency {
    pub id: CurrencyId,
    pub name: String,
    pub iso: String,
    pub hidden: bool,
    /// Display symbol stored in `CRNC.rgbFormat` (UTF-16 at bytes 2..16).
    pub stored_symbol: String,
}

impl Currency {
    pub(crate) fn symbol_from_format(blob: &[u8]) -> String {
        let Some(bytes) = blob.get(2..16) else { return String::new() };
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units).trim().to_string()
    }

    pub fn symbol(&self) -> &str {
        if !self.stored_symbol.is_empty() {
            return &self.stored_symbol;
        }
        match self.iso.as_str() {
            "EUR" => "€",
            "USD" => "$",
            "GBP" => "£",
            "JPY" => "¥",
            "CHF" => "CHF",
            "CAD" => "$CA",
            "FRF" => "F",
            other => other,
        }
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Uncleared,
    Cleared,
    Reconciled,
}

impl Status {
    pub fn marker(self) -> &'static str {
        match self {
            Self::Uncleared => "",
            Self::Cleared => "C",
            Self::Reconciled => "R",
        }
    }
}

/// One line of a split transaction.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Split {
    pub id: TxnId,
    pub category: Option<CategoryId>,
    pub transfer: Option<AccountId>,
    /// The other **Leg** of a transfer line: its Mirror leg, a transaction
    /// in `transfer` whose `split_parent` is this line's transaction.
    /// Files written before it was named call it `peer`.
    #[serde(default, alias = "peer")]
    pub other_leg: Option<TxnId>,
    pub amount: Amount,
    pub memo: String,
}

impl Split {
    /// A split line with a `transfer` is always the Entered leg: the Mirror
    /// leg is a transaction of its own in the other account.
    pub fn leg(&self) -> Option<Leg> {
        self.transfer.map(|_| Leg::Entered)
    }
}

/// Investment action. Its Money codes are in [`money::codes::invest_action`].
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum InvestAction {
    Buy,
    Sell,
    Dividend,
    Interest,
    ReturnOfCapital,
    ReinvestDividend,
    ReinvestInterest,
    RemoveShares,
    AddShares,
    Other(i32),
}

impl InvestAction {
    /// +1 adds shares, -1 removes them, 0 leaves the position unchanged.
    pub fn share_direction(self) -> i32 {
        match self {
            Self::Buy | Self::ReinvestDividend | Self::ReinvestInterest | Self::AddShares => 1,
            Self::Sell | Self::RemoveShares => -1,
            _ => 0,
        }
    }
}

/// Trade details from `TRN_INV`.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq)]
pub struct Trade {
    pub action: InvestAction,
    pub quantity: f64,
    pub price: f64,
    pub commission: Amount,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Transaction {
    pub trade: Option<Trade>,
    pub id: TxnId,
    pub account: AccountId,
    pub date: NaiveDate,
    pub amount: Amount,
    pub payee: Option<PayeeId>,
    pub category: Option<CategoryId>,
    /// Other side of a transfer.
    pub transfer: Option<AccountId>,
    /// The other **Leg** of this Transfer, when both Legs are transactions.
    #[serde(default)]
    pub other_leg: Option<TxnId>,
    /// For the Mirror leg of a split's transfer line: the split transaction
    /// whose line this Leg mirrors (that line's `other_leg` is this one).
    /// Files written before these links were named store both this and
    /// `other_leg` as `peer`; `store` tells them apart on load.
    #[serde(default)]
    pub split_parent: Option<TxnId>,
    pub memo: String,
    pub number: String,
    pub status: Status,
    pub splits: Vec<Split>,
    pub security: Option<SecurityId>,
    /// This is the **Mirror leg** of its Transfer (created in the other
    /// account); a transaction with a `transfer` that is not is the
    /// **Entered leg**.
    #[serde(default)]
    pub mirror: bool,
}

/// The side of a **Transfer** a transaction or split line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    /// The Leg the user typed.
    Entered,
    /// The Leg created in the other account to match the Entered leg.
    Mirror,
}

impl Transaction {
    pub fn is_split(&self) -> bool {
        !self.splits.is_empty()
    }
    pub fn is_transfer(&self) -> bool {
        self.transfer.is_some()
    }
    /// An investment transaction: one that carries a trade.
    pub fn is_investment(&self) -> bool {
        self.trade.is_some()
    }
    /// Which Leg of a Transfer this is; `None` when it is not one.
    pub fn leg(&self) -> Option<Leg> {
        self.transfer.map(|_| if self.mirror { Leg::Mirror } else { Leg::Entered })
    }
}

/// A recurring scheduled transaction (bill / deposit).
///
/// Money anchors a series on its first occurrence (`BILL.dt`) and records
/// progress as the index of the next unpaid occurrence (`iinstNextUnpaid`),
/// so the next due date is `dt` advanced by that many periods.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Scheduled {
    pub id: i32,
    pub template: Transaction,
    pub frequency: Frequency,
    /// First occurrence of the series (`BILL.dt`).
    pub start: Option<NaiveDate>,
    /// 0-based index of the next unpaid occurrence (`iinstNextUnpaid`).
    pub next_index: i32,
    /// Next due date; `None` when the series is finished.
    pub next_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    /// Total number of occurrences (`cInstMax`), if limited.
    pub max_count: Option<i32>,
    pub finished: bool,
    /// Recorded automatically this many days before each due date
    /// (`BILL.cDaysAutoEnter`; -1 there when recorded by hand).
    #[serde(default)]
    pub auto_enter: Option<u32>,
}

impl Scheduled {
    pub fn remaining(&self) -> Option<i32> {
        self.max_count.map(|m| (m - self.next_index).max(0))
    }

    /// Whether the next occurrence is due by `day` (overdue included).
    pub fn due_by(&self, day: NaiveDate) -> bool {
        !self.finished && self.next_date.is_some_and(|d| d <= day)
    }

    /// The occurrences not yet recorded, up to `to`: (index, date), the
    /// first one being the next due (possibly overdue).
    pub fn unpaid_until(&self, to: NaiveDate) -> Vec<(i32, NaiveDate)> {
        let Some(start) = self.start else { return Vec::new() };
        if self.finished {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut n = self.next_index.max(0);
        while out.len() < 10_000 {
            if self.max_count.is_some_and(|m| n >= m) {
                break;
            }
            let Some(d) = self.frequency.occurrence(start, n) else { break };
            if d > to || self.end_date.is_some_and(|e| d > e) {
                break;
            }
            out.push((n, d));
            if self.frequency.code == 0 {
                break; // once
            }
            n += 1;
        }
        out
    }

    /// Every occurrence of the series dated within `[from, to]`, whether
    /// already paid or not (budgets count both).
    pub fn occurrences_between(&self, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        let Some(start) = self.start else { return Vec::new() };
        let mut out = Vec::new();
        let mut n = 0;
        while n < 200_000 {
            if self.max_count.is_some_and(|m| n >= m) {
                break;
            }
            let Some(d) = self.frequency.occurrence(start, n) else { break };
            if d > to || self.end_date.is_some_and(|e| d > e) {
                break;
            }
            if d >= from {
                out.push(d);
            }
            n += 1;
        }
        out
    }
}

/// Recurrence: Money stores a unit code (`frq`) and a multiplier (`cFrqInst`).
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq)]
pub struct Frequency {
    pub code: i32,
    pub count: f64,
}

impl Frequency {
    /// Approximate number of occurrences per year, used for budgeting.
    /// Confirmed from data: 3 = monthly (groceries, phone), 4 = quarterly
    /// (loan paid every 3 months), 5 = yearly (income tax, insurance).
    /// 0–2 (once/daily/weekly) are inferred from the code order.
    pub fn per_year(self) -> f64 {
        let base = match self.code {
            0 => 0.0,
            1 => 365.0,
            2 => 52.0,
            3 => 12.0,
            4 => 4.0,
            5 => 1.0,
            _ => 12.0,
        };
        if self.count > 0.0 { base / self.count } else { base }
    }

    /// Date of occurrence `n` (0-based) of a series anchored at `start`.
    pub fn occurrence(self, start: NaiveDate, n: i32) -> Option<NaiveDate> {
        if n <= 0 {
            return Some(start);
        }
        let count = if self.count > 0.0 { self.count } else { 1.0 };
        let whole = count.fract().abs() < 1e-9;
        let months = |per: i32| -> Option<NaiveDate> {
            if whole {
                report::checked_add_months(start, n.checked_mul(per)?.checked_mul(count as i32)?)
            } else {
                start.checked_add_signed(chrono::Duration::try_days((30.436_875 * per as f64 * count * n as f64).round() as i64)?)
            }
        };
        let days = |per: f64| start.checked_add_signed(chrono::Duration::try_days((per * count * n as f64).round() as i64)?);
        match self.code {
            0 => None,
            1 => days(1.0),
            2 => days(7.0),
            3 => months(1),
            4 => months(3),
            5 => months(12),
            _ => months(1),
        }
    }

    /// English label, the same on every screen ("Monthly", "Every 2 weeks").
    /// A multiplier without a name of its own reads "Every 3 × weekly".
    pub fn label(self) -> String {
        let unit = match self.code {
            0 => "once",
            1 => "daily",
            2 => "weekly",
            3 => "monthly",
            4 => "quarterly",
            5 => "yearly",
            _ => "custom",
        };
        let n = if self.count > 0.0 { self.count } else { 1.0 };
        let named = |c: f64| (n - c).abs() < 1e-9;
        let name = match self.code {
            0 => Some("Once"),
            _ if named(1.0) => Some(match self.code {
                1 => "Daily",
                2 => "Weekly",
                3 => "Monthly",
                4 => "Quarterly",
                5 => "Yearly",
                _ => "Custom",
            }),
            2 if named(2.0) => Some("Every 2 weeks"),
            2 if named(4.0) => Some("Every 4 weeks"),
            3 if named(2.0) => Some("Every 2 months"),
            3 if named(4.0) => Some("Every 4 months"),
            3 if named(6.0) => Some("Every 6 months"),
            5 if named(2.0) => Some("Every 2 years"),
            _ => None,
        };
        name.map_or_else(|| format!("Every {n} × {unit}"), str::to_string)
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct BudgetItem {
    pub category: Option<CategoryId>,
    pub name: String,
    pub frequency: Frequency,
    pub amount_per_period: Amount,
    /// Optional per-month overrides (January..December).
    pub monthly: [Option<Amount>; 12],
}

impl BudgetItem {
    /// Budgeted amount for a calendar month (1..=12).
    pub fn for_month(&self, month: u32) -> Amount {
        if let Some(a) = self.monthly.get(month as usize - 1).copied().flatten() {
            return a;
        }
        Amount((self.amount_per_period.0 as f64 * self.frequency.per_year() / 12.0).round() as i64)
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Budget {
    pub id: i32,
    /// Stored name; often empty in Money files.
    pub name: String,
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    /// Last modification (`BGT.dtSerial`).
    pub modified: Option<NaiveDate>,
    /// Money's "essential" budget (`BGT.fSimple`), which works per bucket.
    pub simple: bool,
    pub items: Vec<BudgetItem>,
}

impl Book {
    /// The budget Money shows by default. Money 2005 keeps the choice
    /// outside the budget tables; on the files checked so far it is the
    /// lowest-numbered advanced budget that has amounts (inferred; verified
    /// against Money's totals on one real file).
    pub fn default_budget(&self) -> Option<&Budget> {
        if let Some(b) = self.info.active_budget.and_then(|id| self.budgets.iter().find(|b| b.id == id)) {
            return Some(b);
        }
        let usable = |b: &&Budget| b.items.iter().any(|i| !i.amount_per_period.is_zero());
        self.budgets
            .iter()
            .filter(|b| !b.simple)
            .filter(usable)
            .min_by_key(|b| b.id)
            .or_else(|| self.budgets.iter().filter(usable).min_by_key(|b| b.id))
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Security {
    pub id: SecurityId,
    pub name: String,
    pub symbol: String,
}

/// File-level settings from the `DHD` table.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, Default, PartialEq)]
pub struct FileInfo {
    pub default_currency: Option<CurrencyId>,
    pub lcid: Option<i32>,
    /// Budget chosen by the user (MoneyRebuilt files); otherwise the
    /// default follows Money's rule.
    #[serde(default)]
    pub active_budget: Option<i32>,
    /// Identity of the Money file the data came from (`DHD.mguidFile`): a
    /// book is only written back into that file.
    #[serde(default)]
    pub money_file: Option<String>,
}

/// Everything loaded from one file, with lookup indexes.
///
/// Outside the model a Book changes only through its edits, which keep the
/// indexes and the order of transactions right. The file formats build one
/// with [`Book::from_parts`], which re-indexes. Its serialized shape (the
/// native file) is the one [`Parts`] reads back.
#[derive(Debug, serde::Serialize, Clone, Default)]
pub struct Book {
    pub(crate) info: FileInfo,
    pub(crate) accounts: Vec<Account>,
    pub(crate) categories: Vec<Category>,
    pub(crate) payees: Vec<Payee>,
    pub(crate) currencies: Vec<Currency>,
    /// Posted, top-level transactions sorted by (date, id).
    pub(crate) transactions: Vec<Transaction>,
    pub(crate) scheduled: Vec<Scheduled>,
    pub(crate) budgets: Vec<Budget>,
    pub(crate) securities: Vec<Security>,
    /// Price history per security, sorted by date.
    pub(crate) prices: HashMap<SecurityId, Vec<(NaiveDate, f64)>>,
    /// Exchange rates: (from, to) -> (date, rate) meaning 1 `from` = rate `to`.
    #[serde(serialize_with = "pair_map::serialize")]
    pub(crate) rates: HashMap<(CurrencyId, CurrencyId), (NaiveDate, f64)>,
    /// Next identifier for transactions, split lines and templates.
    pub(crate) next_txn_id: TxnId,
    /// Lines skipped while loading (orphans, unknown accounts).
    #[serde(skip)]
    pub(crate) skipped: usize,

    #[serde(skip)]
    acct_idx: HashMap<AccountId, usize>,
    #[serde(skip)]
    cat_idx: HashMap<CategoryId, usize>,
    #[serde(skip)]
    payee_idx: HashMap<PayeeId, usize>,
    #[serde(skip)]
    crnc_idx: HashMap<CurrencyId, usize>,
    #[serde(skip)]
    txn_idx: HashMap<TxnId, usize>,
}

/// What a Book is made of, without its indexes: what the file formats fill
/// in before [`Book::from_parts`] builds the Book. Reads the native file's
/// shape, which [`Book`] writes.
#[derive(Debug, serde::Deserialize, Default)]
pub(crate) struct Parts {
    pub(crate) info: FileInfo,
    pub(crate) accounts: Vec<Account>,
    pub(crate) categories: Vec<Category>,
    pub(crate) payees: Vec<Payee>,
    pub(crate) currencies: Vec<Currency>,
    /// Posted, top-level transactions, in any order.
    pub(crate) transactions: Vec<Transaction>,
    pub(crate) scheduled: Vec<Scheduled>,
    pub(crate) budgets: Vec<Budget>,
    pub(crate) securities: Vec<Security>,
    pub(crate) prices: HashMap<SecurityId, Vec<(NaiveDate, f64)>>,
    #[serde(deserialize_with = "pair_map::deserialize")]
    pub(crate) rates: HashMap<(CurrencyId, CurrencyId), (NaiveDate, f64)>,
    /// At least this; raised past every transaction id in use.
    #[serde(default)]
    pub(crate) next_txn_id: TxnId,
    #[serde(skip)]
    pub(crate) skipped: usize,
}

/// Serialises a map with tuple keys as a list (JSON keys must be strings).
mod pair_map {
    use std::collections::HashMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    type Key = (i32, i32);
    type Rate = (chrono::NaiveDate, f64);
    type Map = HashMap<Key, Rate>;

    pub fn serialize<S: Serializer>(m: &Map, s: S) -> Result<S::Ok, S::Error> {
        let mut v: Vec<(&Key, &Rate)> = m.iter().collect();
        v.sort_by_key(|(k, _)| **k);
        v.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Map, D::Error> {
        let v: Vec<(Key, Rate)> = Vec::deserialize(d)?;
        Ok(v.into_iter().collect())
    }
}

impl Book {
    /// Builds a Book from its parts: sorts the transactions (by date, then
    /// id) and builds the indexes.
    pub(crate) fn from_parts(p: Parts) -> Book {
        let Parts {
            info,
            accounts,
            categories,
            payees,
            currencies,
            transactions,
            scheduled,
            budgets,
            securities,
            prices,
            rates,
            next_txn_id,
            skipped,
        } = p;
        let mut book = Book {
            info,
            accounts,
            categories,
            payees,
            currencies,
            transactions,
            scheduled,
            budgets,
            securities,
            prices,
            rates,
            next_txn_id,
            skipped,
            ..Book::default()
        };
        book.reindex();
        book
    }

    /// The parts of this Book, to change and build another from.
    pub(crate) fn into_parts(self) -> Parts {
        let Book {
            info,
            accounts,
            categories,
            payees,
            currencies,
            transactions,
            scheduled,
            budgets,
            securities,
            prices,
            rates,
            next_txn_id,
            skipped,
            ..
        } = self;
        Parts { info, accounts, categories, payees, currencies, transactions, scheduled, budgets, securities, prices, rates, next_txn_id, skipped }
    }

    /// Re-sorts transactions and rebuilds lookup indexes; called by
    /// [`Book::from_parts`] and after every edit.
    pub(crate) fn reindex(&mut self) {
        self.transactions.sort_by_key(|t| (t.date, t.id));
        self.acct_idx = self.accounts.iter().enumerate().map(|(i, a)| (a.id, i)).collect();
        self.cat_idx = self.categories.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        self.payee_idx = self.payees.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        self.crnc_idx = self.currencies.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        self.txn_idx = self.transactions.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let max = self
            .transactions
            .iter()
            .flat_map(|t| std::iter::once(t.id).chain(t.splits.iter().map(|s| s.id)))
            .chain(self.scheduled.iter().flat_map(|s| std::iter::once(s.template.id).chain(s.template.splits.iter().map(|x| x.id))))
            .max()
            .unwrap_or(0);
        self.next_txn_id = self.next_txn_id.max(max + 1);
    }

    /// File-level settings: default currency, language, active budget.
    pub fn info(&self) -> &FileInfo {
        &self.info
    }
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }
    pub fn categories(&self) -> &[Category] {
        &self.categories
    }
    pub fn payees(&self) -> &[Payee] {
        &self.payees
    }
    pub fn currencies(&self) -> &[Currency] {
        &self.currencies
    }
    /// Posted, top-level transactions sorted by (date, id).
    pub fn transactions(&self) -> &[Transaction] {
        &self.transactions
    }
    /// The **Scheduled transactions**.
    pub fn scheduled(&self) -> &[Scheduled] {
        &self.scheduled
    }
    pub fn budgets(&self) -> &[Budget] {
        &self.budgets
    }
    pub fn securities(&self) -> &[Security] {
        &self.securities
    }
    /// Price history per security, each sorted by date.
    pub fn prices(&self) -> &HashMap<SecurityId, Vec<(NaiveDate, f64)>> {
        &self.prices
    }
    /// Exchange rates: (from, to) -> (date, rate) meaning 1 `from` = rate `to`.
    pub fn rates(&self) -> &HashMap<(CurrencyId, CurrencyId), (NaiveDate, f64)> {
        &self.rates
    }
    /// Lines skipped while loading (orphans, unknown accounts).
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn txn(&self, id: TxnId) -> Option<&Transaction> {
        self.txn_idx.get(&id).map(|&i| &self.transactions[i])
    }

    pub(crate) fn txn_mut(&mut self, id: TxnId) -> Option<&mut Transaction> {
        let i = *self.txn_idx.get(&id)?;
        self.transactions.get_mut(i)
    }

    pub fn account(&self, id: AccountId) -> Option<&Account> {
        self.acct_idx.get(&id).map(|&i| &self.accounts[i])
    }
    pub fn category(&self, id: CategoryId) -> Option<&Category> {
        self.cat_idx.get(&id).map(|&i| &self.categories[i])
    }
    pub fn payee(&self, id: PayeeId) -> Option<&Payee> {
        self.payee_idx.get(&id).map(|&i| &self.payees[i])
    }
    pub fn currency(&self, id: CurrencyId) -> Option<&Currency> {
        self.crnc_idx.get(&id).map(|&i| &self.currencies[i])
    }

    pub fn account_currency(&self, id: AccountId) -> Option<&Currency> {
        self.account(id).and_then(|a| a.currency).or(self.info.default_currency).and_then(|c| self.currency(c))
    }

    pub fn payee_name(&self, id: Option<PayeeId>) -> &str {
        id.and_then(|i| self.payee(i)).map_or("", |p| p.name.as_str())
    }

    /// Text shown in a register's category column.
    pub fn category_label(&self, t: &Transaction) -> String {
        if t.is_split() {
            return "(split)".into();
        }
        if let Some(acct) = t.transfer {
            let name = self.account(acct).map_or("?", |a| a.name.as_str());
            let dir = if t.amount.is_negative() { "to" } else { "from" };
            return format!("Transfer {dir} {name}");
        }
        t.category.map(|c| self.category_path(c)).unwrap_or_default()
    }

    pub fn transactions_for(&self, acct: AccountId) -> impl Iterator<Item = &Transaction> {
        self.transactions.iter().filter(move |t| t.account == acct)
    }

    /// Current balance (all posted transactions, any date).
    pub fn balance(&self, acct: AccountId) -> Amount {
        let open = self.account(acct).map_or(Amount::ZERO, |a| a.opening_balance);
        open + self.transactions_for(acct).map(|t| t.amount).sum::<Amount>()
    }

    /// Balance as of the end of `date`.
    pub fn balance_on(&self, acct: AccountId, date: NaiveDate) -> Amount {
        let open = self.account(acct).map_or(Amount::ZERO, |a| a.opening_balance);
        open + self.transactions_for(acct).filter(|t| t.date <= date).map(|t| t.amount).sum::<Amount>()
    }

    /// Register lines in (date, id) order: each transaction's id with the
    /// running balance after it. Ids stay valid when edits reorder the book.
    pub fn register(&self, acct: AccountId) -> Vec<(TxnId, Amount)> {
        let mut bal = self.account(acct).map_or(Amount::ZERO, |a| a.opening_balance);
        self.transactions_for(acct)
            .map(|t| {
                bal += t.amount;
                (t.id, bal)
            })
            .collect()
    }

    pub fn security(&self, id: SecurityId) -> Option<&Security> {
        self.securities.iter().find(|s| s.id == id)
    }

    /// The **Scheduled transaction** with this id.
    pub fn scheduled_by_id(&self, id: i32) -> Option<&Scheduled> {
        self.scheduled.iter().find(|s| s.id == id)
    }

    /// The budget with this id.
    pub fn budget_by_id(&self, id: i32) -> Option<&Budget> {
        self.budgets.iter().find(|b| b.id == id)
    }

    /// Price history of a security, sorted by date; empty when it has none.
    pub fn prices_of(&self, sec: SecurityId) -> &[(NaiveDate, f64)] {
        self.prices.get(&sec).map_or(&[], Vec::as_slice)
    }

    /// Converts using the most recent stored rate (direct or inverse).
    pub fn convert(&self, amount: Amount, from: CurrencyId, to: CurrencyId) -> Option<Amount> {
        if from == to {
            return Some(amount);
        }
        let factor = if let Some((_, r)) = self.rates.get(&(from, to)) {
            *r
        } else if let Some((_, r)) = self.rates.get(&(to, from)) {
            if *r == 0.0 {
                return None;
            }
            1.0 / *r
        } else {
            return None;
        };
        Some(Amount((amount.0 as f64 * factor).round() as i64))
    }

    pub fn latest_price(&self, sec: SecurityId) -> Option<(NaiveDate, f64)> {
        self.prices.get(&sec).and_then(|v| v.last().copied())
    }

    /// Most recent price on or before `date`.
    pub fn price_on(&self, sec: SecurityId, date: NaiveDate) -> Option<f64> {
        let v = self.prices.get(&sec)?;
        let i = v.partition_point(|(d, _)| *d <= date);
        (i > 0).then(|| v[i - 1].1)
    }

    /// Cash account belonging to an investment account (Money's
    /// "Account (Liquidités)"), linked both ways through `hacctRel`.
    pub fn investment_cash(&self, inv: AccountId) -> Option<AccountId> {
        let a = self.account(inv)?;
        if a.kind != AccountKind::Investment {
            return None;
        }
        let c = self.account(a.related?)?;
        (c.kind != AccountKind::Investment && c.related == Some(inv)).then_some(c.id)
    }

    /// For a cash account that is part of an investment account, that account.
    pub fn cash_owner(&self, acct: AccountId) -> Option<AccountId> {
        let a = self.account(acct)?;
        let owner = a.related?;
        (self.investment_cash(owner) == Some(acct)).then_some(owner)
    }

    /// Value of an investment account's securities on `day`: the sum of its
    /// open **Positions**' values (at **Cost** when a price is missing).
    pub fn securities_value(&self, acct: AccountId, day: NaiveDate) -> Amount {
        performance::open_positions(self, acct, day).iter().map(performance::Position::value).sum()
    }

    /// Value of an account at the end of `day`, in its own currency, as Money
    /// shows it: an investment account is its securities plus its cash
    /// account's balance on that day; a watch list is worth nothing; any
    /// other account is its balance on that day.
    pub fn account_value(&self, acct: AccountId, day: NaiveDate) -> Amount {
        match self.account(acct) {
            Some(a) if a.is_watch_list() => Amount::ZERO,
            Some(a) if a.kind == AccountKind::Investment => {
                self.securities_value(acct, day) + self.investment_cash(acct).map_or(Amount::ZERO, |c| self.balance_on(c, day))
            }
            _ => self.balance_on(acct, day),
        }
    }

    /// Accounts as Money lists them: cash components are folded into their
    /// investment account.
    pub fn top_level_accounts(&self) -> Vec<&Account> {
        self.accounts_sorted().into_iter().filter(|a| self.cash_owner(a.id).is_none()).collect()
    }

    /// Accounts in display order.
    pub fn accounts_sorted(&self) -> Vec<&Account> {
        let mut v: Vec<&Account> = self.accounts.iter().collect();
        v.sort_by_key(|a| (a.closed, a.kind.group(), a.name.to_lowercase()));
        v
    }

    /// The [`Period`](report::Period) from the first posted transaction to the
    /// last one; `None` on a Book without transactions.
    pub fn posted_period(&self) -> Option<report::Period> {
        Some(report::Period { start: self.transactions.first()?.date, end: self.transactions.last()?.date })
    }
}
