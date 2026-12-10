//! Categories: the `CAT` table.

use std::collections::HashMap;

use mny_jet::{Database, Value};

use super::rows::{Rows, id, int, keep_order, put, put_bool, put_id, put_int, put_text, read_table, stamp_new, text, touch};
use super::{LoadError, MnySaveError, invalid};
use crate::{Book, Category, CategoryKind};

// ---- reading ------------------------------------------------------------------

/// The categories of the file, in table order, repaired into one tree.
pub(super) fn read(db: &Database) -> Result<Vec<Category>, LoadError> {
    struct Raw {
        id: i32,
        name: String,
        parent: Option<i32>,
        level: i32,
        hidden: bool,
        tax: bool,
    }
    let raw: Vec<Raw> = read_table(db, "CAT")?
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
    let mut categories: Vec<Category> = raw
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
    crate::category_tree::repair(&mut categories);
    Ok(categories)
}

// ---- saving -------------------------------------------------------------------

/// Merges the book's categories into `CAT`: a category's row starts from its
/// original row, a new category's from a typical row of its level. A new
/// root (income or expense) is refused: Money has exactly two.
pub(super) fn write(cat: &mut Rows, book: &Book) -> Result<(), MnySaveError> {
    let tc = &*cat;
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
    cat.rows = rows;
    Ok(())
}
