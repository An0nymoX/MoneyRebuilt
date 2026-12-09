//! Writing a [`Book`] back into a Money (`.mny`) file.
//!
//! The book is applied on top of the Money file it came from (or a later
//! version of it): every row of an entity MoneyRebuilt models is rebuilt from
//! the original row — columns MoneyRebuilt does not know are kept — and new
//! entities start from a row typical of their table (each column's most
//! common value among similar rows). Rows MoneyRebuilt does not model (loan
//! patterns, Money's own bookkeeping tables) are left as they are, and only
//! tables whose rows change are rewritten, with all their indexes rebuilt by
//! `mny_jet`.
//!
//! Money hands out ids from counters stored in `DHD.rgbNhdata`; entities
//! created in MoneyRebuilt get fresh ids past those counters (so a handle
//! Money once used is never reused), and the counters are advanced.
//!
//! The result is read back and compared with the book before it is
//! accepted: what Money will read is what was saved.

use std::collections::{HashMap, HashSet};

use chrono::{Local, NaiveDate, Timelike};
use mny_jet::{Database, Table, Value};

use crate::load::{check_number, date, id, int, money, text};
use crate::*;

#[derive(Debug, thiserror::Error)]
pub enum MnySaveError {
    #[error(transparent)]
    Jet(#[from] mny_jet::Error),
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error("{0}")]
    Invalid(String),
    #[error("the saved file does not read back as expected: {0}")]
    Mismatch(String),
}

fn invalid<T>(msg: impl Into<String>) -> Result<T, MnySaveError> {
    Err(MnySaveError::Invalid(msg.into()))
}

// ---- value conversions ---------------------------------------------------------

fn ole(d: NaiveDate) -> f64 {
    (d - NaiveDate::from_ymd_opt(1899, 12, 30).expect("epoch")).num_days() as f64
}

fn now_ole() -> f64 {
    let now = Local::now().naive_local();
    ole(now.date()) + now.time().num_seconds_from_midnight() as f64 / 86_400.0
}

/// Money's "no end" date.
fn never() -> NaiveDate {
    NaiveDate::from_ymd_opt(2200, 12, 31).expect("date")
}

fn new_guid() -> [u8; 16] {
    let mut g = [0u8; 16];
    aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut aes_gcm::aead::OsRng, &mut g);
    g[7] = (g[7] & 0x0F) | 0x40; // version 4
    g[8] = (g[8] & 0x3F) | 0x80; // variant
    g
}

fn kind_code(k: AccountKind) -> i32 {
    match k {
        AccountKind::Bank => 0,
        AccountKind::CreditCard => 1,
        AccountKind::Cash => 2,
        AccountKind::Asset => 3,
        AccountKind::Liability => 4,
        AccountKind::Investment => 5,
        AccountKind::Loan => 6,
        AccountKind::Other(n) => n,
    }
}

fn action_code(a: InvestAction) -> i32 {
    match a {
        InvestAction::Buy => 1,
        InvestAction::Sell => 2,
        InvestAction::Dividend => 3,
        InvestAction::Interest => 4,
        InvestAction::ReturnOfCapital => 5,
        InvestAction::ReinvestDividend => 6,
        InvestAction::ReinvestInterest => 7,
        InvestAction::RemoveShares => 8,
        InvestAction::AddShares => 9,
        InvestAction::Other(n) => n,
    }
}

fn status_code(s: Status) -> i32 {
    match s {
        Status::Uncleared => 0,
        Status::Cleared => 1,
        Status::Reconciled => 2,
    }
}

/// `szId`: a kind character and the number right-aligned on 12 characters.
fn check_number_raw(n: &str) -> String {
    format!("0{:>12}", n.trim())
}

// ---- one table being rebuilt ----------------------------------------------------

struct Rows {
    table: Table,
    cols: HashMap<String, usize>,
    original: Vec<Vec<Value>>,
    rows: Vec<Vec<Value>>,
}

impl Rows {
    fn load(db: &Database, name: &str) -> Result<Option<Rows>, MnySaveError> {
        if !db.has_table(name) {
            return Ok(None);
        }
        let table = db.table(name)?;
        let original: Vec<Vec<Value>> = table.rows(db)?.iter().map(|r| r.values().to_vec()).collect();
        let cols = table.columns().iter().enumerate().map(|(i, c)| (c.name.to_lowercase(), i)).collect();
        Ok(Some(Rows { table, cols, original, rows: Vec::new() }))
    }

    fn col(&self, name: &str) -> Option<usize> {
        self.cols.get(&name.to_lowercase()).copied()
    }

    fn get<'a>(&self, row: &'a [Value], name: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        self.col(name).map_or(&NULL, |i| &row[i])
    }

    /// A row typical of the original rows matching `filter` (each column's
    /// most common value), or of all rows when none match.
    fn template(&self, filter: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        // The most recent rows show how the user's Money version writes them.
        const RECENT: usize = 300;
        let picked: Vec<&Vec<Value>> = self.original.iter().rev().filter(|r| filter(r)).take(RECENT).collect();
        let source: Vec<&Vec<Value>> = if picked.is_empty() { self.original.iter().rev().take(RECENT).collect() } else { picked };
        let n = self.table.columns().len();
        (0..n)
            .map(|i| {
                let mut counts: HashMap<String, (usize, &Value)> = HashMap::new();
                for r in &source {
                    let e = counts.entry(format!("{:?}", r[i])).or_insert((0, &r[i]));
                    e.0 += 1;
                }
                counts.into_values().max_by_key(|(n, v)| (*n, format!("{v:?}"))).map_or(Value::Null, |(_, v)| v.clone())
            })
            .collect()
    }

    fn changed(&self) -> bool {
        self.rows != self.original
    }
}

/// Sets a column, if the table has it.
fn put(t: &Rows, row: &mut [Value], name: &str, v: Value) {
    if let Some(i) = t.col(name) {
        row[i] = v;
    }
}

/// Setters that leave a value alone when it already means the same thing
/// (so untouched entities keep their exact bytes).
fn put_id(t: &Rows, row: &mut [Value], name: &str, v: Option<i32>) {
    if let Some(i) = t.col(name)
        && id(&row[i]) != v
    {
        row[i] = Value::Long(v.unwrap_or(-1));
    }
}

fn put_text(t: &Rows, row: &mut [Value], name: &str, v: &str) {
    if let Some(i) = t.col(name)
        && text(&row[i]) != v.trim()
    {
        row[i] = if v.trim().is_empty() { Value::Null } else { Value::Text(v.trim().to_string()) };
    }
}

fn put_money(t: &Rows, row: &mut [Value], name: &str, v: Amount) {
    if let Some(i) = t.col(name)
        && money(&row[i]) != v
    {
        row[i] = Value::Money(v.0);
    }
}

fn put_date(t: &Rows, row: &mut [Value], name: &str, v: Option<NaiveDate>) {
    if let Some(i) = t.col(name)
        && date(&row[i]) != v
    {
        row[i] = v.map_or(Value::Null, |d| Value::DateTime(ole(d)));
    }
}

fn put_bool(t: &Rows, row: &mut [Value], name: &str, v: bool) {
    if let Some(i) = t.col(name)
        && row[i].as_bool() != v
    {
        row[i] = Value::Bool(v);
    }
}

fn put_int(t: &Rows, row: &mut [Value], name: &str, v: i32) {
    if let Some(i) = t.col(name)
        && row[i].as_i32() != Some(v)
    {
        row[i] = Value::Long(v);
    }
}

fn put_f64(t: &Rows, row: &mut [Value], name: &str, v: f64) {
    if let Some(i) = t.col(name)
        && row[i].as_f64() != Some(v)
    {
        row[i] = Value::Double(v);
    }
}

/// Fresh identity columns of a new row.
fn stamp_new(t: &Rows, row: &mut [Value]) {
    put(t, row, "sguid", Value::Guid(new_guid()));
    put(t, row, "dtSerial", Value::DateTime(now_ole()));
}

/// Marks a changed row as modified (Money's own convention).
fn touch(t: &Rows, before: &[Value], row: &mut [Value]) {
    if before != row {
        put(t, row, "dtSerial", Value::DateTime(now_ole()));
    }
}

// ---- id allocation --------------------------------------------------------------

/// Object types of Money's handle counters (`DHD.rgbNhdata`).
mod objt {
    pub const ACCT: i32 = -4000;
    pub const CAT: i32 = -4005;
    pub const PAY: i32 = -4021;
    pub const SEC: i32 = -4028;
    pub const SP: i32 = -4031;
    pub const TRN: i32 = -4036;
    pub const BGT: i32 = -4044;
    pub const BGT_ITM: i32 = -4045;
    pub const BILL: i32 = -4067;
}

struct Counters {
    pairs: Vec<(i32, i32)>,
    /// Bytes after the last whole pair, kept as they are.
    tail: Vec<u8>,
}

impl Counters {
    fn read(dhd: &Rows) -> Counters {
        let blob = dhd.original.first().and_then(|r| dhd.get(r, "rgbNhdata").as_bytes().map(<[u8]>::to_vec)).unwrap_or_default();
        let whole = blob.len() / 8 * 8;
        let ints: Vec<i32> = blob[..whole].chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        Counters { pairs: ints.chunks_exact(2).map(|p| (p[0], p[1])).collect(), tail: blob[whole..].to_vec() }
    }

    fn next(&self, objt: i32) -> i32 {
        self.pairs.iter().find(|(k, _)| *k == objt).map_or(1, |(_, v)| *v)
    }

    fn raise(&mut self, objt: i32, next: i32) {
        match self.pairs.iter_mut().find(|(k, _)| *k == objt) {
            Some(p) => p.1 = p.1.max(next),
            None => {
                // Keep a trailing (0, 0) terminator if there is one.
                let at = self.pairs.iter().position(|p| *p == (0, 0)).unwrap_or(self.pairs.len());
                self.pairs.insert(at, (objt, next));
            }
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.pairs.iter().flat_map(|(k, v)| k.to_le_bytes().into_iter().chain(v.to_le_bytes())).collect();
        out.extend_from_slice(&self.tail);
        out
    }
}

/// Assigns fresh ids (from `start`) to the ids of `ids` that Money does not
/// know (`known`).
fn fresh(ids: impl IntoIterator<Item = i32>, known: &HashSet<i32>, start: i32) -> HashMap<i32, i32> {
    let mut new: Vec<i32> = ids.into_iter().filter(|i| !known.contains(i)).collect::<HashSet<_>>().into_iter().collect();
    new.sort();
    new.into_iter().zip(start..).collect()
}

fn remap(map: &HashMap<i32, i32>, v: &mut i32) {
    if let Some(n) = map.get(v) {
        *v = *n;
    }
}

fn remap_opt(map: &HashMap<i32, i32>, v: &mut Option<i32>) {
    if let Some(x) = v {
        remap(map, x);
    }
}

fn max_id(t: &Rows, col: &str) -> i32 {
    t.original.iter().filter_map(|r| id(t.get(r, col))).max().unwrap_or(0)
}

fn known(t: &Rows, col: &str) -> HashSet<i32> {
    t.original.iter().filter_map(|r| id(t.get(r, col))).collect()
}

// ---- the save ------------------------------------------------------------------

/// The tables involved.
struct Tables {
    acct: Rows,
    xacct: Option<Rows>,
    pay: Rows,
    xpay: Option<Rows>,
    cat: Rows,
    trn: Rows,
    split: Option<Rows>,
    xfer: Option<Rows>,
    inv: Option<Rows>,
    bill: Option<Rows>,
    sec: Option<Rows>,
    sp: Option<Rows>,
    bgt: Option<Rows>,
    bgt_itm: Option<Rows>,
    dhd: Rows,
}

fn required(db: &Database, name: &str) -> Result<Rows, MnySaveError> {
    Rows::load(db, name)?.ok_or_else(|| MnySaveError::Invalid(format!("table {name} is missing")))
}

/// Writes `book` into a copy of `db` (same encryption and password) and
/// returns the new file, opened: its bytes are [`Database::bytes`].
pub fn save_to_money(db: &Database, book: &Book) -> Result<Database, MnySaveError> {
    let mut t = Tables {
        acct: required(db, "ACCT")?,
        xacct: Rows::load(db, "XACCT")?,
        pay: required(db, "PAY")?,
        xpay: Rows::load(db, "XPAY")?,
        cat: required(db, "CAT")?,
        trn: required(db, "TRN")?,
        split: Rows::load(db, "TRN_SPLIT")?,
        xfer: Rows::load(db, "TRN_XFER")?,
        inv: Rows::load(db, "TRN_INV")?,
        bill: Rows::load(db, "BILL")?,
        sec: Rows::load(db, "SEC")?,
        sp: Rows::load(db, "SP")?,
        bgt: Rows::load(db, "BGT")?,
        bgt_itm: Rows::load(db, "BGT_ITM")?,
        dhd: required(db, "DHD")?,
    };
    let clock = std::time::Instant::now();
    let lap = |what: &str| {
        if std::env::var_os("MNY_TIMING").is_some() {
            eprintln!("{what}: {:?}", clock.elapsed());
        }
    };
    let base = Book::from_database(db)?;
    lap("tables loaded");
    // Only into the Money file the data came from: anything else would
    // replace that file's contents.
    match (&book.info.money_file, &base.info.money_file) {
        (Some(a), Some(b)) if a == b => {}
        _ => return invalid("these accounts do not come from this Money file; choose the file they were converted from"),
    }
    let mut counters = Counters::read(&t.dhd);
    let book = assign_ids(book, &t, &counters);

    write_accounts(&mut t, &base, &book);
    write_payees(&mut t, &book);
    write_categories(&mut t, &book)?;
    write_securities(&mut t, &book);
    write_transactions(&mut t, &base, &book)?;
    write_bills(&mut t, &book);
    write_budgets(&mut t, &book);
    lap("rows built");

    // Advance Money's id counters past every id now in use.
    let raise = |c: &mut Counters, objt: i32, r: Option<&Rows>, col: &str| {
        if let Some(r) = r {
            let max = r.rows.iter().filter_map(|row| id(r.get(row, col))).max().unwrap_or(0);
            if max > 0 {
                c.raise(objt, max + 1);
            }
        }
    };
    raise(&mut counters, objt::ACCT, Some(&t.acct), "hacct");
    raise(&mut counters, objt::PAY, Some(&t.pay), "hpay");
    raise(&mut counters, objt::CAT, Some(&t.cat), "hcat");
    raise(&mut counters, objt::TRN, Some(&t.trn), "htrn");
    raise(&mut counters, objt::SEC, t.sec.as_ref(), "hsec");
    raise(&mut counters, objt::SP, t.sp.as_ref(), "hsp");
    raise(&mut counters, objt::BILL, t.bill.as_ref(), "hbill");
    raise(&mut counters, objt::BGT, t.bgt.as_ref(), "hbgt");
    raise(&mut counters, objt::BGT_ITM, t.bgt_itm.as_ref(), "hbgtitm");
    t.dhd.rows = t.dhd.original.clone();
    let nh_col = t.dhd.col("rgbNhdata");
    if let (Some(row), Some(i)) = (t.dhd.rows.first_mut(), nh_col) {
        let bytes = counters.bytes();
        if row[i].as_bytes() != Some(bytes.as_slice()) {
            row[i] = Value::Binary(bytes);
        }
    }

    // Rewrite what changed.
    let mut builder = db.builder()?;
    let all: Vec<&Rows> = [Some(&t.acct), t.xacct.as_ref(), Some(&t.pay), t.xpay.as_ref(), Some(&t.cat), Some(&t.trn)]
        .into_iter()
        .chain([
            t.split.as_ref(),
            t.xfer.as_ref(),
            t.inv.as_ref(),
            t.bill.as_ref(),
            t.sec.as_ref(),
            t.sp.as_ref(),
            t.bgt.as_ref(),
            t.bgt_itm.as_ref(),
            Some(&t.dhd),
        ])
        .flatten()
        .collect();
    let mut rewritten: Vec<String> = Vec::new();
    for r in all {
        if r.changed() {
            builder.rewrite_table(&r.table, &r.rows)?;
            rewritten.push(r.table.name().to_string());
        }
    }
    // Read it back: the structure must be sound (indexes recomputed for the
    // rewritten tables, page ownership everywhere) and the data what was saved.
    lap("tables rewritten");
    let back = builder.reopen()?;
    lap("reopened");
    let names: Vec<&str> = rewritten.iter().map(String::as_str).collect();
    let problems = back.verify_tables(Some(&names))?;
    if let Some(p) = problems.first() {
        return Err(MnySaveError::Mismatch(format!("{} structural problems, first: {p}", problems.len())));
    }
    lap("verified");
    let reread = Book::from_database(&back)?;
    compare(&book, &reread).map_err(MnySaveError::Mismatch)?;
    // Money's cached account balances must agree with the transactions.
    if let Some(p) = balance_cache_mismatches(&back, &reread)?.first() {
        return Err(MnySaveError::Mismatch(format!("cached balance: {p}")));
    }
    lap("compared");
    Ok(back)
}

/// A copy of the book where entities unknown to the Money file get fresh
/// Money ids.
fn assign_ids(book: &Book, t: &Tables, c: &Counters) -> Book {
    let start = |objt: i32, rows: Option<&Rows>, col: &str| -> i32 { c.next(objt).max(rows.map_or(0, |r| max_id(r, col)) + 1) };
    let accts = fresh(book.accounts.iter().map(|a| a.id), &known(&t.acct, "hacct"), start(objt::ACCT, Some(&t.acct), "hacct"));
    let pays = fresh(book.payees.iter().map(|p| p.id), &known(&t.pay, "hpay"), start(objt::PAY, Some(&t.pay), "hpay"));
    let cats = fresh(book.categories.iter().map(|c| c.id), &known(&t.cat, "hcat"), start(objt::CAT, Some(&t.cat), "hcat"));
    let secs = fresh(
        book.securities.iter().map(|s| s.id),
        &t.sec.as_ref().map(|r| known(r, "hsec")).unwrap_or_default(),
        start(objt::SEC, t.sec.as_ref(), "hsec"),
    );
    let bills = fresh(
        book.scheduled.iter().map(|s| s.id),
        &t.bill.as_ref().map(|r| known(r, "hbill")).unwrap_or_default(),
        start(objt::BILL, t.bill.as_ref(), "hbill"),
    );
    let bgts = fresh(
        book.budgets.iter().map(|b| b.id),
        &t.bgt.as_ref().map(|r| known(r, "hbgt")).unwrap_or_default(),
        start(objt::BGT, t.bgt.as_ref(), "hbgt"),
    );
    let txn_ids = book
        .transactions
        .iter()
        .chain(book.scheduled.iter().map(|s| &s.template))
        .flat_map(|x| std::iter::once(x.id).chain(x.splits.iter().map(|s| s.id)));
    let txns = fresh(txn_ids, &known(&t.trn, "htrn"), start(objt::TRN, Some(&t.trn), "htrn"));

    let mut b = book.clone();
    for a in &mut b.accounts {
        remap(&accts, &mut a.id);
        remap_opt(&accts, &mut a.related);
    }
    for p in &mut b.payees {
        remap(&pays, &mut p.id);
    }
    for c in &mut b.categories {
        remap(&cats, &mut c.id);
        remap_opt(&cats, &mut c.parent);
    }
    for s in &mut b.securities {
        remap(&secs, &mut s.id);
    }
    b.prices = b
        .prices
        .drain()
        .map(|(mut k, v)| {
            (
                secs.get(&k).copied().map_or(k, |n| {
                    k = n;
                    k
                }),
                v,
            )
        })
        .collect();
    let fix_txn = |x: &mut Transaction| {
        remap(&txns, &mut x.id);
        remap_opt(&txns, &mut x.peer);
        remap(&accts, &mut x.account);
        remap_opt(&accts, &mut x.transfer);
        remap_opt(&pays, &mut x.payee);
        remap_opt(&cats, &mut x.category);
        remap_opt(&secs, &mut x.security);
        for s in &mut x.splits {
            remap(&txns, &mut s.id);
            remap_opt(&txns, &mut s.peer);
            remap_opt(&cats, &mut s.category);
            remap_opt(&accts, &mut s.transfer);
        }
    };
    b.transactions.iter_mut().for_each(fix_txn);
    for s in &mut b.scheduled {
        remap(&bills, &mut s.id);
        fix_txn(&mut s.template);
    }
    for bg in &mut b.budgets {
        remap(&bgts, &mut bg.id);
        for i in &mut bg.items {
            remap_opt(&cats, &mut i.category);
        }
    }
    remap_opt(&bgts, &mut b.info.active_budget);
    b.reindex();
    b
}

fn write_accounts(t: &mut Tables, base: &Book, book: &Book) {
    let ta = &t.acct;
    let by_id: HashMap<i32, &Vec<Value>> = ta.original.iter().filter_map(|r| Some((id(ta.get(r, "hacct"))?, r))).collect();
    let mut rows = Vec::new();
    for a in &book.accounts {
        let original = by_id.get(&a.id).map(|r| (*r).clone());
        let mut row = original.clone().unwrap_or_else(|| {
            let code = kind_code(a.kind);
            ta.template(|r| ta.get(r, "at").as_i32() == Some(code))
        });
        if original.is_none() {
            put(ta, &mut row, "hacct", Value::Long(a.id));
            stamp_new(ta, &mut row);
        }
        put_text(ta, &mut row, "szFull", &a.name);
        put_int(ta, &mut row, "at", kind_code(a.kind));
        put_money(ta, &mut row, "amtOpen", a.opening_balance);
        put_date(ta, &mut row, "dtOpen", a.opened);
        put_id(ta, &mut row, "hcrnc", a.currency.or(book.info.default_currency));
        put_bool(ta, &mut row, "fClosed", a.closed);
        put_bool(ta, &mut row, "fFavorite", a.favorite);
        put_id(ta, &mut row, "hacctRel", a.related);
        put_money(ta, &mut row, "amtLimit", a.credit_limit.unwrap_or_default());
        put_text(ta, &mut row, "mNum", &a.number);
        put_text(ta, &mut row, "mComment", &a.comment);
        put_int(ta, &mut row, "grfFlags", a.flags as i32);
        write_loan_terms(ta, &mut row, a.loan.as_ref(), original.is_none());
        if let Some(o) = &original {
            touch(ta, o, &mut row);
        }
        rows.push(row);
    }
    // Rows MoneyRebuilt does not model (none expected) are kept.
    let modelled: HashSet<i32> = base.accounts.iter().map(|a| a.id).chain(book.accounts.iter().map(|a| a.id)).collect();
    rows.extend(ta.original.iter().filter(|r| id(ta.get(r, "hacct")).is_none_or(|h| !modelled.contains(&h))).cloned());
    keep_order(ta, &mut rows, "hacct");
    t.acct.rows = rows;
    let ids: HashSet<i32> = book.accounts.iter().map(|a| a.id).collect();
    mirror(&mut t.xacct, "hacct", &ids, &base.accounts.iter().map(|a| a.id).collect());
    if let Some(x) = &mut t.xacct {
        update_balance_caches(x, base, book);
    }
}

/// Loan terms (`ACCT` columns of Money's loan wizard), written only when
/// they differ from what the row holds. A new account that is not a loan
/// gets none (its template row may come from another loan).
fn write_loan_terms(ta: &Rows, row: &mut [Value], terms: Option<&crate::loan::LoanTerms>, new: bool) {
    let current = crate::load::loan_terms(|c| ta.get(row, c));
    let Some(l) = terms else {
        if new && current.is_some() {
            put_int(ta, row, "frq", -1);
            put_int(ta, row, "frqCpd", -1);
            put_int(ta, row, "iPmtMax", -1);
        }
        return;
    };
    if current.as_ref() == Some(l) {
        return;
    }
    // Stored negative for a loan owed.
    let signed = |a: Amount| if l.lent { a } else { -a };
    put_f64(ta, row, "rateUser", l.rate);
    put_f64(ta, row, "rateCalc", l.rate);
    put_int(ta, row, "frq", l.frequency.code);
    put_f64(ta, row, "cFrqInst", l.frequency.count);
    put_int(ta, row, "frqCpd", l.compounding.code);
    put_f64(ta, row, "cFrqInstCpd", l.compounding.count);
    put_int(ta, row, "iPmtMax", l.payments);
    put_money(ta, row, "amtPI", signed(l.payment));
    put_money(ta, row, "amtPayment", signed(l.total_payment));
    put_money(ta, row, "amtBalloon", signed(l.balloon));
    put_id(ta, row, "hcatInterest", l.interest_category);
    put_bool(ta, row, "fLent", l.lent);
}

/// Mirror tables (XACCT, XPAY): one row per entity, cached figures that
/// Money recomputes; new entities get a typical row, deleted ones lose theirs.
fn mirror(t: &mut Option<Rows>, col: &str, ids: &HashSet<i32>, before: &HashSet<i32>) {
    let Some(x) = t else { return };
    let mut rows: Vec<Vec<Value>> =
        x.original.iter().filter(|r| id(x.get(r, col)).is_none_or(|h| ids.contains(&h) || !before.contains(&h))).cloned().collect();
    let have: HashSet<i32> = rows.iter().filter_map(|r| id(x.get(r, col))).collect();
    let mut new: Vec<i32> = ids.iter().copied().filter(|i| !have.contains(i)).collect();
    new.sort();
    for i in new {
        let mut row = x.template(|_| true);
        put(x, &mut row, col, Value::Long(i));
        rows.push(row);
    }
    keep_order(x, &mut rows, col);
    x.rows = rows;
}

/// The mask of the sample file's cached balances (used when a file has no
/// cache to learn its own from).
const BALANCE_MASK: u64 = 0x95E3_0457_7941_C31A;

/// Total of an account's transactions, opening balance excluded: what
/// `XACCT.amtBalance` caches for Money's account list.
fn transaction_total(book: &Book, acct: AccountId) -> Amount {
    book.transactions_for(acct).map(|t| t.amount).sum()
}

/// Updates Money's cached account balances (`XACCT.amtBalance`). Money
/// stores each one XORed with a mask; the mask is learnt from the file
/// itself (each cache, decoded with it, must equal the account's total
/// before the edits) — the most common candidate wins.
fn update_balance_caches(x: &mut Rows, base: &Book, book: &Book) {
    let Some(col) = x.col("amtBalance") else { return };
    let Some(hacct) = x.col("hacct") else { return };
    let mut votes: HashMap<u64, usize> = HashMap::new();
    for r in &x.original {
        let (Some(id), Some(raw)) = (id(&r[hacct]), r[col].as_money()) else { continue };
        if base.account(id).is_some_and(|a| a.kind != AccountKind::Investment) {
            *votes.entry(raw as u64 ^ transaction_total(base, id).0 as u64).or_default() += 1;
        }
    }
    let mask = votes.into_iter().max_by_key(|(m, n)| (*n, *m == BALANCE_MASK)).map_or(BALANCE_MASK, |(m, _)| m);
    for r in &mut x.rows {
        let Some(id) = id(&r[hacct]) else { continue };
        let Some(a) = book.account(id) else { continue };
        if a.kind == AccountKind::Investment {
            continue; // Money keeps no cache for them.
        }
        let want = Value::Money((transaction_total(book, id).0 as u64 ^ mask) as i64);
        if r[col] != want {
            r[col] = want;
        }
    }
}

/// Accounts whose cached balance (`XACCT.amtBalance`) disagrees with their
/// transactions — what makes Money warn that the account list shows a wrong
/// balance. The mask is learnt from the file (most common candidate).
pub fn balance_cache_mismatches(db: &Database, book: &Book) -> Result<Vec<String>, MnySaveError> {
    let Some(x) = Rows::load(db, "XACCT")? else { return Ok(Vec::new()) };
    let (Some(col), Some(hacct)) = (x.col("amtBalance"), x.col("hacct")) else { return Ok(Vec::new()) };
    let cached: Vec<(i32, u64)> = x
        .original
        .iter()
        .filter_map(|r| Some((id(&r[hacct])?, r[col].as_money()? as u64)))
        .filter(|(i, _)| book.account(*i).is_some_and(|a| a.kind != AccountKind::Investment))
        .collect();
    let mut votes: HashMap<u64, usize> = HashMap::new();
    for (i, raw) in &cached {
        *votes.entry(raw ^ transaction_total(book, *i).0 as u64).or_default() += 1;
    }
    let Some(mask) = votes.into_iter().max_by_key(|(m, n)| (*n, *m == BALANCE_MASK)).map(|(m, _)| m) else { return Ok(Vec::new()) };
    Ok(cached
        .iter()
        .filter(|(i, raw)| (raw ^ mask) as i64 != transaction_total(book, *i).0)
        .map(|(i, raw)| {
            let name = book.account(*i).map_or("?", |a| a.name.as_str());
            format!("{name}: cached {}, transactions {}", Amount((raw ^ mask) as i64), transaction_total(book, *i))
        })
        .collect())
}

/// Keeps rows in their original order, new rows (by `col`) at the end.
fn keep_order(t: &Rows, rows: &mut [Vec<Value>], col: &str) {
    let pos: HashMap<i32, usize> = t.original.iter().enumerate().filter_map(|(i, r)| Some((id(t.get(r, col))?, i))).collect();
    rows.sort_by_key(|r| id(t.get(r, col)).map_or((0, 0), |h| pos.get(&h).map_or((1, h as usize), |p| (0, *p))));
}

fn write_payees(t: &mut Tables, book: &Book) {
    let tp = &t.pay;
    let by_id: HashMap<i32, &Vec<Value>> = tp.original.iter().filter_map(|r| Some((id(tp.get(r, "hpay"))?, r))).collect();
    let before: HashSet<i32> = by_id.keys().copied().collect();
    let mut rows = Vec::new();
    for p in &book.payees {
        let original = by_id.get(&p.id).map(|r| (*r).clone());
        let mut row = original.clone().unwrap_or_else(|| tp.template(|_| true));
        if original.is_none() {
            put(tp, &mut row, "hpay", Value::Long(p.id));
            stamp_new(tp, &mut row);
        }
        put_text(tp, &mut row, "szFull", &p.name);
        put_bool(tp, &mut row, "fHidden", p.hidden);
        if let Some(o) = &original {
            touch(tp, o, &mut row);
        }
        rows.push(row);
    }
    keep_order(tp, &mut rows, "hpay");
    t.pay.rows = rows;
    let ids: HashSet<i32> = book.payees.iter().map(|p| p.id).collect();
    mirror(&mut t.xpay, "hpay", &ids, &before);
}

fn write_categories(t: &mut Tables, book: &Book) -> Result<(), MnySaveError> {
    let tc = &t.cat;
    let by_id: HashMap<i32, &Vec<Value>> = tc.original.iter().filter_map(|r| Some((id(tc.get(r, "hcat"))?, r))).collect();
    let mut rows = Vec::new();
    for c in &book.categories {
        let original = by_id.get(&c.id).map(|r| (*r).clone());
        if original.is_none() && c.level == 0 {
            return invalid("new top-level income/expense roots cannot be saved to Money");
        }
        let mut row = original.clone().unwrap_or_else(|| tc.template(|r| tc.get(r, "nLevel").as_i32() == Some(c.level)));
        if original.is_none() {
            put(tc, &mut row, "hcat", Value::Long(c.id));
            put(tc, &mut row, "szAls", Value::Null);
            stamp_new(tc, &mut row);
        }
        put_text(tc, &mut row, "szFull", &c.name);
        put_id(tc, &mut row, "hcatParent", c.parent);
        put_int(tc, &mut row, "nLevel", c.level);
        put_bool(tc, &mut row, "fHidden", c.hidden);
        put_bool(tc, &mut row, "fTax", c.tax_related);
        if let Some(o) = &original {
            touch(tc, o, &mut row);
        }
        rows.push(row);
    }
    keep_order(tc, &mut rows, "hcat");
    t.cat.rows = rows;
    Ok(())
}

fn write_securities(t: &mut Tables, book: &Book) {
    if let Some(ts) = &mut t.sec {
        let by_id: HashMap<i32, Vec<Value>> = ts.original.iter().filter_map(|r| Some((id(ts.get(r, "hsec"))?, r.clone()))).collect();
        let mut rows = Vec::new();
        for s in &book.securities {
            let original = by_id.get(&s.id).cloned();
            let mut row = original.clone().unwrap_or_else(|| ts.template(|_| true));
            if original.is_none() {
                put(ts, &mut row, "hsec", Value::Long(s.id));
                stamp_new(ts, &mut row);
            }
            put_text(ts, &mut row, "szFull", &s.name);
            put_text(ts, &mut row, "szSymbol", &s.symbol);
            if let Some(o) = &original {
                touch(ts, o, &mut row);
            }
            rows.push(row);
        }
        keep_order(ts, &mut rows, "hsec");
        ts.rows = rows;
    }
    if let Some(tp) = &mut t.sp {
        // Prices are matched by (security, date).
        let mut by_key: HashMap<(i32, NaiveDate), Vec<Value>> = HashMap::new();
        let mut others = Vec::new();
        for r in &tp.original {
            match (id(tp.get(r, "hsec")), date(tp.get(r, "dt"))) {
                (Some(s), Some(d)) => {
                    by_key.entry((s, d)).or_insert_with(|| r.clone());
                }
                _ => others.push(r.clone()),
            }
        }
        let mut next = tp.original.iter().filter_map(|r| id(tp.get(r, "hsp"))).max().unwrap_or(0) + 1;
        let mut rows = others;
        let mut keys: Vec<(&i32, &Vec<(NaiveDate, f64)>)> = book.prices.iter().collect();
        keys.sort_by_key(|(k, _)| **k);
        for (sec, list) in keys {
            for (d, px) in list {
                let original = by_key.get(&(*sec, *d)).cloned();
                let mut row = original.clone().unwrap_or_else(|| tp.template(|_| true));
                if original.is_none() {
                    put(tp, &mut row, "hsp", Value::Long(next));
                    next += 1;
                    put(tp, &mut row, "hsec", Value::Long(*sec));
                    put(tp, &mut row, "dt", Value::DateTime(ole(*d)));
                    stamp_new(tp, &mut row);
                }
                put_f64(tp, &mut row, "dPrice", *px);
                rows.push(row);
            }
        }
        keep_order(tp, &mut rows, "hsp");
        tp.rows = rows;
    }
}

/// `grftt` bits MoneyRebuilt manages; the others are kept from the row.
const MANAGED_FLAGS: u32 = grftt::TRANSFER | grftt::TRANSFER_TO | grftt::INVESTMENT | grftt::SPLIT_PARENT | grftt::SPLIT_CHILD | grftt::SCHEDULED;

fn write_transactions(t: &mut Tables, base: &Book, book: &Book) -> Result<(), MnySaveError> {
    // Rows of the original file MoneyRebuilt models (posted transactions,
    // their split lines, bill templates); everything else is kept.
    let mut modelled: HashSet<i32> = HashSet::new();
    for x in base.transactions.iter().chain(base.scheduled.iter().map(|s| &s.template)) {
        modelled.insert(x.id);
        modelled.extend(x.splits.iter().map(|s| s.id));
    }
    let tt = &t.trn;
    let by_id: HashMap<i32, Vec<Value>> = tt.original.iter().filter_map(|r| Some((id(tt.get(r, "htrn"))?, r.clone()))).collect();
    let kind_of = |r: &[Value]| -> u32 { int(tt.get(r, "grftt"), 0) as u32 };
    // Typical rows per kind, computed once.
    let templates: std::cell::RefCell<HashMap<u32, Vec<Value>>> = Default::default();
    let template_for = |flags: u32| -> Vec<Value> {
        let want = flags & MANAGED_FLAGS;
        if let Some(t) = templates.borrow().get(&want) {
            return t.clone();
        }
        let scheduled = want & grftt::SCHEDULED != 0;
        let t = tt.template(|r| {
            let f = kind_of(r);
            let is_sched = int(tt.get(r, "frq"), -1) != -1 || f & grftt::SCHEDULED != 0;
            f & MANAGED_FLAGS & !grftt::SCHEDULED == want & !grftt::SCHEDULED && is_sched == scheduled && f & grftt::LOAN_PATTERN == 0
        });
        templates.borrow_mut().insert(want, t.clone());
        t
    };
    let mut rows: Vec<Vec<Value>> = tt.original.iter().filter(|r| id(tt.get(r, "htrn")).is_none_or(|h| !modelled.contains(&h))).cloned().collect();
    let mut split_rows: Vec<(i32, i32, i32)> = Vec::new(); // (child, parent, order)
    let mut inv_rows: Vec<(i32, Trade)> = Vec::new();

    let mut emit = |x: &Transaction, scheduled: Option<&Scheduled>| -> Result<(), MnySaveError> {
        let original = by_id.get(&x.id).cloned();
        let mut flags = x.flags;
        if scheduled.is_some() {
            flags |= grftt::SCHEDULED;
        }
        if !x.splits.is_empty() {
            flags |= grftt::SPLIT_PARENT;
        }
        let mut row = original.clone().unwrap_or_else(|| template_for(flags));
        if original.is_none() {
            put(tt, &mut row, "htrn", Value::Long(x.id));
            stamp_new(tt, &mut row);
        }
        let old_flags = int(tt.get(&row, "grftt"), 0) as u32;
        put_int(tt, &mut row, "grftt", ((old_flags & !MANAGED_FLAGS) | (flags & MANAGED_FLAGS)) as i32);
        put_id(tt, &mut row, "hacct", Some(x.account));
        put_date(tt, &mut row, "dt", Some(x.date));
        let amount_changed = money(tt.get(&row, "amt")) != x.amount;
        put_money(tt, &mut row, "amt", x.amount);
        if amount_changed {
            put_money(tt, &mut row, "amtUser", x.amount);
        }
        put_id(tt, &mut row, "lHpay", x.payee);
        put_id(tt, &mut row, "hcat", x.category);
        put_id(tt, &mut row, "hacctLink", x.transfer);
        put_text(tt, &mut row, "mMemo", &x.memo);
        if check_number(tt.get(&row, "szId").as_str().unwrap_or("")) != x.number.trim() {
            put(tt, &mut row, "szId", if x.number.trim().is_empty() { Value::Null } else { Value::Text(check_number_raw(&x.number)) });
        }
        put_int(tt, &mut row, "cs", status_code(x.status));
        put_id(tt, &mut row, "hsec", x.security);
        put_int(tt, &mut row, "act", x.trade.map_or(-1, |tr| action_code(tr.action)));
        if let Some(s) = scheduled {
            put_int(tt, &mut row, "frq", s.frequency.code);
            put_f64(tt, &mut row, "cFrqInst", s.frequency.count);
        } else {
            put_int(tt, &mut row, "frq", -1);
        }
        if let Some(o) = &original {
            touch(tt, o, &mut row);
        }
        rows.push(row);
        if let Some(tr) = x.trade {
            inv_rows.push((x.id, tr));
        }
        // Split lines: rows of their own, sharing the parent's account,
        // date, status, number and payee.
        for (k, s) in x.splits.iter().enumerate() {
            let original = by_id.get(&s.id).cloned();
            let mut cflags = grftt::SPLIT_CHILD | if s.transfer.is_some() { grftt::TRANSFER } else { 0 };
            if scheduled.is_some() {
                cflags |= grftt::SCHEDULED;
            }
            let mut row = original.clone().unwrap_or_else(|| template_for(cflags));
            if original.is_none() {
                put(tt, &mut row, "htrn", Value::Long(s.id));
                stamp_new(tt, &mut row);
            }
            let old = int(tt.get(&row, "grftt"), 0) as u32;
            put_int(tt, &mut row, "grftt", ((old & !MANAGED_FLAGS) | (cflags & MANAGED_FLAGS)) as i32);
            put_id(tt, &mut row, "hacct", Some(x.account));
            put_date(tt, &mut row, "dt", Some(x.date));
            let amount_changed = money(tt.get(&row, "amt")) != s.amount;
            put_money(tt, &mut row, "amt", s.amount);
            if amount_changed {
                put_money(tt, &mut row, "amtUser", s.amount);
            }
            put_id(tt, &mut row, "lHpay", x.payee);
            put_id(tt, &mut row, "hcat", s.category);
            put_id(tt, &mut row, "hacctLink", s.transfer);
            put_text(tt, &mut row, "mMemo", &s.memo);
            put_int(tt, &mut row, "cs", status_code(x.status));
            if let Some(o) = &original {
                touch(tt, o, &mut row);
            }
            rows.push(row);
            split_rows.push((s.id, x.id, k as i32));
        }
        Ok(())
    };
    for x in &book.transactions {
        emit(x, None)?;
    }
    for s in &book.scheduled {
        emit(&s.template, Some(s))?;
    }
    keep_order(tt, &mut rows, "htrn");
    t.trn.rows = rows;

    // TRN_SPLIT: lines of modelled parents are rebuilt, others kept.
    if let Some(ts) = &mut t.split {
        let mut rows: Vec<Vec<Value>> =
            ts.original.iter().filter(|r| id(ts.get(r, "htrnParent")).is_none_or(|p| !modelled.contains(&p))).cloned().collect();
        let originals: HashMap<i32, Vec<Value>> = ts.original.iter().filter_map(|r| Some((id(ts.get(r, "htrn"))?, r.clone()))).collect();
        for (child, parent, order) in &split_rows {
            let mut row = originals.get(child).cloned().unwrap_or_else(|| ts.template(|_| true));
            put_id(ts, &mut row, "htrn", Some(*child));
            put_id(ts, &mut row, "htrnParent", Some(*parent));
            put_int(ts, &mut row, "iSplit", *order);
            rows.push(row);
        }
        keep_order(ts, &mut rows, "htrn");
        ts.rows = rows;
    }

    // TRN_XFER: (htrnFrom = the leg created for the transfer, flagged
    // TRANSFER_TO; htrnLink = the entered side, or the split line).
    if let Some(tx) = &mut t.xfer {
        // Pairs MoneyRebuilt does not fully model (e.g. a loan payment line
        // and the loan wizard's pattern row) are kept while both rows exist.
        let existing: HashSet<i32> = t.trn.rows.iter().filter_map(|r| id(t.trn.get(r, "htrn"))).collect();
        let mut rows: Vec<Vec<Value>> = tx
            .original
            .iter()
            .filter(|r| {
                let (a, b) = (id(tx.get(r, "htrnFrom")), id(tx.get(r, "htrnLink")));
                let both_modelled = a.is_some_and(|a| modelled.contains(&a)) && b.is_some_and(|b| modelled.contains(&b));
                !both_modelled && a.is_none_or(|a| existing.contains(&a)) && b.is_none_or(|b| existing.contains(&b))
            })
            .cloned()
            .collect();
        let originals: HashMap<(i32, i32), Vec<Value>> =
            tx.original.iter().filter_map(|r| Some(((id(tx.get(r, "htrnFrom"))?, id(tx.get(r, "htrnLink"))?), r.clone()))).collect();
        let top: HashMap<i32, &Transaction> = book.transactions.iter().map(|x| (x.id, x)).collect();
        let mut pairs: Vec<(i32, i32)> = Vec::new();
        for x in &book.transactions {
            let Some(peer) = x.peer else { continue };
            if x.transfer.is_none() {
                continue;
            }
            let link = match top.get(&peer) {
                Some(p) if !p.splits.is_empty() => match p.splits.iter().find(|s| s.peer == Some(x.id)) {
                    Some(line) => line.id,
                    None => continue,
                },
                Some(p) => {
                    // Plain transfer: emit once, from the created leg.
                    let x_to = x.flags & grftt::TRANSFER_TO != 0;
                    let p_to = p.flags & grftt::TRANSFER_TO != 0;
                    if !(x_to && !p_to || x_to == p_to && x.id > p.id) {
                        continue;
                    }
                    p.id
                }
                None => continue,
            };
            pairs.push((x.id, link));
        }
        for (from, link) in pairs {
            let mut row = originals.get(&(from, link)).cloned().unwrap_or_else(|| tx.template(|_| true));
            put_id(tx, &mut row, "htrnFrom", Some(from));
            put_id(tx, &mut row, "htrnLink", Some(link));
            rows.push(row);
        }
        keep_order(tx, &mut rows, "htrnFrom");
        tx.rows = rows;
    }

    // TRN_INV: trade details.
    if let Some(ti) = &mut t.inv {
        let mut rows: Vec<Vec<Value>> =
            ti.original.iter().filter(|r| id(ti.get(r, "htrn")).is_none_or(|h| !modelled.contains(&h))).cloned().collect();
        let originals: HashMap<i32, Vec<Value>> = ti.original.iter().filter_map(|r| Some((id(ti.get(r, "htrn"))?, r.clone()))).collect();
        // Trades Money stored without details stay so while unchanged.
        let base_trades: HashMap<i32, Trade> = base.transactions.iter().filter_map(|x| Some((x.id, x.trade?))).collect();
        let same = |a: &Trade, b: &Trade| a.action == b.action && a.quantity == b.quantity && a.price == b.price && a.commission == b.commission;
        for (htrn, tr) in inv_rows {
            let original = originals.get(&htrn).cloned();
            if original.is_none() && base_trades.get(&htrn).is_some_and(|b| same(b, &tr)) {
                continue;
            }
            let mut row = original.clone().unwrap_or_else(|| ti.template(|_| true));
            put_id(ti, &mut row, "htrn", Some(htrn));
            put_f64(ti, &mut row, "qty", tr.quantity);
            put_f64(ti, &mut row, "dPrice", tr.price);
            if money(ti.get(&row, "amtCmn")) != tr.commission {
                put_money(ti, &mut row, "amtCmn", tr.commission);
                put_money(ti, &mut row, "amtCmnUser", tr.commission);
            }
            rows.push(row);
        }
        keep_order(ti, &mut rows, "htrn");
        ti.rows = rows;
    }
    Ok(())
}

fn write_bills(t: &mut Tables, book: &Book) {
    let Some(tb) = &mut t.bill else { return };
    let by_id: HashMap<i32, Vec<Value>> = tb.original.iter().filter_map(|r| Some((id(tb.get(r, "hbill"))?, r.clone()))).collect();
    let mut rows = Vec::new();
    for s in &book.scheduled {
        let original = by_id.get(&s.id).cloned();
        let mut row = original.clone().unwrap_or_else(|| tb.template(|_| true));
        if original.is_none() {
            put(tb, &mut row, "hbill", Value::Long(s.id));
            put(tb, &mut row, "hbillHead", Value::Long(s.id));
            put(tb, &mut row, "iinst", Value::Long(0));
            stamp_new(tb, &mut row);
        }
        put_id(tb, &mut row, "lHtrn", Some(s.template.id));
        put_int(tb, &mut row, "frq", s.frequency.code);
        put_f64(tb, &mut row, "cFrqInst", s.frequency.count);
        put_date(tb, &mut row, "dt", s.start);
        put_int(tb, &mut row, "iinstNextUnpaid", s.next_index);
        put_int(tb, &mut row, "cInstMax", s.max_count.unwrap_or(-1));
        // Money writes 2200-12-31 or 9999-12-31 for "no end": keep the row's marker.
        let no_end_already = date(tb.get(&row, "dtMax")).is_none_or(|d| d >= never());
        if s.end_date.is_some() || !no_end_already {
            put_date(tb, &mut row, "dtMax", Some(s.end_date.unwrap_or_else(never)));
        }
        put_int(tb, &mut row, "st", s.status);
        // -1 (or anything negative): recorded by hand.
        if tb.get(&row, "cDaysAutoEnter").as_i32().and_then(|n| u32::try_from(n).ok()) != s.auto_enter {
            put_int(tb, &mut row, "cDaysAutoEnter", s.auto_enter.map_or(-1, |n| n as i32));
        }
        if let Some(o) = &original {
            touch(tb, o, &mut row);
        }
        rows.push(row);
    }
    keep_order(tb, &mut rows, "hbill");
    tb.rows = rows;
}

fn write_budgets(t: &mut Tables, book: &Book) {
    if let Some(tb) = &mut t.bgt {
        let by_id: HashMap<i32, Vec<Value>> = tb.original.iter().filter_map(|r| Some((id(tb.get(r, "hbgt"))?, r.clone()))).collect();
        let mut rows = Vec::new();
        for b in &book.budgets {
            let original = by_id.get(&b.id).cloned();
            let mut row = original.clone().unwrap_or_else(|| tb.template(|r| !tb.get(r, "fSimple").as_bool()));
            if original.is_none() {
                put(tb, &mut row, "hbgt", Value::Long(b.id));
                stamp_new(tb, &mut row);
            }
            // A control-character name loads as empty: keep it.
            if !(b.name.is_empty() && text(tb.get(&row, "szFull")).chars().any(|c| c.is_control())) {
                put_text(tb, &mut row, "szFull", &b.name);
            }
            put_date(tb, &mut row, "dtStart", b.start);
            put_date(tb, &mut row, "dtEnd", b.end);
            put_bool(tb, &mut row, "fSimple", b.simple);
            if let Some(o) = &original {
                touch(tb, o, &mut row);
            }
            // Changing an item dates the budget too.
            put_date(tb, &mut row, "dtSerial", b.modified);
            rows.push(row);
        }
        keep_order(tb, &mut rows, "hbgt");
        tb.rows = rows;
    }
    if let Some(ti) = &mut t.bgt_itm {
        // Items have no id in the model: matched by (budget, category) or
        // (budget, label).
        let key = |ti: &Rows, r: &[Value]| -> (Option<i32>, Option<i32>, String) {
            (id(ti.get(r, "hbgt")), id(ti.get(r, "hcat")), if id(ti.get(r, "hcat")).is_some() { String::new() } else { text(ti.get(r, "szFull")) })
        };
        let mut originals: HashMap<(Option<i32>, Option<i32>, String), Vec<Value>> = HashMap::new();
        for r in &ti.original {
            originals.entry(key(ti, r)).or_insert_with(|| r.clone());
        }
        let budgets: HashSet<i32> = book.budgets.iter().map(|b| b.id).collect();
        // Items of budgets that no longer exist go with them; items of
        // unknown budgets are kept.
        let known_before: HashSet<i32> = t.bgt.as_ref().map(|b| known(b, "hbgt")).unwrap_or_default();
        let mut rows: Vec<Vec<Value>> = ti
            .original
            .iter()
            .filter(|r| id(ti.get(r, "hbgt")).is_none_or(|b| !budgets.contains(&b) && !known_before.contains(&b)))
            .cloned()
            .collect();
        let mut next = ti.original.iter().filter_map(|r| id(ti.get(r, "hbgtitm"))).max().unwrap_or(0) + 1;
        for b in &book.budgets {
            for item in &b.items {
                let k = (Some(b.id), item.category, if item.category.is_some() { String::new() } else { item.name.trim().to_string() });
                let original = originals.get(&k).cloned();
                let mut row = original.clone().unwrap_or_else(|| ti.template(|_| true));
                if original.is_none() {
                    put(ti, &mut row, "hbgtitm", Value::Long(next));
                    next += 1;
                    put(ti, &mut row, "hbgt", Value::Long(b.id));
                    stamp_new(ti, &mut row);
                }
                put_id(ti, &mut row, "hcat", item.category);
                if item.category.is_none() {
                    put_text(ti, &mut row, "szFull", &item.name);
                }
                put_int(ti, &mut row, "frq", item.frequency.code);
                put_f64(ti, &mut row, "cFrqInst", item.frequency.count);
                put_money(ti, &mut row, "amtPerFrq", item.amount_per_period);
                for (m, v) in item.monthly.iter().enumerate() {
                    let name = format!("amt{}", m + 1);
                    if let Some(i) = ti.col(&name) {
                        let now = (!row[i].is_null()).then(|| money(&row[i]));
                        if now != *v {
                            row[i] = v.map_or(Value::Null, |a| Value::Money(a.0));
                        }
                    }
                }
                if let Some(o) = &original {
                    touch(ti, o, &mut row);
                }
                rows.push(row);
            }
        }
        keep_order(ti, &mut rows, "hbgtitm");
        ti.rows = rows;
    }
}

// ---- checking -------------------------------------------------------------------

/// A value the read-back check leaves out, and why. `field` and `reason`
/// are there for the reader of [`NOT_COMPARED`].
#[allow(dead_code)]
struct NotCompared {
    /// Entity and field, as named in a mismatch message.
    field: &'static str,
    /// Why it legitimately differs after a round trip.
    reason: &'static str,
    /// Resets it on both sides before comparing.
    clear: fn(&mut Book),
}

/// Everything the read-back check does not compare. Any other field of the
/// book, including one added later, is compared.
const NOT_COMPARED: &[NotCompared] =
    &[NotCompared { field: "skipped", reason: "only kept in memory: the count of lines skipped while loading", clear: |b| b.skipped = 0 }];

/// Compares what was meant to be saved with what was read back: the whole
/// book, entity by entity, after trimming text (the saver trims it) and
/// leaving out [`NOT_COMPARED`]. The error names the first difference.
fn compare(want: &Book, got: &Book) -> Result<(), String> {
    match first_difference("", &snapshot(want)?, &snapshot(got)?) {
        Some(diff) => Err(diff),
        None => Ok(()),
    }
}

/// The book as compared: exclusions cleared, the saver's own normalizations
/// applied, lists without ids in a stable order, text trimmed.
fn snapshot(book: &Book) -> Result<serde_json::Value, String> {
    let mut b = book.clone();
    for x in NOT_COMPARED {
        (x.clear)(&mut b);
    }
    // The saver writes the file's default currency for an account without one.
    for a in &mut b.accounts {
        a.currency = a.currency.or(b.info.default_currency);
    }
    for prices in b.prices.values_mut() {
        prices.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
        prices.dedup_by_key(|p| p.0);
    }
    b.prices.retain(|_, p| !p.is_empty());
    for budget in &mut b.budgets {
        // Items have no id: Money keeps them by (category, name).
        budget.items.sort_by(|x, y| (x.category, x.name.trim()).cmp(&(y.category, y.name.trim())));
    }
    let mut v = serde_json::to_value(&b).map_err(|e| format!("cannot compare: {e}"))?;
    trim_text(&mut v);
    Ok(v)
}

fn trim_text(v: &mut serde_json::Value) {
    use serde_json::Value as J;
    match v {
        J::String(s) => *s = s.trim().to_string(),
        J::Array(items) => items.iter_mut().for_each(trim_text),
        J::Object(fields) => fields.values_mut().for_each(trim_text),
        _ => {}
    }
}

/// The first difference between two snapshots, as `path: expected …, read …`.
/// Entities (objects with an `id`) are matched by id, so the path names the
/// entity: `accounts[id 5].credit_limit`.
fn first_difference(path: &str, want: &serde_json::Value, got: &serde_json::Value) -> Option<String> {
    use serde_json::Value as J;
    let at = |key: &str| if path.is_empty() { key.to_string() } else { format!("{path}.{key}") };
    match (want, got) {
        (J::Object(w), J::Object(g)) => {
            let null = J::Null;
            let mut keys: Vec<&String> = w.keys().chain(g.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|k| first_difference(&at(k), w.get(k).unwrap_or(&null), g.get(k).unwrap_or(&null)))
        }
        (J::Array(w), J::Array(g)) if is_entity_list(w) && is_entity_list(g) => {
            let id = |e: &J| e.get("id").cloned().unwrap_or_default();
            for e in w {
                match g.iter().find(|x| id(x) == id(e)) {
                    Some(x) => {
                        if let Some(d) = first_difference(&format!("{path}[id {}]", id(e)), e, x) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}[id {}]: expected {e}, not read back", id(e))),
                }
            }
            g.iter().find(|x| !w.iter().any(|e| id(e) == id(x))).map(|x| format!("{path}[id {}]: not expected, read {x}", id(x)))
        }
        (J::Array(w), J::Array(g)) if w.len() == g.len() => {
            w.iter().zip(g).enumerate().find_map(|(i, (a, b))| first_difference(&format!("{path}[{i}]"), a, b))
        }
        (J::Array(w), J::Array(g)) => Some(format!("{path}: expected {} items, read {}: expected {want}, read {got}", w.len(), g.len())),
        _ if want == got => None,
        _ => Some(format!("{path}: expected {want}, read {got}")),
    }
}

fn is_entity_list(items: &[serde_json::Value]) -> bool {
    !items.is_empty() && items.iter().all(|e| e.get("id").is_some())
}
