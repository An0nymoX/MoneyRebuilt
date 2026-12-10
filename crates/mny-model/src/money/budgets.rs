//! Budgets: the `BGT` and `BGT_ITM` tables.

use std::collections::{HashMap, HashSet};

use mny_jet::{Database, Value};

use super::LoadError;
use super::ids::known;
use super::rows::{
    Rows, date, id, int, keep_order, money, put, put_bool, put_date, put_f64, put_id, put_int, put_money, put_text, read_table, stamp_new, text,
    touch,
};
use crate::{Book, Budget, BudgetItem, Frequency};

// ---- reading ------------------------------------------------------------------

/// The budgets of the file with their items (per-month amounts included).
pub(super) fn read(db: &Database) -> Result<Vec<Budget>, LoadError> {
    let mut items: HashMap<i32, Vec<BudgetItem>> = HashMap::new();
    for r in read_table(db, "BGT_ITM")? {
        let Some(b) = id(r.get("hbgt")) else { continue };
        let mut monthly = [None; 12];
        for (m, slot) in monthly.iter_mut().enumerate() {
            let v = r.get(&format!("amt{}", m + 1));
            if !v.is_null() {
                *slot = Some(money(v));
            }
        }
        items.entry(b).or_default().push(BudgetItem {
            category: id(r.get("hcat")),
            name: text(r.get("szFull")),
            frequency: Frequency { code: int(r.get("frq"), 3), count: r.get("cFrqInst").as_f64().unwrap_or(1.0) },
            amount_per_period: money(r.get("amtPerFrq")),
            monthly,
        });
    }
    Ok(read_table(db, "BGT")?
        .iter()
        .filter_map(|r| {
            let bid = id(r.get("hbgt"))?;
            let mut name = text(r.get("szFull"));
            if name.chars().any(|c| c.is_control()) {
                name.clear();
            }
            Some(Budget {
                id: bid,
                name,
                start: date(r.get("dtStart")),
                end: date(r.get("dtEnd")),
                modified: date(r.get("dtSerial")),
                simple: r.get("fSimple").as_bool(),
                items: items.remove(&bid).unwrap_or_default(),
            })
        })
        .collect())
}

// ---- saving -------------------------------------------------------------------

/// Merges the book's budgets into `BGT` and their items into `BGT_ITM`.
pub(super) fn write(bgt: &mut Option<Rows>, bgt_itm: &mut Option<Rows>, book: &Book) {
    if let Some(tb) = &mut *bgt {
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
    if let Some(ti) = bgt_itm {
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
        let known_before: HashSet<i32> = bgt.as_ref().map(|b| known(b, "hbgt")).unwrap_or_default();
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
