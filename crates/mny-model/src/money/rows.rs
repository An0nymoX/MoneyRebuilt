//! What every table part shares: decoding a column's value, and one table
//! being rebuilt on save ([`Rows`]) with the setters that write a column only
//! when its meaning changed.

use std::collections::HashMap;

use chrono::{Local, NaiveDate, Timelike};
use mny_jet::{Database, Row, Table, Value, ole_date_to_ymd_hms};

use super::{LoadError, MnySaveError};
use crate::Amount;

// ---- decoding a value -----------------------------------------------------------

pub(crate) fn date(v: &Value) -> Option<NaiveDate> {
    let (y, m, d, ..) = ole_date_to_ymd_hms(v.as_date_serial()?)?;
    NaiveDate::from_ymd_opt(y, m, d)
}

/// Money uses NULL or -1 for "none"; real handles are positive.
pub(crate) fn id(v: &Value) -> Option<i32> {
    v.as_i32().filter(|&x| x > 0)
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().map(|s| s.trim().to_string()).unwrap_or_default()
}

pub(crate) fn money(v: &Value) -> Amount {
    Amount(v.as_money().unwrap_or(0))
}

pub(crate) fn int(v: &Value, default: i32) -> i32 {
    v.as_i32().unwrap_or(default)
}

/// The rows of a table, or none when the file has no such table.
pub(crate) fn read_table(db: &Database, name: &str) -> Result<Vec<Row>, LoadError> {
    if !db.has_table(name) {
        return Ok(Vec::new());
    }
    Ok(db.table(name)?.rows(db)?)
}

// ---- encoding a value -----------------------------------------------------------

pub(crate) fn ole(d: NaiveDate) -> f64 {
    (d - NaiveDate::from_ymd_opt(1899, 12, 30).expect("epoch")).num_days() as f64
}

fn now_ole() -> f64 {
    let now = Local::now().naive_local();
    ole(now.date()) + now.time().num_seconds_from_midnight() as f64 / 86_400.0
}

fn new_guid() -> [u8; 16] {
    let mut g = [0u8; 16];
    aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut aes_gcm::aead::OsRng, &mut g);
    g[7] = (g[7] & 0x0F) | 0x40; // version 4
    g[8] = (g[8] & 0x3F) | 0x80; // variant
    g
}

// ---- one table being rebuilt ----------------------------------------------------

pub(crate) struct Rows {
    pub(crate) table: Table,
    cols: HashMap<String, usize>,
    pub(crate) original: Vec<Vec<Value>>,
    pub(crate) rows: Vec<Vec<Value>>,
}

impl Rows {
    pub(crate) fn load(db: &Database, name: &str) -> Result<Option<Rows>, MnySaveError> {
        if !db.has_table(name) {
            return Ok(None);
        }
        let table = db.table(name)?;
        let original: Vec<Vec<Value>> = table.rows(db)?.iter().map(|r| r.values().to_vec()).collect();
        let cols = table.columns().iter().enumerate().map(|(i, c)| (c.name.to_lowercase(), i)).collect();
        Ok(Some(Rows { table, cols, original, rows: Vec::new() }))
    }

    /// A table the save cannot do without.
    pub(crate) fn required(db: &Database, name: &str) -> Result<Rows, MnySaveError> {
        Rows::load(db, name)?.ok_or_else(|| MnySaveError::Invalid(format!("table {name} is missing")))
    }

    pub(crate) fn col(&self, name: &str) -> Option<usize> {
        self.cols.get(&name.to_lowercase()).copied()
    }

    pub(crate) fn get<'a>(&self, row: &'a [Value], name: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        self.col(name).map_or(&NULL, |i| &row[i])
    }

    /// A row typical of the original rows matching `filter` (each column's
    /// most common value), or of all rows when none match.
    pub(crate) fn template(&self, filter: impl Fn(&[Value]) -> bool) -> Vec<Value> {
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

    pub(crate) fn changed(&self) -> bool {
        self.rows != self.original
    }
}

/// Sets a column, if the table has it.
pub(crate) fn put(t: &Rows, row: &mut [Value], name: &str, v: Value) {
    if let Some(i) = t.col(name) {
        row[i] = v;
    }
}

/// Setters that leave a value alone when it already means the same thing
/// (so untouched entities keep their exact bytes).
pub(crate) fn put_id(t: &Rows, row: &mut [Value], name: &str, v: Option<i32>) {
    if let Some(i) = t.col(name)
        && id(&row[i]) != v
    {
        row[i] = Value::Long(v.unwrap_or(-1));
    }
}

pub(crate) fn put_text(t: &Rows, row: &mut [Value], name: &str, v: &str) {
    if let Some(i) = t.col(name)
        && text(&row[i]) != v.trim()
    {
        row[i] = if v.trim().is_empty() { Value::Null } else { Value::Text(v.trim().to_string()) };
    }
}

pub(crate) fn put_money(t: &Rows, row: &mut [Value], name: &str, v: Amount) {
    if let Some(i) = t.col(name)
        && money(&row[i]) != v
    {
        row[i] = Value::Money(v.0);
    }
}

pub(crate) fn put_date(t: &Rows, row: &mut [Value], name: &str, v: Option<NaiveDate>) {
    if let Some(i) = t.col(name)
        && date(&row[i]) != v
    {
        row[i] = v.map_or(Value::Null, |d| Value::DateTime(ole(d)));
    }
}

pub(crate) fn put_bool(t: &Rows, row: &mut [Value], name: &str, v: bool) {
    if let Some(i) = t.col(name)
        && row[i].as_bool() != v
    {
        row[i] = Value::Bool(v);
    }
}

pub(crate) fn put_int(t: &Rows, row: &mut [Value], name: &str, v: i32) {
    if let Some(i) = t.col(name)
        && row[i].as_i32() != Some(v)
    {
        row[i] = Value::Long(v);
    }
}

pub(crate) fn put_f64(t: &Rows, row: &mut [Value], name: &str, v: f64) {
    if let Some(i) = t.col(name)
        && row[i].as_f64() != Some(v)
    {
        row[i] = Value::Double(v);
    }
}

/// Fresh identity columns of a new row.
pub(crate) fn stamp_new(t: &Rows, row: &mut [Value]) {
    put(t, row, "sguid", Value::Guid(new_guid()));
    put(t, row, "dtSerial", Value::DateTime(now_ole()));
}

/// Marks a changed row as modified (Money's own convention).
pub(crate) fn touch(t: &Rows, before: &[Value], row: &mut [Value]) {
    if before != row {
        put(t, row, "dtSerial", Value::DateTime(now_ole()));
    }
}

/// Keeps rows in their original order, new rows (by `col`) at the end.
pub(crate) fn keep_order(t: &Rows, rows: &mut [Vec<Value>], col: &str) {
    let pos: HashMap<i32, usize> = t.original.iter().enumerate().filter_map(|(i, r)| Some((id(t.get(r, col))?, i))).collect();
    rows.sort_by_key(|r| id(t.get(r, col)).map_or((0, 0), |h| pos.get(&h).map_or((1, h as usize), |p| (0, *p))));
}

/// Mirror tables (XACCT, XPAY): one row per entity, cached figures that
/// Money recomputes; new entities get a typical row, deleted ones lose theirs.
pub(crate) fn mirror(t: &mut Option<Rows>, col: &str, ids: &std::collections::HashSet<i32>, before: &std::collections::HashSet<i32>) {
    let Some(x) = t else { return };
    let mut rows: Vec<Vec<Value>> =
        x.original.iter().filter(|r| id(x.get(r, col)).is_none_or(|h| ids.contains(&h) || !before.contains(&h))).cloned().collect();
    let have: std::collections::HashSet<i32> = rows.iter().filter_map(|r| id(x.get(r, col))).collect();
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
