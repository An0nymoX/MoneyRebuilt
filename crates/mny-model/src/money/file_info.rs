//! File info, currencies and exchange rates: the `DHD`, `CRNC` and
//! `CRNC_EXCHG` tables (`DHD` also holds Money's handle counters, see `ids.rs`).
//!
//! Read only: a save never writes them (`DHD`'s counters aside).

use chrono::NaiveDate;
use mny_jet::Database;

use super::LoadError;
use super::rows::{date, id, read_table, text};
use crate::{Currency, FileInfo, Parts};

/// Reads the file info, the currencies and the latest exchange rate of each
/// currency pair into `parts`.
pub(super) fn read(db: &Database, parts: &mut Parts) -> Result<(), LoadError> {
    if let Some(r) = read_table(db, "DHD")?.first() {
        parts.info = FileInfo {
            default_currency: id(r.get("hcrncDef")),
            lcid: r.get("lcid").as_i32(),
            active_budget: None,
            money_file: r.get("mguidFile").as_str().map(|s| s.trim().to_uppercase()),
        };
    }

    parts.currencies = read_table(db, "CRNC")?
        .iter()
        .filter_map(|r| {
            Some(Currency {
                id: id(r.get("hcrnc"))?,
                name: text(r.get("szName")),
                iso: text(r.get("szIsoCode")),
                hidden: r.get("fHidden").as_bool(),
                stored_symbol: r.get("rgbFormat").as_bytes().map(Currency::symbol_from_format).unwrap_or_default(),
            })
        })
        .collect();

    for r in read_table(db, "CRNC_EXCHG")? {
        let (Some(from), Some(to), Some(rate)) = (id(r.get("hcrncFrom")), id(r.get("hcrncTo")), r.get("rate").as_f64()) else {
            continue;
        };
        if rate <= 0.0 {
            continue;
        }
        let (from, to, rate) = if r.get("fReversed").as_bool() { (to, from, rate) } else { (from, to, rate) };
        let d = date(r.get("dt")).unwrap_or(NaiveDate::MIN);
        let e = parts.rates.entry((from, to)).or_insert((d, rate));
        if d >= e.0 {
            *e = (d, rate);
        }
    }
    Ok(())
}
