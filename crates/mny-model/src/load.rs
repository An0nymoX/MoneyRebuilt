//! Decodes the Money tables not yet moved into their part of [`crate::money`].

use std::collections::HashMap;

use chrono::NaiveDate;
use mny_jet::Database;

use crate::*;

use crate::money::LoadError;
use crate::money::rows::{date, id, int, money, read_table as rows, text};

/// File info (`DHD`) and currencies (`CRNC`).
pub(crate) fn load_file_info(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    if let Some(r) = rows(db, "DHD")?.first() {
        book.info = FileInfo {
            default_currency: id(r.get("hcrncDef")),
            lcid: r.get("lcid").as_i32(),
            active_budget: None,
            money_file: r.get("mguidFile").as_str().map(|s| s.trim().to_uppercase()),
        };
    }

    book.currencies = rows(db, "CRNC")?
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
    Ok(())
}

pub(crate) fn load_payees(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    book.payees = rows(db, "PAY")?
        .iter()
        .filter_map(|r| Some(Payee { id: id(r.get("hpay"))?, name: text(r.get("szFull")), hidden: r.get("fHidden").as_bool() }))
        .collect();
    book.payees.sort_by_key(|p| p.name.to_lowercase());
    Ok(())
}

/// Securities (`SEC`), their prices (`SP`) and exchange rates (`CRNC_EXCHG`).
pub(crate) fn load_securities(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    book.securities = rows(db, "SEC")?
        .iter()
        .filter_map(|r| Some(Security { id: id(r.get("hsec"))?, name: text(r.get("szFull")), symbol: text(r.get("szSymbol")) }))
        .collect();
    for r in rows(db, "SP")? {
        let (Some(sec), Some(d), Some(p)) = (id(r.get("hsec")), date(r.get("dt")), r.get("dPrice").as_f64()) else {
            continue;
        };
        book.prices.entry(sec).or_default().push((d, p));
    }
    for v in book.prices.values_mut() {
        v.sort_by_key(|(d, _)| *d);
    }

    for r in rows(db, "CRNC_EXCHG")? {
        let (Some(from), Some(to), Some(rate)) = (id(r.get("hcrncFrom")), id(r.get("hcrncTo")), r.get("rate").as_f64()) else {
            continue;
        };
        if rate <= 0.0 {
            continue;
        }
        let (from, to, rate) = if r.get("fReversed").as_bool() { (to, from, rate) } else { (from, to, rate) };
        let d = date(r.get("dt")).unwrap_or(NaiveDate::MIN);
        let e = book.rates.entry((from, to)).or_insert((d, rate));
        if d >= e.0 {
            *e = (d, rate);
        }
    }
    Ok(())
}

pub(crate) fn load_categories(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    struct Raw {
        id: i32,
        name: String,
        parent: Option<i32>,
        level: i32,
        hidden: bool,
        tax: bool,
    }
    let raw: Vec<Raw> = rows(db, "CAT")?
        .iter()
        .filter_map(|r| {
            Some(Raw {
                id: id(r.get("hcat"))?,
                name: text(r.get("szFull")),
                parent: id(r.get("hcatParent")),
                level: int(r.get("nLevel"), 0),
                hidden: r.get("fHidden").as_bool(),
                tax: r.get("fTax").as_bool(),
            })
        })
        .collect();

    // Roots (level 0) are INCOME and EXPENSE. Identify income by name in the
    // common localisations, falling back to the lower handle.
    let mut roots: Vec<&Raw> = raw.iter().filter(|c| c.level == 0).collect();
    roots.sort_by_key(|c| c.id);
    const INCOME_NAMES: [&str; 6] = ["INCOME", "REVENUS", "EINNAHMEN", "INGRESOS", "ENTRATE", "INKOMSTEN"];
    let income_root = roots.iter().find(|c| INCOME_NAMES.iter().any(|n| c.name.to_uppercase().starts_with(n))).or(roots.first()).map(|c| c.id);

    // Every category starts as an expense; the repair gives each the kind of
    // the root it hangs under (orphans go under the expense root).
    book.categories = raw
        .iter()
        .map(|c| Category {
            id: c.id,
            name: c.name.clone(),
            parent: c.parent,
            level: c.level,
            kind: if Some(c.id) == income_root { CategoryKind::Income } else { CategoryKind::Expense },
            hidden: c.hidden,
            tax_related: c.tax,
        })
        .collect();
    crate::category_tree::repair(&mut book.categories);
    Ok(())
}

use chrono::Datelike;

/// Scheduled transactions (`BILL`), whose Templates are the `TRN` rows
/// [`crate::money`]'s transactions part decoded.
pub(crate) fn load_scheduled(db: &Database, book: &mut Book, templates: &HashMap<i32, Transaction>) -> Result<(), LoadError> {
    book.scheduled = rows(db, "BILL")?
        .iter()
        .filter_map(|r| {
            let template = templates.get(&id(r.get("lHtrn"))?)?.clone();
            let frequency = Frequency { code: int(r.get("frq"), 3), count: r.get("cFrqInst").as_f64().unwrap_or(1.0) };
            let start = date(r.get("dt"));
            let next_index = int(r.get("iinstNextUnpaid"), 0).max(0);
            // 2200-12-31 is Money's "no end date".
            let end_date = date(r.get("dtMax")).filter(|d| d.year_ce().1 < 2200);
            let max_count = r.get("cInstMax").as_i32().filter(|&n| n > 0);
            let mut next_date = start.and_then(|s| frequency.occurrence(s, next_index));
            let finished =
                next_date.is_none() || max_count.is_some_and(|m| next_index >= m) || matches!((next_date, end_date), (Some(n), Some(e)) if n > e);
            if finished {
                next_date = None;
            }
            Some(Scheduled {
                id: id(r.get("hbill"))?,
                template,
                frequency,
                start,
                next_index,
                next_date,
                end_date,
                max_count,
                status: int(r.get("st"), 0),
                finished,
                auto_enter: r.get("cDaysAutoEnter").as_i32().and_then(|n| u32::try_from(n).ok()),
            })
        })
        .collect();
    book.scheduled.sort_by_key(|s| (s.finished, s.next_date));
    Ok(())
}

pub(crate) fn load_budgets(db: &Database, book: &mut Book) -> Result<(), LoadError> {
    let mut items: HashMap<i32, Vec<BudgetItem>> = HashMap::new();
    for r in rows(db, "BGT_ITM")? {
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
    book.budgets = rows(db, "BGT")?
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
        .collect();
    Ok(())
}
