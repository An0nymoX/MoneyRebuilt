//! Building rows for an existing table from a template row.

use std::collections::HashMap;

use chrono::NaiveDate;
use mny_jet::{Database, Table, Value};

/// OLE automation date serial for a calendar date.
pub fn ole(d: NaiveDate) -> f64 {
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).expect("valid");
    (d - epoch).num_days() as f64
}

/// Money's "no date" sentinel.
pub const NO_DATE: f64 = 2_958_524.0;

/// Makes rows for one table: values start as a copy of a template row of
/// the sample file, so the many columns the generator does not care about
/// keep realistic defaults (-1, sentinel dates, flags…).
pub struct RowMaker {
    pub table: Table,
    template: Vec<Value>,
    index: HashMap<String, usize>,
}

impl RowMaker {
    /// Uses the first template row matching `pick` (or the first row).
    pub fn new(db: &Database, name: &str, pick: impl Fn(&mny_jet::Row) -> bool) -> Self {
        let table = db.table(name).unwrap_or_else(|e| panic!("template table {name}: {e}"));
        let rows = table.rows(db).expect("template rows");
        let template =
            rows.iter().find(|r| pick(r)).or(rows.first()).map(|r| r.values().to_vec()).unwrap_or_else(|| vec![Value::Null; table.columns().len()]);
        let index = table.columns().iter().enumerate().map(|(i, c)| (c.name.to_lowercase(), i)).collect();
        RowMaker { table, template, index }
    }

    pub fn row(&self, sets: &[(&str, Value)]) -> Vec<Value> {
        let mut r = self.template.clone();
        for (name, v) in sets {
            match self.index.get(&name.to_lowercase()) {
                Some(&i) => r[i] = v.clone(),
                None => panic!("{}: no column {name}", self.table.name()),
            }
        }
        r
    }

    pub fn has(&self, name: &str) -> bool {
        self.index.contains_key(&name.to_lowercase())
    }
}

/// Deterministic PRNG (SplitMix64).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[lo, hi)`.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next_u64() % (hi - lo).max(1) as u64) as i64
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next_u64() % items.len() as u64) as usize]
    }

    /// Unit float in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn guid(&mut self) -> [u8; 16] {
        let a = self.next_u64().to_le_bytes();
        let b = self.next_u64().to_le_bytes();
        let mut g = [0u8; 16];
        g[..8].copy_from_slice(&a);
        g[8..].copy_from_slice(&b);
        g
    }
}
