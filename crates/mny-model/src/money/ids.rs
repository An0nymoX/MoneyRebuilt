//! Money's handles. Money hands out ids from counters stored in
//! `DHD.rgbNhdata`; entities created in MoneyRebuilt get fresh ids past those
//! counters (so a handle Money once used is never reused), and the counters
//! are advanced past every id in use after the save.

use std::collections::{HashMap, HashSet};

use mny_jet::Value;

use super::Tables;
use super::rows::{Rows, id};
use crate::{Book, Transaction};

/// A Money table that takes its ids from a handle counter: the counter's
/// object type in `DHD.rgbNhdata`, the table's rows and its id column.
struct Handle {
    objt: i32,
    rows: fn(&Tables) -> Option<&Rows>,
    col: &'static str,
}

const ACCT: Handle = Handle { objt: -4000, rows: |t| Some(&t.acct), col: "hacct" };
const CAT: Handle = Handle { objt: -4005, rows: |t| Some(&t.cat), col: "hcat" };
const PAY: Handle = Handle { objt: -4021, rows: |t| Some(&t.pay), col: "hpay" };
const SEC: Handle = Handle { objt: -4028, rows: |t| t.sec.as_ref(), col: "hsec" };
const SP: Handle = Handle { objt: -4031, rows: |t| t.sp.as_ref(), col: "hsp" };
const TRN: Handle = Handle { objt: -4036, rows: |t| Some(&t.trn), col: "htrn" };
const BGT: Handle = Handle { objt: -4044, rows: |t| t.bgt.as_ref(), col: "hbgt" };
const BGT_ITM: Handle = Handle { objt: -4045, rows: |t| t.bgt_itm.as_ref(), col: "hbgtitm" };
const BILL: Handle = Handle { objt: -4067, rows: |t| t.bill.as_ref(), col: "hbill" };

/// Every table with a handle counter.
const HANDLES: [Handle; 9] = [ACCT, CAT, PAY, SEC, SP, TRN, BGT, BGT_ITM, BILL];

impl Handle {
    /// Fresh ids, past the counter and every id the file holds, for the ids
    /// of `ids` that the file does not know.
    fn fresh(&self, ids: impl IntoIterator<Item = i32>, t: &Tables, c: &Counters) -> HashMap<i32, i32> {
        let rows = (self.rows)(t);
        let start = c.next(self.objt).max(rows.map_or(0, |r| max_id(r, self.col)) + 1);
        fresh(ids, &rows.map(|r| known(r, self.col)).unwrap_or_default(), start)
    }
}

pub(super) struct Counters {
    pairs: Vec<(i32, i32)>,
    /// Bytes after the last whole pair, kept as they are.
    tail: Vec<u8>,
}

impl Counters {
    pub(super) fn read(dhd: &Rows) -> Counters {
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

    /// Advances the counters past every id now in the rebuilt tables, and
    /// writes them into the `DHD` row.
    pub(super) fn advance(mut self, t: &mut Tables) {
        for h in &HANDLES {
            if let Some(r) = (h.rows)(t) {
                let max = r.rows.iter().filter_map(|row| id(r.get(row, h.col))).max().unwrap_or(0);
                if max > 0 {
                    self.raise(h.objt, max + 1);
                }
            }
        }
        t.dhd.rows = t.dhd.original.clone();
        let nh_col = t.dhd.col("rgbNhdata");
        if let (Some(row), Some(i)) = (t.dhd.rows.first_mut(), nh_col) {
            let bytes = self.bytes();
            if row[i].as_bytes() != Some(bytes.as_slice()) {
                row[i] = Value::Binary(bytes);
            }
        }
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

pub(crate) fn known(t: &Rows, col: &str) -> HashSet<i32> {
    t.original.iter().filter_map(|r| id(t.get(r, col))).collect()
}

/// A copy of the book where entities unknown to the Money file get fresh
/// Money ids.
pub(super) fn assign_ids(book: &Book, t: &Tables, c: &Counters) -> Book {
    let accts = ACCT.fresh(book.accounts.iter().map(|a| a.id), t, c);
    let pays = PAY.fresh(book.payees.iter().map(|p| p.id), t, c);
    let cats = CAT.fresh(book.categories.iter().map(|c| c.id), t, c);
    let secs = SEC.fresh(book.securities.iter().map(|s| s.id), t, c);
    let bills = BILL.fresh(book.scheduled.iter().map(|s| s.id), t, c);
    let bgts = BGT.fresh(book.budgets.iter().map(|b| b.id), t, c);
    let txn_ids = book
        .transactions
        .iter()
        .chain(book.scheduled.iter().map(|s| &s.template))
        .flat_map(|x| std::iter::once(x.id).chain(x.splits.iter().map(|s| s.id)));
    let txns = TRN.fresh(txn_ids, t, c);

    let mut b = book.clone().into_parts();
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
        remap_opt(&txns, &mut x.other_leg);
        remap_opt(&txns, &mut x.split_parent);
        remap(&accts, &mut x.account);
        remap_opt(&accts, &mut x.transfer);
        remap_opt(&pays, &mut x.payee);
        remap_opt(&cats, &mut x.category);
        remap_opt(&secs, &mut x.security);
        for s in &mut x.splits {
            remap(&txns, &mut s.id);
            remap_opt(&txns, &mut s.other_leg);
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
    Book::from_parts(b)
}
