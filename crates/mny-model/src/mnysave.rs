//! Saving the Money tables not yet moved into their part of
//! [`crate::money`]. The save itself is [`crate::money::save`].

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use mny_jet::{Database, Value};

use crate::money::ids::known;
use crate::money::rows::{
    Rows, date, id, keep_order, mirror, money, ole, put, put_bool, put_date, put_f64, put_id, put_int, put_money, put_text, stamp_new, text, touch,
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
