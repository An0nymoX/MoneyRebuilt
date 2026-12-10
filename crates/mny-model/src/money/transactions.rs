//! Transactions: the `TRN` table, with split lines (`TRN_SPLIT`), Transfer
//! links (`TRN_XFER`) and trades (`TRN_INV`).
//!
//! `TRN` also holds the Templates of Scheduled transactions: they are decoded
//! and saved here as transaction rows; the Scheduled part gets them by handle.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use mny_jet::{Database, Row, Value};

use super::codes;
use super::rows::{
    date, id, int, keep_order, money, put, put_date, put_f64, put_id, put_int, put_money, put_text, read_table, stamp_new, text, touch,
};
use super::{LoadError, MnySaveError, Tables};
use crate::{Amount, Book, Parts, Scheduled, Split, Trade, Transaction};

/// `TRN.grftt`, a bit set of the row's kind. The model keeps none of it: the
/// bits MoneyRebuilt manages are derived from its facts on save, the others
/// are kept from the row.
mod grftt {
    pub const TRANSFER: u32 = 0x02;
    /// The Mirror leg of a Transfer.
    pub const TRANSFER_TO: u32 = 0x04;
    pub const INVESTMENT: u32 = 0x10;
    pub const SPLIT_PARENT: u32 = 0x20;
    pub const SPLIT_CHILD: u32 = 0x40;
    /// Loan-payment *pattern* created by the loan wizard: its parent has no
    /// account, it mirrors the scheduled payment, and it is never posted.
    pub const LOAN_PATTERN: u32 = 0x4000;
    pub const SCHEDULED: u32 = 0x20_0000;
}

// ---- reading ------------------------------------------------------------------

/// Decodes the posted transactions into `parts.transactions` (by date), counts
/// the rows it could not place in `parts.skipped`, and returns the Templates of
/// Scheduled transactions by their `TRN` handle. Needs `parts.accounts`.
pub(super) fn read(db: &Database, parts: &mut Parts) -> Result<HashMap<i32, Transaction>, LoadError> {
    let known_accounts: std::collections::HashSet<i32> = parts.accounts.iter().map(|a| a.id).collect();

    // Split structure: parent -> [(order, child)].
    let mut children_of: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
    for r in read_table(db, "TRN_SPLIT")? {
        if let (Some(child), Some(parent)) = (id(r.get("htrn")), id(r.get("htrnParent"))) {
            children_of.entry(parent).or_default().push((int(r.get("iSplit"), 0), child));
        }
    }

    let mut trades: HashMap<i32, (f64, f64, Amount)> = HashMap::new();
    for r in read_table(db, "TRN_INV")? {
        if let Some(h) = id(r.get("htrn")) {
            let qty = r.get("qty").as_f64().unwrap_or(0.0);
            let px = r.get("dPrice").as_f64().unwrap_or(0.0);
            trades.insert(h, (qty, px, money(r.get("amtCmn"))));
        }
    }

    let trn_rows = read_table(db, "TRN")?;
    let mut by_id: HashMap<i32, &Row> = HashMap::with_capacity(trn_rows.len());
    for r in &trn_rows {
        if let Some(h) = id(r.get("htrn")) {
            by_id.insert(h, r);
        }
    }

    let make_split = |r: &Row| Split {
        id: int(r.get("htrn"), 0),
        category: id(r.get("hcat")),
        transfer: id(r.get("hacctLink")),
        other_leg: None,
        amount: money(r.get("amt")),
        memo: text(r.get("mMemo")),
    };

    let make_txn = |r: &Row, h: i32, acct: i32, d: NaiveDate| -> Transaction {
        let mut splits: Vec<Split> = Vec::new();
        if let Some(kids) = children_of.get(&h) {
            let mut kids = kids.clone();
            kids.sort();
            splits = kids.iter().filter_map(|(_, c)| by_id.get(c).map(|r| make_split(r))).collect();
        }
        let act = int(r.get("act"), -1);
        let trade = (act > 0).then(|| {
            let (quantity, price, commission) = trades.get(&h).copied().unwrap_or_default();
            Trade { action: codes::invest_action::decode(act), quantity, price, commission }
        });
        Transaction {
            trade,
            id: h,
            account: acct,
            date: d,
            amount: money(r.get("amt")),
            payee: id(r.get("lHpay")),
            category: id(r.get("hcat")),
            transfer: id(r.get("hacctLink")),
            other_leg: None,
            split_parent: None,
            memo: text(r.get("mMemo")),
            number: check_number(r.get("szId").as_str().unwrap_or("")),
            status: codes::status::decode(int(r.get("cs"), 0)),
            splits,
            security: id(r.get("hsec")),
            mirror: int(r.get("grftt"), 0) as u32 & grftt::TRANSFER_TO != 0,
        }
    };

    let mut templates: HashMap<i32, Transaction> = HashMap::new();
    let mut posted = Vec::with_capacity(trn_rows.len());
    let mut skipped = 0;
    for r in &trn_rows {
        let Some(h) = id(r.get("htrn")) else { continue };
        let flags = int(r.get("grftt"), 0) as u32;
        if flags & grftt::SPLIT_CHILD != 0 {
            continue; // attached to its parent
        }
        if flags & grftt::LOAN_PATTERN != 0 {
            continue; // loan wizard pattern, never posted
        }
        let scheduled = int(r.get("frq"), -1) != -1 || flags & grftt::SCHEDULED != 0;
        let acct = id(r.get("hacct")).filter(|a| known_accounts.contains(a));
        let Some(acct) = acct else {
            skipped += 1;
            continue;
        };
        let d = date(r.get("dt"));
        if scheduled {
            let d = d.unwrap_or(NaiveDate::MIN);
            templates.insert(h, make_txn(r, h, acct, d));
            continue;
        }
        let Some(d) = d else {
            skipped += 1;
            continue;
        };
        posted.push(make_txn(r, h, acct, d));
    }
    link_transfers(&mut posted, &read_table(db, "TRN_XFER")?);
    posted.sort_by_key(|t| (t.date, t.id));
    parts.transactions = posted;
    parts.skipped = skipped;
    Ok(templates)
}

/// Links the two Legs of each Transfer (`TRN_XFER`). When one Leg is a split
/// line (loan payments), the line's `other_leg` is the other Leg and that
/// Leg's `split_parent` is the split.
fn link_transfers(posted: &mut [Transaction], pairs: &[Row]) {
    let mut top: HashMap<i32, usize> = HashMap::new();
    let mut line: HashMap<i32, (usize, usize)> = HashMap::new();
    for (i, t) in posted.iter().enumerate() {
        top.insert(t.id, i);
        for (k, s) in t.splits.iter().enumerate() {
            line.insert(s.id, (i, k));
        }
    }
    for r in pairs {
        let (Some(a), Some(b)) = (id(r.get("htrnFrom")), id(r.get("htrnLink"))) else { continue };
        match (top.get(&a), top.get(&b), line.get(&a), line.get(&b)) {
            (Some(&ia), Some(&ib), _, _) => {
                posted[ia].other_leg = Some(b);
                posted[ib].other_leg = Some(a);
            }
            (Some(&it), None, _, Some(&(ip, k))) | (None, Some(&it), Some(&(ip, k)), _) => {
                let leg = posted[it].id;
                let parent = posted[ip].id;
                posted[ip].splits[k].other_leg = Some(leg);
                posted[it].split_parent = Some(parent);
            }
            _ => {}
        }
    }
}

/// `szId` looks like `"0        6389"`: a one-character kind prefix, then the
/// right-aligned check number.
fn check_number(raw: &str) -> String {
    let mut chars = raw.chars();
    // The prefix may be any character: slice after it, not after byte 1.
    match (chars.next(), chars.clone().next()) {
        (Some(_), Some(' ')) => chars.as_str().trim().to_string(),
        _ => raw.trim().to_string(),
    }
}

// ---- saving -------------------------------------------------------------------

/// `szId`: a kind character and the number right-aligned on 12 characters.
fn check_number_raw(n: &str) -> String {
    format!("0{:>12}", n.trim())
}

/// `grftt` bits MoneyRebuilt manages; the others are kept from the row.
const MANAGED_FLAGS: u32 = grftt::TRANSFER | grftt::TRANSFER_TO | grftt::INVESTMENT | grftt::SPLIT_PARENT | grftt::SPLIT_CHILD | grftt::SCHEDULED;

/// The managed `grftt` bits of a transaction row, from the model's facts.
fn managed_bits(x: &Transaction, scheduled: bool) -> u32 {
    let mut bits = 0;
    if x.transfer.is_some() {
        bits |= grftt::TRANSFER;
        if x.mirror {
            bits |= grftt::TRANSFER_TO;
        }
    }
    if x.is_investment() {
        bits |= grftt::INVESTMENT;
    }
    if !x.splits.is_empty() {
        bits |= grftt::SPLIT_PARENT;
    }
    if scheduled {
        bits |= grftt::SCHEDULED;
    }
    bits
}

pub(super) fn write(t: &mut Tables, base: &Book, book: &Book) -> Result<(), MnySaveError> {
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
        let flags = managed_bits(x, scheduled.is_some());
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
        put_int(tt, &mut row, "cs", codes::status::encode(x.status));
        put_id(tt, &mut row, "hsec", x.security);
        put_int(tt, &mut row, "act", x.trade.map_or(-1, |tr| codes::invest_action::encode(tr.action)));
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
            put_int(tt, &mut row, "cs", codes::status::encode(x.status));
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
            if x.transfer.is_none() {
                continue;
            }
            let link = if let Some(parent) = x.split_parent {
                // The Mirror leg of a split line: linked to that line.
                match top.get(&parent).and_then(|p| p.splits.iter().find(|s| s.other_leg == Some(x.id))) {
                    Some(line) => line.id,
                    None => continue,
                }
            } else {
                match x.other_leg.and_then(|o| top.get(&o)) {
                    Some(p) if p.splits.is_empty() => {
                        // Plain transfer: emit once, from the Mirror leg.
                        if !(x.mirror && !p.mirror || x.mirror == p.mirror && x.id > p.id) {
                            continue;
                        }
                        p.id
                    }
                    _ => continue,
                }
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

#[cfg(test)]
mod tests {
    use super::check_number;

    #[test]
    fn check_numbers() {
        assert_eq!(check_number("0        6389"), "6389");
        assert_eq!(check_number("6389"), "6389");
        // A damaged file: a multi-byte prefix must not panic.
        assert_eq!(check_number("\u{f530}   12"), "12");
        assert_eq!(check_number("é"), "é");
        assert_eq!(check_number(""), "");
    }
}
