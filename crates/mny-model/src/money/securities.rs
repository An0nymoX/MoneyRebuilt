//! Securities and prices: the `SEC` and `SP` tables.

use std::collections::HashMap;

use chrono::NaiveDate;
use mny_jet::{Database, Value};

use super::LoadError;
use super::rows::{Rows, date, id, keep_order, ole, put, put_f64, put_text, read_table, stamp_new, text, touch};
use crate::{Book, Parts, Security};

// ---- reading ------------------------------------------------------------------

/// Reads the securities and their price history (sorted by date) into `parts`.
pub(super) fn read(db: &Database, parts: &mut Parts) -> Result<(), LoadError> {
    parts.securities = read_table(db, "SEC")?
        .iter()
        .filter_map(|r| Some(Security { id: id(r.get("hsec"))?, name: text(r.get("szFull")), symbol: text(r.get("szSymbol")) }))
        .collect();
    for r in read_table(db, "SP")? {
        let (Some(sec), Some(d), Some(p)) = (id(r.get("hsec")), date(r.get("dt")), r.get("dPrice").as_f64()) else {
            continue;
        };
        parts.prices.entry(sec).or_default().push((d, p));
    }
    for v in parts.prices.values_mut() {
        v.sort_by_key(|(d, _)| *d);
    }
    Ok(())
}

// ---- saving -------------------------------------------------------------------

/// Merges the book's securities into `SEC` and their prices into `SP`.
pub(super) fn write(sec: &mut Option<Rows>, sp: &mut Option<Rows>, book: &Book) {
    if let Some(ts) = sec {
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
    if let Some(tp) = sp {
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
