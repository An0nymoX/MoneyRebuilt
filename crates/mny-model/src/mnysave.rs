//! Saving the Money tables not yet moved into their part of
//! [`crate::money`]. The save itself is [`crate::money::save`].

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use mny_jet::{Database, Value};

use crate::load::check_number;
use crate::money::codes;
use crate::money::ids::known;
use crate::money::rows::{
    Rows, date, id, int, keep_order, mirror, money, ole, put, put_bool, put_date, put_f64, put_id, put_int, put_money, put_text, stamp_new, text,
    touch,
};
use crate::money::{Tables, invalid};
use crate::*;

pub use crate::money::MnySaveError;
pub use crate::money::accounts::balance_cache_mismatches;

/// Writes `book` into a copy of `db`: see [`crate::money::save`].
pub fn save_to_money(db: &Database, book: &Book) -> Result<Database, MnySaveError> {
    crate::money::save(db, book)
}

/// Money's "no end" date.
fn never() -> NaiveDate {
    NaiveDate::from_ymd_opt(2200, 12, 31).expect("date")
}

/// `szId`: a kind character and the number right-aligned on 12 characters.
fn check_number_raw(n: &str) -> String {
    format!("0{:>12}", n.trim())
}

pub(crate) fn write_payees(t: &mut Tables, book: &Book) {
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

pub(crate) fn write_categories(t: &mut Tables, book: &Book) -> Result<(), MnySaveError> {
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

pub(crate) fn write_securities(t: &mut Tables, book: &Book) {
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

pub(crate) fn write_transactions(t: &mut Tables, base: &Book, book: &Book) -> Result<(), MnySaveError> {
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

pub(crate) fn write_bills(t: &mut Tables, book: &Book) {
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

pub(crate) fn write_budgets(t: &mut Tables, book: &Book) {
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
