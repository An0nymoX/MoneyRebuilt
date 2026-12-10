//! Accounts: the `ACCT` table (with the loan wizard's terms) and its mirror
//! `XACCT`, which caches each account's balance for Money's account list.

use std::collections::{HashMap, HashSet};

use mny_jet::{Database, Value};

use super::codes;
use super::rows::{
    Rows, date, id, int, keep_order, mirror, money, put, put_bool, put_date, put_f64, put_id, put_int, put_money, put_text, read_table, stamp_new,
    text, touch,
};
use super::{LoadError, MnySaveError};
use crate::{Account, AccountId, AccountKind, Amount, Book, Frequency, loan};

/// `ACCT.grfFlags` bit of Money's "securities to watch" list. The other bits
/// are not modelled and are kept from the row.
const WATCH_LIST: i32 = 0x200;

// ---- reading ------------------------------------------------------------------

/// The accounts of the file, in table order.
pub(super) fn read(db: &Database) -> Result<Vec<Account>, LoadError> {
    Ok(read_table(db, "ACCT")?
        .iter()
        .filter_map(|r| {
            let limit = money(r.get("amtLimit"));
            let kind = codes::account_kind::decode(int(r.get("at"), 0));
            Some(Account {
                id: id(r.get("hacct"))?,
                name: text(r.get("szFull")),
                kind,
                opening_balance: money(r.get("amtOpen")),
                opened: date(r.get("dtOpen")),
                currency: id(r.get("hcrnc")),
                closed: r.get("fClosed").as_bool(),
                favorite: r.get("fFavorite").as_bool(),
                related: id(r.get("hacctRel")),
                credit_limit: (!limit.is_zero()).then_some(limit),
                number: text(r.get("mNum")),
                comment: text(r.get("mComment")),
                watch_list: kind == AccountKind::Investment && int(r.get("grfFlags"), 0) & WATCH_LIST != 0,
                loan: loan_terms(|c| r.get(c)),
            })
        })
        .collect())
}

/// Loan terms of an `ACCT` row (`frq` and `iPmtMax` set by the loan wizard).
fn loan_terms<'a>(get: impl Fn(&str) -> &'a Value) -> Option<loan::LoanTerms> {
    let frq = get("frq").as_i32()?;
    let payments = get("iPmtMax").as_i32()?;
    if frq < 0 || payments <= 0 {
        return None;
    }
    let count = |col: &str| get(col).as_f64().filter(|c| *c > 0.0).unwrap_or(1.0);
    let frequency = Frequency { code: frq, count: count("cFrqInst") };
    let compounding = match get("frqCpd").as_i32() {
        Some(c) if c >= 0 => Frequency { code: c, count: count("cFrqInstCpd") },
        _ => frequency,
    };
    Some(loan::LoanTerms {
        rate: get("rateUser").as_f64().unwrap_or(0.0),
        frequency,
        compounding,
        payments,
        payment: money(get("amtPI")).abs(),
        total_payment: money(get("amtPayment")).abs(),
        balloon: money(get("amtBalloon")).abs(),
        interest_category: id(get("hcatInterest")),
        lent: get("fLent").as_bool(),
    })
}

// ---- saving -------------------------------------------------------------------

/// Merges the book's accounts into `ACCT` (and `XACCT`): an account's row
/// starts from its original row, a new account's from a typical row of its
/// kind. `base` is the book the file holds before the save.
pub(super) fn write(acct: &mut Rows, xacct: &mut Option<Rows>, base: &Book, book: &Book) {
    let ta = &*acct;
    let by_id: HashMap<i32, &Vec<Value>> = ta.original.iter().filter_map(|r| Some((id(ta.get(r, "hacct"))?, r))).collect();
    let mut rows = Vec::new();
    for a in &book.accounts {
        let original = by_id.get(&a.id).map(|r| (*r).clone());
        let mut row = original.clone().unwrap_or_else(|| {
            let code = codes::account_kind::encode(a.kind);
            ta.template(|r| ta.get(r, "at").as_i32() == Some(code))
        });
        if original.is_none() {
            put(ta, &mut row, "hacct", Value::Long(a.id));
            stamp_new(ta, &mut row);
        }
        put_text(ta, &mut row, "szFull", &a.name);
        put_int(ta, &mut row, "at", codes::account_kind::encode(a.kind));
        put_money(ta, &mut row, "amtOpen", a.opening_balance);
        put_date(ta, &mut row, "dtOpen", a.opened);
        put_id(ta, &mut row, "hcrnc", a.currency.or(book.info.default_currency));
        put_bool(ta, &mut row, "fClosed", a.closed);
        put_bool(ta, &mut row, "fFavorite", a.favorite);
        put_id(ta, &mut row, "hacctRel", a.related);
        put_money(ta, &mut row, "amtLimit", a.credit_limit.unwrap_or_default());
        put_text(ta, &mut row, "mNum", &a.number);
        put_text(ta, &mut row, "mComment", &a.comment);
        let flags = int(ta.get(&row, "grfFlags"), 0);
        put_int(ta, &mut row, "grfFlags", if a.is_watch_list() { flags | WATCH_LIST } else { flags & !WATCH_LIST });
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
    acct.rows = rows;
    let ids: HashSet<i32> = book.accounts.iter().map(|a| a.id).collect();
    mirror(xacct, "hacct", &ids, &base.accounts.iter().map(|a| a.id).collect());
    if let Some(x) = xacct {
        update_balance_caches(x, base, book);
    }
}

/// Loan terms (`ACCT` columns of Money's loan wizard), written only when
/// they differ from what the row holds. A new account that is not a loan
/// gets none (its template row may come from another loan).
fn write_loan_terms(ta: &Rows, row: &mut [Value], terms: Option<&loan::LoanTerms>, new: bool) {
    let current = loan_terms(|c| ta.get(row, c));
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

// ---- cached balances (XACCT) ----------------------------------------------------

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
