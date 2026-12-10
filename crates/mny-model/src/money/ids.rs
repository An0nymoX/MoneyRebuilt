//! Money's handles. Money hands out ids from counters stored in
//! `DHD.rgbNhdata`; entities created in MoneyRebuilt get fresh ids past those
//! counters (so a handle Money once used is never reused), and the counters
//! are advanced past every id in use after the save.

use std::collections::{HashMap, HashSet};

use mny_jet::Value;

use super::Tables;
use super::rows::{Rows, id};
use crate::{Book, Transaction};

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
        let raise = |c: &mut Counters, objt: i32, r: Option<&Rows>, col: &str| {
            if let Some(r) = r {
                let max = r.rows.iter().filter_map(|row| id(r.get(row, col))).max().unwrap_or(0);
                if max > 0 {
                    c.raise(objt, max + 1);
                }
            }
        };
        raise(&mut self, objt::ACCT, Some(&t.acct), "hacct");
        raise(&mut self, objt::PAY, Some(&t.pay), "hpay");
        raise(&mut self, objt::CAT, Some(&t.cat), "hcat");
        raise(&mut self, objt::TRN, Some(&t.trn), "htrn");
        raise(&mut self, objt::SEC, t.sec.as_ref(), "hsec");
        raise(&mut self, objt::SP, t.sp.as_ref(), "hsp");
        raise(&mut self, objt::BILL, t.bill.as_ref(), "hbill");
        raise(&mut self, objt::BGT, t.bgt.as_ref(), "hbgt");
        raise(&mut self, objt::BGT_ITM, t.bgt_itm.as_ref(), "hbgtitm");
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
