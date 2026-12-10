//! Payees: the `PAY` table and its mirror `XPAY`.

use std::collections::{HashMap, HashSet};

use mny_jet::{Database, Value};

use super::LoadError;
use super::rows::{Rows, id, keep_order, mirror, put, put_bool, put_text, read_table, stamp_new, text, touch};
use crate::{Book, Payee};

// ---- reading ------------------------------------------------------------------

/// The payees of the file, sorted by name (case-insensitive).
pub(super) fn read(db: &Database) -> Result<Vec<Payee>, LoadError> {
    let mut payees: Vec<Payee> = read_table(db, "PAY")?
        .iter()
        .filter_map(|r| Some(Payee { id: id(r.get("hpay"))?, name: text(r.get("szFull")), hidden: r.get("fHidden").as_bool() }))
        .collect();
    payees.sort_by_key(|p| p.name.to_lowercase());
    Ok(payees)
}

// ---- saving -------------------------------------------------------------------

/// Merges the book's payees into `PAY` (and `XPAY`): a payee's row starts
/// from its original row, a new payee's from a typical row.
pub(super) fn write(pay: &mut Rows, xpay: &mut Option<Rows>, book: &Book) {
    let tp = &*pay;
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
    pay.rows = rows;
    let ids: HashSet<i32> = book.payees.iter().map(|p| p.id).collect();
    mirror(xpay, "hpay", &ids, &before);
}
