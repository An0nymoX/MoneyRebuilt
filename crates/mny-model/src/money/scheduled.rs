//! Scheduled transactions: the `BILL` table (their templates are `TRN` rows,
//! decoded with the other transactions).
//!
//! A row only gives a series' raw fields; whether it is finished, and so its
//! next due date, is decided by [`Scheduled::refresh`].

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use mny_jet::{Database, Value};

use super::LoadError;
use super::rows::{Rows, date, id, int, keep_order, put, put_date, put_f64, put_id, put_int, read_table, stamp_new, touch};
use crate::{Book, Frequency, Scheduled, Transaction};

/// Money's "no end" date (it also writes 9999-12-31).
fn never() -> NaiveDate {
    NaiveDate::from_ymd_opt(2200, 12, 31).expect("date")
}

/// The series of the `BILL` table, each with its template (by `TRN` id).
/// A series whose template is unknown is left out.
pub(super) fn read(db: &Database, templates: &HashMap<i32, Transaction>) -> Result<Vec<Scheduled>, LoadError> {
    let mut scheduled: Vec<Scheduled> = read_table(db, "BILL")?
        .iter()
        .filter_map(|r| {
            let mut s = Scheduled {
                id: id(r.get("hbill"))?,
                template: templates.get(&id(r.get("lHtrn"))?)?.clone(),
                frequency: Frequency { code: int(r.get("frq"), 3), count: r.get("cFrqInst").as_f64().unwrap_or(1.0) },
                start: date(r.get("dt")),
                next_index: int(r.get("iinstNextUnpaid"), 0).max(0),
                next_date: None,
                // 2200-12-31 (or later) is Money's "no end date".
                end_date: date(r.get("dtMax")).filter(|d| d.year_ce().1 < 2200),
                max_count: r.get("cInstMax").as_i32().filter(|&n| n > 0),
                status: int(r.get("st"), 0),
                finished: false,
                // -1 (or anything negative): recorded by hand.
                auto_enter: r.get("cDaysAutoEnter").as_i32().and_then(|n| u32::try_from(n).ok()),
            };
            s.refresh();
            Some(s)
        })
        .collect();
    scheduled.sort_by_key(|s| (s.finished, s.next_date));
    Ok(scheduled)
}

/// Merges the book's series into the `BILL` rows.
pub(super) fn write(tb: &mut Option<Rows>, book: &Book) {
    let Some(tb) = tb else { return };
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
